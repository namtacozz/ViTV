use std::env;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;

use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::run_return::EventLoopExtRunReturn;
use tao::platform::windows::{
    EventLoopBuilderExtWindows, WindowBuilderExtWindows, WindowExtWindows,
};
use tao::window::{Icon, Window, WindowBuilder};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, ShowWindow, SW_RESTORE};
use wry::{PageLoadEvent, WebContext, WebViewBuilder};

use crate::config::{ThemeMode, UiCommand, UiEvent};

const INDEX_HTML: &str = include_str!("../../ui/index.html");
const STYLES_CSS: &str = include_str!("../../ui/styles.css");
const APP_JS: &str = include_str!("../../ui/app.js");
const WINDOW_ICON_RGBA: &[u8] = include_bytes!("../../assets/icon_32x32.rgba");

#[derive(Debug)]
enum UserEvent {
    SendEvent(UiEvent),
    Focus,
    StartDrag,
    Minimize,
    Close,
}

/// Handle to an open lazy Settings WebView2 window.
/// When the window closes, the WebView2 instance and its OS thread are completely destroyed.
pub struct WebViewHandle {
    proxy: EventLoopProxy<UserEvent>,
    alive: Arc<AtomicBool>,
}

impl WebViewHandle {
    pub fn send_event(&self, event: &UiEvent) -> bool {
        if !self.alive.load(Ordering::Acquire) {
            return false;
        }
        self.proxy
            .send_event(UserEvent::SendEvent(event.clone()))
            .is_ok()
    }

    pub fn focus(&self) -> bool {
        if !self.alive.load(Ordering::Acquire) {
            return false;
        }
        self.proxy.send_event(UserEvent::Focus).is_ok()
    }

    pub fn close(&self) {
        if self.alive.load(Ordering::Acquire) {
            let _ = self.proxy.send_event(UserEvent::Close);
        }
    }
}

/// Spawn a lazy frameless per-pixel transparent Cozy Notebook Settings window with WebView2
/// on a dedicated UI thread. Closing the window exits the event loop and drops WebView2 completely.
pub fn open_settings_window(
    initial_event: UiEvent,
    on_command: Arc<dyn Fn(UiCommand) + Send + Sync + 'static>,
    on_closed: Arc<dyn Fn() + Send + Sync + 'static>,
) -> Result<WebViewHandle, String> {
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<WebViewHandle, String>>(1);

    thread::Builder::new()
        .name("vitv-settings-webview".to_string())
        .spawn(move || {
            run_webview_thread(initial_event, on_command, on_closed, ready_tx);
        })
        .map_err(|e| format!("Failed to spawn WebView2 settings thread: {e}"))?;

    ready_rx
        .recv()
        .map_err(|_| "Settings WebView2 thread exited before initialization".to_string())?
}

fn run_webview_thread(
    initial_event: UiEvent,
    on_command: Arc<dyn Fn(UiCommand) + Send + Sync + 'static>,
    on_closed: Arc<dyn Fn() + Send + Sync + 'static>,
    ready_tx: mpsc::SyncSender<Result<WebViewHandle, String>>,
) {
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event()
        .with_any_thread(true)
        .build();
    let proxy = event_loop.create_proxy();
    let alive = Arc::new(AtomicBool::new(true));

    let window_icon = Icon::from_rgba(WINDOW_ICON_RGBA.to_vec(), 32, 32).ok();

    let window = match WindowBuilder::new()
        .with_title("ViTV")
        .with_decorations(false)
        .with_transparent(true)
        .with_undecorated_shadow(false)
        .with_inner_size(LogicalSize::new(540.0, 525.0))
        .with_min_inner_size(LogicalSize::new(480.0, 470.0))
        .with_resizable(false)
        .with_visible(false)
        .with_window_icon(window_icon)
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(e) => {
            alive.store(false, Ordering::Release);
            let _ = ready_tx.send(Err(format!("Failed to create settings window: {e}")));
            (on_closed)();
            return;
        }
    };

    center_window(&window);

    let initial_dark = is_event_dark(&initial_event);
    apply_frameless_dwm_style(window.hwnd(), initial_dark);

    let mut web_context = WebContext::new(webview_data_dir());
    let page_proxy = proxy.clone();
    let ipc_proxy = proxy.clone();
    let initial_for_load = initial_event.clone();
    let ipc_callback = Arc::clone(&on_command);
    let inlined_html = build_inlined_html();

    let webview = match WebViewBuilder::with_web_context(&mut web_context)
        .with_html(inlined_html)
        .with_transparent(true)
        .with_background_color((0, 0, 0, 0))
        .with_devtools(cfg!(debug_assertions))
        .with_ipc_handler(move |request| {
            let body = request.body();
            if let Ok(cmd) = serde_json::from_str::<UiCommand>(body) {
                match cmd {
                    UiCommand::StartDrag => {
                        let _ = ipc_proxy.send_event(UserEvent::StartDrag);
                    }
                    UiCommand::MinimizeWindow => {
                        let _ = ipc_proxy.send_event(UserEvent::Minimize);
                    }
                    UiCommand::HideWindow => {
                        let _ = ipc_proxy.send_event(UserEvent::Close);
                    }
                    UiCommand::ExitApp => {
                        ipc_callback(UiCommand::ExitApp);
                        let _ = ipc_proxy.send_event(UserEvent::Close);
                    }
                    other => {
                        ipc_callback(other);
                    }
                }
            }
        })
        .with_on_page_load_handler(move |ev, _url| {
            if matches!(ev, PageLoadEvent::Finished) {
                let _ = page_proxy.send_event(UserEvent::SendEvent(initial_for_load.clone()));
            }
        })
        .build(&window)
    {
        Ok(wv) => wv,
        Err(e) => {
            alive.store(false, Ordering::Release);
            drop(window);
            drop(web_context);
            let _ = ready_tx.send(Err(format!("Failed to create WebView2: {e}")));
            (on_closed)();
            return;
        }
    };

    window.set_visible(true);
    bring_window_to_front(&window);

    let handle = WebViewHandle {
        proxy: proxy.clone(),
        alive: Arc::clone(&alive),
    };
    let _ = ready_tx.send(Ok(handle));

    event_loop.run_return(|event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::Close) => {
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::StartDrag) => {
                let _ = window.drag_window();
            }
            Event::UserEvent(UserEvent::Minimize) => {
                window.set_minimized(true);
            }
            Event::UserEvent(UserEvent::Focus) => {
                bring_window_to_front(&window);
            }
            Event::UserEvent(UserEvent::SendEvent(ui_event)) => {
                apply_frameless_dwm_style(window.hwnd(), is_event_dark(&ui_event));
                if let Ok(json) = serde_json::to_string(&ui_event) {
                    let script = format!(
                        "window.__VITV_RECEIVE__ && window.__VITV_RECEIVE__({});",
                        json
                    );
                    let _ = webview.evaluate_script(&script);
                }
            }
            _ => {}
        }
    });

    // Completely destroy WebView2 & window before exiting thread so background RAM returns to ~3-6 MB.
    alive.store(false, Ordering::Release);
    drop(webview);
    drop(window);
    drop(web_context);
    (on_closed)();
}

fn build_inlined_html() -> String {
    let safe_js = APP_JS.replace("</script>", "<\\/script>");
    let with_css = INDEX_HTML.replace(
        "<link rel=\"stylesheet\" href=\"styles.css\">",
        &format!("<style>\n{STYLES_CSS}\n</style>"),
    );
    with_css.replace(
        "<script src=\"app.js\"></script>",
        &format!("<script>\n{safe_js}\n</script>"),
    )
}

fn webview_data_dir() -> Option<PathBuf> {
    if let Some(local_app_data) = env::var_os("LOCALAPPDATA") {
        return Some(PathBuf::from(local_app_data).join("ViTV").join("WebView2"));
    }
    Some(env::temp_dir().join("ViTV").join("WebView2"))
}

fn center_window(window: &Window) {
    let monitor = window
        .current_monitor()
        .or_else(|| window.primary_monitor());
    let Some(mon) = monitor else {
        return;
    };
    let mon_pos = mon.position();
    let mon_size = mon.size();
    let win_size = window.outer_size();

    let x = mon_pos.x + ((mon_size.width as i32 - win_size.width as i32) / 2).max(0);
    let y = mon_pos.y + ((mon_size.height as i32 - win_size.height as i32) / 2).max(0);
    window.set_outer_position(PhysicalPosition::new(x, y));
}

fn bring_window_to_front(window: &Window) {
    window.set_minimized(false);
    window.set_visible(true);
    window.set_focus();
    unsafe {
        let hwnd = window.hwnd() as HWND;
        ShowWindow(hwnd, SW_RESTORE);
        SetForegroundWindow(hwnd);
    }
}

fn is_event_dark(event: &UiEvent) -> bool {
    match event {
        UiEvent::State { config, runtime } => match config.theme {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => runtime.system_dark,
        },
    }
}

/// Disable Windows 11 DWM corner rounding (`DWMWCP_DONOTROUND`) and DWM outer border
/// (`DWMWA_COLOR_NONE`) so per-pixel transparent WebView2 renders our anti-aliased
/// CSS `border-radius: 12px` outer card with zero competing square/gray frame.
fn apply_frameless_dwm_style(hwnd_raw: isize, dark: bool) {
    const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
    unsafe {
        let hwnd = hwnd_raw as HWND;

        let corner_pref: u32 = DWMWCP_DONOTROUND as u32;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&corner_pref as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );

        let use_dark: i32 = if dark { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&use_dark as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );

        let border_color: u32 = DWMWA_COLOR_NONE;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            (&border_color as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inlined_html_embeds_assets_without_external_links() {
        let html = build_inlined_html();
        assert!(html.contains("<style>"));
        assert!(html.contains("<script>"));
        assert!(!html.contains(r#"<link rel="stylesheet" href="styles.css">"#));
        assert!(!html.contains(r#"<script src="app.js"></script>"#));
        assert!(html.contains("window.__VITV_RECEIVE__"));
    }

    #[test]
    fn embedded_window_icon_rgba_is_valid_32x32() {
        assert_eq!(WINDOW_ICON_RGBA.len(), 32 * 32 * 4);
        assert!(Icon::from_rgba(WINDOW_ICON_RGBA.to_vec(), 32, 32).is_ok());
    }
}
