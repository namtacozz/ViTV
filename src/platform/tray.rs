use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::rc::Rc;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateBitmap, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection,
    CreateFontW, CreatePen, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetMonitorInfoW, InvalidateRect, LineTo, MonitorFromPoint, MoveToEx, RoundRect,
    SelectObject, SetBkMode, SetTextColor, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_BOLD, FW_NORMAL,
    FW_SEMIBOLD, HBITMAP, HDC, HFONT, MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS,
    PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
    GetClientRect, GetCursorPos, KillTimer, LoadCursorW, RegisterClassW, RegisterWindowMessageW,
    SetCursor, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, HICON, ICONINFO, IDC_ARROW,
    IDC_HAND, SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOW, WA_INACTIVE, WM_ACTIVATE, WM_APP,
    WM_CONTEXTMENU, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_OVERLAPPED, WS_POPUP,
};

use crate::config::{AppConfig, Charset, InputMethod, ThemeMode, UiLang};
use crate::platform::system::{is_system_dark_mode, to_wide_null};
use crate::platform::{TRAY_WINDOW_CLASS, WM_VITV_SHOW_SETTINGS, WM_VITV_WAKE};

const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TRAY_ICON_ID: u32 = 1;
const TIMER_SINGLE_CLICK: usize = 1;
const POPUP_WINDOW_CLASS: &str = "ViTV_CozyTrayPopup";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    OpenSettings,
    ToggleEv,
    SetInputMethod(InputMethod),
    SetCharset(Charset),
    Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpandedSection {
    None,
    Method,
    Charset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PopupAction {
    SetVn(bool),
    ToggleMethodList,
    ToggleCharsetList,
    SelectMethod(InputMethod),
    SelectCharset(Charset),
    OpenSettings,
    Exit,
}

#[derive(Clone, Copy)]
struct HitZone {
    rect: RECT,
    action: PopupAction,
}

struct CozyPopupState {
    hwnd: HWND,
    expanded: ExpandedSection,
    hovered_idx: Option<usize>,
    zones: Vec<HitZone>,
    anchor_pt: POINT,
    work_rect: RECT,
    grows_upward: bool,
    tracking_leave: bool,
}

struct TrayState {
    hwnd: HWND,
    cfg: AppConfig,
    icon_v: HICON,
    icon_e: HICON,
    taskbar_created_msg: u32,
    just_dbl_clicked: bool,
    popup: Option<CozyPopupState>,
    on_event: Rc<dyn Fn(TrayEvent) + 'static>,
    on_wake: Rc<dyn Fn() + 'static>,
}

thread_local! {
    static TRAY_STATE: RefCell<Option<TrayState>> = const { RefCell::new(None) };
}

/// Native Win32 system tray icon backed by a hidden message window and a custom
/// zero-WebView GDI Cozy popup menu.
pub struct TrayIcon {
    hwnd: HWND,
}

impl TrayIcon {
    pub fn new(
        initial_cfg: &AppConfig,
        on_event: Box<dyn Fn(TrayEvent) + 'static>,
        on_wake: Box<dyn Fn() + 'static>,
    ) -> Result<Self, String> {
        let hinstance = unsafe { GetModuleHandleW(null()) };
        let class_w = to_wide_null(TRAY_WINDOW_CLASS);

        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(tray_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class_w.as_ptr(),
        };

        let popup_class_w = to_wide_null(POPUP_WINDOW_CLASS);
        let popup_wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(cozy_popup_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: null_mut(),
            hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: popup_class_w.as_ptr(),
        };

        unsafe {
            RegisterClassW(&wc);
            RegisterClassW(&popup_wc);
        }

        let title_w = to_wide_null("ViTV");
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_w.as_ptr(),
                title_w.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                hinstance,
                null(),
            )
        };
        if hwnd.is_null() {
            return Err("Failed to create hidden tray window".to_string());
        }

        let icon_v = create_tray_hicon(true).ok_or("Failed to generate V tray icon")?;
        let icon_e = create_tray_hicon(false).ok_or("Failed to generate E tray icon")?;
        let taskbar_msg_w = to_wide_null("TaskbarCreated");
        let taskbar_created_msg = unsafe { RegisterWindowMessageW(taskbar_msg_w.as_ptr()) };

        let nid = build_notify_icon_data(hwnd, initial_cfg, icon_v, icon_e);
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
        if added == 0 {
            unsafe {
                DestroyIcon(icon_v);
                DestroyIcon(icon_e);
                DestroyWindow(hwnd);
            }
            return Err("Shell_NotifyIconW(NIM_ADD) failed".to_string());
        }

        TRAY_STATE.with(|slot| {
            *slot.borrow_mut() = Some(TrayState {
                hwnd,
                cfg: initial_cfg.clone(),
                icon_v,
                icon_e,
                taskbar_created_msg,
                just_dbl_clicked: false,
                popup: None,
                on_event: Rc::from(on_event),
                on_wake: Rc::from(on_wake),
            });
        });

        Ok(Self { hwnd })
    }

    pub fn hwnd(&self) -> isize {
        self.hwnd as isize
    }

    pub fn update(&self, cfg: &AppConfig) {
        let popup_hwnd = TRAY_STATE.with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut() {
                if let Some(state) = guard.as_mut() {
                    state.cfg = cfg.clone();
                    let nid = build_notify_icon_data(state.hwnd, cfg, state.icon_v, state.icon_e);
                    unsafe {
                        Shell_NotifyIconW(NIM_MODIFY, &nid);
                    }
                    return state.popup.as_ref().map(|p| p.hwnd);
                }
            }
            None
        });

        if let Some(hwnd) = popup_hwnd {
            if !hwnd.is_null() {
                unsafe {
                    apply_popup_dwm_style(hwnd, resolve_cfg_dark(cfg));
                    InvalidateRect(hwnd, null(), 0);
                }
            }
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let mut icons_to_destroy: Option<(HICON, HICON)> = None;
        let mut popup_hwnd: HWND = null_mut();

        TRAY_STATE.with(|slot| {
            if let Some(mut state) = slot.borrow_mut().take() {
                if let Some(p) = state.popup.take() {
                    popup_hwnd = p.hwnd;
                }
                icons_to_destroy = Some((state.icon_v, state.icon_e));
            }
        });

        if !popup_hwnd.is_null() {
            unsafe {
                DestroyWindow(popup_hwnd);
            }
        }

        if !self.hwnd.is_null() {
            let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd;
            nid.uID = TRAY_ICON_ID;
            unsafe {
                KillTimer(self.hwnd, TIMER_SINGLE_CLICK);
                Shell_NotifyIconW(NIM_DELETE, &nid);
                DestroyWindow(self.hwnd);
            }
            self.hwnd = null_mut();
        }

        if let Some((iv, ie)) = icons_to_destroy {
            unsafe {
                if !iv.is_null() {
                    DestroyIcon(iv);
                }
                if !ie.is_null() {
                    DestroyIcon(ie);
                }
            }
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if msg == WM_VITV_SHOW_SETTINGS {
        emit_event(TrayEvent::OpenSettings);
        return 0;
    }
    if msg == WM_VITV_WAKE {
        emit_wake();
        return 0;
    }

    if msg == WM_TIMER && w_param == TIMER_SINGLE_CLICK {
        KillTimer(hwnd, TIMER_SINGLE_CLICK);
        emit_event(TrayEvent::ToggleEv);
        return 0;
    }

    if msg == WM_TRAY_CALLBACK {
        let mouse_msg = (l_param as u32) & 0xFFFF;
        if mouse_msg == WM_LBUTTONDBLCLK {
            KillTimer(hwnd, TIMER_SINGLE_CLICK);
            close_cozy_popup();
            TRAY_STATE.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(state) = guard.as_mut() {
                        state.just_dbl_clicked = true;
                    }
                }
            });
            emit_event(TrayEvent::OpenSettings);
            return 0;
        }
        if mouse_msg == WM_LBUTTONUP {
            let skip = TRAY_STATE.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(state) = guard.as_mut() {
                        if state.just_dbl_clicked {
                            state.just_dbl_clicked = false;
                            return true;
                        }
                    }
                }
                false
            });
            if !skip {
                let delay = GetDoubleClickTime().clamp(110, 150);
                SetTimer(hwnd, TIMER_SINGLE_CLICK, delay, None);
            }
            return 0;
        }
        if mouse_msg == WM_RBUTTONUP || mouse_msg == WM_CONTEXTMENU {
            KillTimer(hwnd, TIMER_SINGLE_CLICK);
            open_cozy_popup();
            return 0;
        }
        return 0;
    }

    let readd = TRAY_STATE.with(|slot| {
        if let Ok(guard) = slot.try_borrow() {
            if let Some(state) = guard.as_ref() {
                if state.taskbar_created_msg != 0 && msg == state.taskbar_created_msg {
                    let nid = build_notify_icon_data(
                        state.hwnd,
                        &state.cfg,
                        state.icon_v,
                        state.icon_e,
                    );
                    Shell_NotifyIconW(NIM_ADD, &nid);
                    return true;
                }
            }
        }
        false
    });
    if readd {
        return 0;
    }

    DefWindowProcW(hwnd, msg, w_param, l_param)
}

fn emit_event(ev: TrayEvent) {
    // Clone Rc and drop the RefCell borrow BEFORE invoking the callback so re-entrant
    // calls to `TrayIcon::update(&cfg)` inside `on_event` never hit `BorrowMutError`.
    let cb = TRAY_STATE.with(|slot| {
        slot.try_borrow()
            .ok()
            .and_then(|guard| guard.as_ref().map(|state| Rc::clone(&state.on_event)))
    });
    if let Some(cb) = cb {
        cb(ev);
    }
}

fn emit_wake() {
    let cb = TRAY_STATE.with(|slot| {
        slot.try_borrow()
            .ok()
            .and_then(|guard| guard.as_ref().map(|state| Rc::clone(&state.on_wake)))
    });
    if let Some(cb) = cb {
        cb();
    }
}

/* ============================================================================
   Custom Native Win32 GDI Cozy Popup Menu (0 WebView RAM, <2ms open)
   ============================================================================ */

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

struct PopupPalette {
    bg: u32,
    surface: u32,
    recessed: u32,
    hover: u32,
    border: u32,
    divider: u32,
    ink_primary: u32,
    ink_secondary: u32,
    v_fill: u32,
    v_border: u32,
    v_text: u32,
    e_fill: u32,
    e_border: u32,
    e_text: u32,
    check_accent: u32,
    exit_hover_bg: u32,
    exit_hover_text: u32,
}

fn popup_palette(dark: bool) -> PopupPalette {
    if dark {
        PopupPalette {
            bg: rgb(0x18, 0x18, 0x18),           // Calm Neutral Graphite canvas
            surface: rgb(0x21, 0x21, 0x21),      // Card surface
            recessed: rgb(0x1B, 0x1B, 0x1B),     // Recessed accordion tray
            hover: rgb(0x2A, 0x2A, 0x2A),        // Neutral graphite hover
            border: rgb(0x34, 0x34, 0x34),       // Crisp calm border
            divider: rgb(0x2B, 0x2B, 0x2B),      // Subtle divider
            ink_primary: rgb(0xE6, 0xE6, 0xE6),  // Calm light text
            ink_secondary: rgb(0x9A, 0x9A, 0x9A),
            v_fill: rgb(0x22, 0x31, 0x25),       // Muted sage V tint
            v_border: rgb(0x6C, 0xA8, 0x72),     // Muted sage border
            v_text: rgb(0xDC, 0xEA, 0xD9),
            e_fill: rgb(0x1E, 0x2A, 0x34),       // Muted sky E tint
            e_border: rgb(0x6F, 0xA4, 0xCC),     // Muted sky border
            e_text: rgb(0xD8, 0xE7, 0xF4),
            check_accent: rgb(0xDF, 0xC0, 0x70), // Calm warm amber check
            exit_hover_bg: rgb(0x35, 0x20, 0x24),
            exit_hover_text: rgb(0xE8, 0x99, 0xA3),
        }
    } else {
        PopupPalette {
            bg: rgb(0xFA, 0xF2, 0xE6),           // Cozy Milk Cream
            surface: rgb(0xFF, 0xFD, 0xF8),      // Ivory paper
            recessed: rgb(0xF6, 0xE7, 0xD2),     // Warm biscuit band
            hover: rgb(0xF1, 0xE0, 0xC8),        // Warm hover
            border: rgb(0x34, 0x29, 0x23),       // Espresso charcoal
            divider: rgb(0xD8, 0xC4, 0xAC),      // Subtle warm divider
            ink_primary: rgb(0x34, 0x29, 0x23),
            ink_secondary: rgb(0x66, 0x55, 0x4A),
            v_fill: rgb(0xBF, 0xE4, 0xB0),       // Soft Matcha
            v_border: rgb(0x34, 0x29, 0x23),
            v_text: rgb(0x34, 0x29, 0x23),
            e_fill: rgb(0xCB, 0xE6, 0xFB),       // Sky Pastel
            e_border: rgb(0x34, 0x29, 0x23),
            e_text: rgb(0x34, 0x29, 0x23),
            check_accent: rgb(0x34, 0x29, 0x23),
            exit_hover_bg: rgb(0xF7, 0xB4, 0xBE), // Soft Coral
            exit_hover_text: rgb(0x34, 0x29, 0x23),
        }
    }
}

fn resolve_cfg_dark(cfg: &AppConfig) -> bool {
    match cfg.theme {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::System => is_system_dark_mode(),
    }
}

fn scale_px(logical: i32, dpi: u32) -> i32 {
    ((logical as i64 * dpi as i64) + 48) as i32 / 96
}

fn compute_popup_size(expanded: ExpandedSection, dpi: u32) -> (i32, i32) {
    let w = scale_px(220, dpi);
    // Padding(10) + SegRow(34) + Gap(8) + Div(1) + Gap(5) + MethodRow(30) + CharsetRow(30)
    // + Gap(5) + Div(1) + Gap(5) + OpenRow(30) + ExitRow(30) + Padding(10) = 199
    let mut logical_h = 199;
    match expanded {
        ExpandedSection::None => {}
        ExpandedSection::Method => {
            // 7 methods * 26px + 10px card padding + 4px gap
            logical_h += (InputMethod::ALL.len() as i32) * 26 + 14;
        }
        ExpandedSection::Charset => {
            // 5 charsets * 26px + 10px card padding + 4px gap
            logical_h += (Charset::ALL.len() as i32) * 26 + 14;
        }
    }
    (w, scale_px(logical_h, dpi))
}

fn compute_popup_rect(anchor: POINT, work: RECT, width: i32, height: i32, grows_upward: bool) -> RECT {
    let margin = 8;
    let mut x = anchor.x - width / 2;
    if x + width > work.right - margin {
        x = work.right - margin - width;
    }
    if x < work.left + margin {
        x = work.left + margin;
    }

    let mut y = if grows_upward {
        anchor.y - height - 6
    } else {
        anchor.y + 6
    };
    if y + height > work.bottom - margin {
        y = work.bottom - margin - height;
    }
    if y < work.top + margin {
        y = work.top + margin;
    }

    RECT {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}

unsafe fn apply_popup_dwm_style(hwnd: HWND, dark: bool) {
    let corner_pref: u32 = DWMWCP_ROUND as u32;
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

    let border_color: u32 = if dark {
        rgb(0x34, 0x34, 0x34)
    } else {
        rgb(0x34, 0x29, 0x23)
    };
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_BORDER_COLOR as u32,
        (&border_color as *const u32).cast(),
        std::mem::size_of::<u32>() as u32,
    );
}

unsafe fn close_cozy_popup() {
    let existing = TRAY_STATE.with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut() {
            if let Some(state) = guard.as_mut() {
                return state.popup.take().map(|p| p.hwnd);
            }
        }
        None
    });

    if let Some(hwnd) = existing {
        if !hwnd.is_null() {
            DestroyWindow(hwnd);
        }
    }
}

unsafe fn open_cozy_popup() {
    close_cozy_popup();

    let cfg = TRAY_STATE.with(|slot| {
        slot.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.cfg.clone()))
    });
    let Some(cfg) = cfg else {
        return;
    };

    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);

    let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut work = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    if !monitor.is_null() {
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: work,
            rcWork: work,
            dwFlags: 0,
        };
        if GetMonitorInfoW(monitor, &mut mi) != 0 {
            work = mi.rcWork;
        }
    }

    let grows_upward = pt.y > (work.top + work.bottom) / 2;
    let hinstance = GetModuleHandleW(null());
    let class_w = to_wide_null(POPUP_WINDOW_CLASS);

    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        class_w.as_ptr(),
        null(),
        WS_POPUP,
        0,
        0,
        10,
        10,
        null_mut(),
        null_mut(),
        hinstance,
        null(),
    );
    if hwnd.is_null() {
        return;
    }

    let dpi = GetDpiForWindow(hwnd).max(96);
    let (w, h) = compute_popup_size(ExpandedSection::None, dpi);
    let rect = compute_popup_rect(pt, work, w, h, grows_upward);

    apply_popup_dwm_style(hwnd, resolve_cfg_dark(&cfg));
    SetWindowPos(
        hwnd,
        null_mut(),
        rect.left,
        rect.top,
        rect.right - rect.left,
        rect.bottom - rect.top,
        SWP_NOZORDER | SWP_NOACTIVATE,
    );

    TRAY_STATE.with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut() {
            if let Some(state) = guard.as_mut() {
                state.popup = Some(CozyPopupState {
                    hwnd,
                    expanded: ExpandedSection::None,
                    hovered_idx: None,
                    zones: Vec::new(),
                    anchor_pt: pt,
                    work_rect: work,
                    grows_upward,
                    tracking_leave: false,
                });
            }
        }
    });

    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn resize_cozy_popup(hwnd: HWND, expanded: ExpandedSection) {
    let dpi = GetDpiForWindow(hwnd).max(96);
    let (w, h) = compute_popup_size(expanded, dpi);
    let rect_opt = TRAY_STATE.with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut() {
            if let Some(state) = guard.as_mut() {
                if let Some(popup) = state.popup.as_mut() {
                    popup.expanded = expanded;
                    popup.hovered_idx = None;
                    return Some(compute_popup_rect(
                        popup.anchor_pt,
                        popup.work_rect,
                        w,
                        h,
                        popup.grows_upward,
                    ));
                }
            }
        }
        None
    });

    if let Some(rect) = rect_opt {
        SetWindowPos(
            hwnd,
            null_mut(),
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe extern "system" fn cozy_popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_ACTIVATE => {
            if (w_param as u32 & 0xFFFF) == WA_INACTIVE {
                close_cozy_popup();
            }
            0
        }
        WM_KEYDOWN => {
            if (w_param as u16) == VK_ESCAPE {
                close_cozy_popup();
            }
            0
        }
        WM_SETCURSOR => {
            let has_hover = TRAY_STATE.with(|slot| {
                slot.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().and_then(|s| s.popup.as_ref()?.hovered_idx))
                    .is_some()
            });
            let cursor = LoadCursorW(null_mut(), if has_hover { IDC_HAND } else { IDC_ARROW });
            SetCursor(cursor);
            1
        }
        WM_MOUSEMOVE => {
            let x = (l_param as i16) as i32;
            let y = ((l_param >> 16) as i16) as i32;
            let mut need_repaint = false;
            let mut need_track = false;

            TRAY_STATE.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(state) = guard.as_mut() {
                        if let Some(popup) = state.popup.as_mut() {
                            if !popup.tracking_leave {
                                popup.tracking_leave = true;
                                need_track = true;
                            }
                            let hit = popup.zones.iter().position(|z| {
                                x >= z.rect.left
                                    && x < z.rect.right
                                    && y >= z.rect.top
                                    && y < z.rect.bottom
                            });
                            if hit != popup.hovered_idx {
                                popup.hovered_idx = hit;
                                need_repaint = true;
                            }
                        }
                    }
                }
            });

            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut tme);
            }
            if need_repaint {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            let mut need_repaint = false;
            TRAY_STATE.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(state) = guard.as_mut() {
                        if let Some(popup) = state.popup.as_mut() {
                            popup.tracking_leave = false;
                            if popup.hovered_idx.take().is_some() {
                                need_repaint = true;
                            }
                        }
                    }
                }
            });
            if need_repaint {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            let x = (l_param as i16) as i32;
            let y = ((l_param >> 16) as i16) as i32;
            let hit_info = TRAY_STATE.with(|slot| {
                let guard = slot.try_borrow().ok()?;
                let state = guard.as_ref()?;
                let popup = state.popup.as_ref()?;
                let zone = popup.zones.iter().find(|z| {
                    x >= z.rect.left
                        && x < z.rect.right
                        && y >= z.rect.top
                        && y < z.rect.bottom
                })?;
                Some((zone.action, popup.expanded, state.cfg.enabled_vn))
            });

            if let Some((action, expanded, cur_vn)) = hit_info {
                match action {
                    PopupAction::SetVn(target_vn) => {
                        close_cozy_popup();
                        if cur_vn != target_vn {
                            emit_event(TrayEvent::ToggleEv);
                        }
                    }
                    PopupAction::ToggleMethodList => {
                        let next = if expanded == ExpandedSection::Method {
                            ExpandedSection::None
                        } else {
                            ExpandedSection::Method
                        };
                        resize_cozy_popup(hwnd, next);
                    }
                    PopupAction::ToggleCharsetList => {
                        let next = if expanded == ExpandedSection::Charset {
                            ExpandedSection::None
                        } else {
                            ExpandedSection::Charset
                        };
                        resize_cozy_popup(hwnd, next);
                    }
                    PopupAction::SelectMethod(method) => {
                        close_cozy_popup();
                        emit_event(TrayEvent::SetInputMethod(method));
                    }
                    PopupAction::SelectCharset(charset) => {
                        close_cozy_popup();
                        emit_event(TrayEvent::SetCharset(charset));
                    }
                    PopupAction::OpenSettings => {
                        close_cozy_popup();
                        emit_event(TrayEvent::OpenSettings);
                    }
                    PopupAction::Exit => {
                        close_cozy_popup();
                        emit_event(TrayEvent::Exit);
                    }
                }
            }
            0
        }
        WM_PAINT => {
            paint_cozy_popup(hwnd);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w_param, l_param),
    }
}

unsafe fn paint_cozy_popup(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    if hdc.is_null() {
        return;
    }

    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    GetClientRect(hwnd, &mut rc);
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);

    let snapshot = TRAY_STATE.with(|slot| {
        let guard = slot.try_borrow().ok()?;
        let state = guard.as_ref()?;
        let popup = state.popup.as_ref()?;
        Some((state.cfg.clone(), popup.expanded, popup.hovered_idx))
    });
    let Some((cfg, expanded, hovered_idx)) = snapshot else {
        EndPaint(hwnd, &ps);
        return;
    };

    let dpi = GetDpiForWindow(hwnd).max(96);
    let dark = resolve_cfg_dark(&cfg);
    let pal = popup_palette(dark);

    // Double-buffered offscreen bitmap for zero flicker.
    let mem_dc = CreateCompatibleDC(hdc);
    let mem_bmp = CreateCompatibleBitmap(hdc, w, h);
    let old_bmp = SelectObject(mem_dc, mem_bmp);

    let bg_brush = CreateSolidBrush(pal.bg);
    FillRect(mem_dc, &rc, bg_brush);
    DeleteObject(bg_brush);

    // Crisp 2px Cozy inner frame matching theme.
    let border_w = scale_px(2, dpi).max(1);
    let frame_pen = CreatePen(PS_SOLID, border_w, pal.border);
    let frame_brush = CreateSolidBrush(pal.bg);
    let old_pen = SelectObject(mem_dc, frame_pen);
    let old_brush = SelectObject(mem_dc, frame_brush);
    let corner_r = scale_px(10, dpi);
    RoundRect(mem_dc, 1, 1, w - 1, h - 1, corner_r, corner_r);
    SelectObject(mem_dc, old_pen);
    SelectObject(mem_dc, old_brush);
    DeleteObject(frame_pen);
    DeleteObject(frame_brush);

    let font_regular = create_ui_font(scale_px(13, dpi), FW_NORMAL);
    let font_semi = create_ui_font(scale_px(13, dpi), FW_SEMIBOLD);
    let font_bold = create_ui_font(scale_px(13, dpi), FW_BOLD);
    let font_small = create_ui_font(scale_px(12, dpi), FW_NORMAL);
    SetBkMode(mem_dc, TRANSPARENT as i32);

    let pad = scale_px(10, dpi);
    let mut y = pad;
    let mut zones: Vec<HitZone> = Vec::with_capacity(14);

    // 1. Top Segmented Pill Row: [ V Việt ] | [ E Anh ]
    let seg_h = scale_px(34, dpi);
    let gap = scale_px(6, dpi);
    let pill_w = (w - pad * 2 - gap) / 2;
    let v_rect = RECT {
        left: pad,
        top: y,
        right: pad + pill_w,
        bottom: y + seg_h,
    };
    let e_rect = RECT {
        left: v_rect.right + gap,
        top: y,
        right: w - pad,
        bottom: y + seg_h,
    };

    let v_idx = zones.len();
    zones.push(HitZone {
        rect: v_rect,
        action: PopupAction::SetVn(true),
    });
    let e_idx = zones.len();
    zones.push(HitZone {
        rect: e_rect,
        action: PopupAction::SetVn(false),
    });

    draw_mode_pill(
        mem_dc,
        v_rect,
        "V  Việt",
        cfg.enabled_vn,
        hovered_idx == Some(v_idx),
        pal.v_fill,
        pal.v_border,
        pal.v_text,
        &pal,
        font_bold,
        font_semi,
        dpi,
    );
    draw_mode_pill(
        mem_dc,
        e_rect,
        "E  Anh",
        !cfg.enabled_vn,
        hovered_idx == Some(e_idx),
        pal.e_fill,
        pal.e_border,
        pal.e_text,
        &pal,
        font_bold,
        font_semi,
        dpi,
    );

    y += seg_h + scale_px(8, dpi);
    draw_divider(mem_dc, pad, w - pad, y, pal.divider);
    y += 1 + scale_px(5, dpi);

    // 2. Kiểu gõ row (+ optional inline accordion)
    let row_h = scale_px(30, dpi);
    let method_rect = RECT {
        left: pad,
        top: y,
        right: w - pad,
        bottom: y + row_h,
    };
    let method_idx = zones.len();
    zones.push(HitZone {
        rect: method_rect,
        action: PopupAction::ToggleMethodList,
    });
    let method_chevron = if expanded == ExpandedSection::Method {
        "▴"
    } else {
        "▾"
    };
    let method_value = format!(
        "{} {}",
        cfg.input_method.display_name(UiLang::Vi),
        method_chevron
    );
    draw_kv_row(
        mem_dc,
        method_rect,
        "Kiểu gõ",
        &method_value,
        hovered_idx == Some(method_idx),
        expanded == ExpandedSection::Method,
        &pal,
        font_semi,
        font_small,
        dpi,
    );
    y += row_h;

    if expanded == ExpandedSection::Method {
        let sub_h = scale_px(26, dpi);
        let box_pad = scale_px(5, dpi);
        let box_h = sub_h * InputMethod::ALL.len() as i32 + box_pad * 2;
        let box_rect = RECT {
            left: pad,
            top: y + scale_px(2, dpi),
            right: w - pad,
            bottom: y + scale_px(2, dpi) + box_h,
        };
        draw_rounded_box(mem_dc, box_rect, pal.recessed, pal.divider, 1, scale_px(10, dpi));

        let mut sy = box_rect.top + box_pad;
        for &method in &InputMethod::ALL {
            let item_rect = RECT {
                left: box_rect.left + scale_px(4, dpi),
                top: sy,
                right: box_rect.right - scale_px(4, dpi),
                bottom: sy + sub_h,
            };
            let idx = zones.len();
            zones.push(HitZone {
                rect: item_rect,
                action: PopupAction::SelectMethod(method),
                    });
            draw_choice_row(
                mem_dc,
                item_rect,
                method.display_name(UiLang::Vi),
                cfg.input_method == method,
                hovered_idx == Some(idx),
                &pal,
                font_regular,
                font_semi,
                dpi,
            );
            sy += sub_h;
        }
        y = box_rect.bottom + scale_px(2, dpi);
    }

    // 3. Bảng mã row (+ optional inline accordion)
    let charset_rect = RECT {
        left: pad,
        top: y,
        right: w - pad,
        bottom: y + row_h,
    };
    let charset_idx = zones.len();
    zones.push(HitZone {
        rect: charset_rect,
        action: PopupAction::ToggleCharsetList,
    });
    let charset_chevron = if expanded == ExpandedSection::Charset {
        "▴"
    } else {
        "▾"
    };
    let charset_value = format!(
        "{} {}",
        cfg.charset.display_name(UiLang::Vi),
        charset_chevron
    );
    draw_kv_row(
        mem_dc,
        charset_rect,
        "Bảng mã",
        &charset_value,
        hovered_idx == Some(charset_idx),
        expanded == ExpandedSection::Charset,
        &pal,
        font_semi,
        font_small,
        dpi,
    );
    y += row_h;

    if expanded == ExpandedSection::Charset {
        let sub_h = scale_px(26, dpi);
        let box_pad = scale_px(5, dpi);
        let box_h = sub_h * Charset::ALL.len() as i32 + box_pad * 2;
        let box_rect = RECT {
            left: pad,
            top: y + scale_px(2, dpi),
            right: w - pad,
            bottom: y + scale_px(2, dpi) + box_h,
        };
        draw_rounded_box(mem_dc, box_rect, pal.recessed, pal.divider, 1, scale_px(10, dpi));

        let mut sy = box_rect.top + box_pad;
        for &charset in &Charset::ALL {
            let item_rect = RECT {
                left: box_rect.left + scale_px(4, dpi),
                top: sy,
                right: box_rect.right - scale_px(4, dpi),
                bottom: sy + sub_h,
            };
            let idx = zones.len();
            zones.push(HitZone {
                rect: item_rect,
                action: PopupAction::SelectCharset(charset),
                    });
            draw_choice_row(
                mem_dc,
                item_rect,
                charset.display_name(UiLang::Vi),
                cfg.charset == charset,
                hovered_idx == Some(idx),
                &pal,
                font_regular,
                font_semi,
                dpi,
            );
            sy += sub_h;
        }
        y = box_rect.bottom + scale_px(2, dpi);
    }

    y += scale_px(5, dpi);
    draw_divider(mem_dc, pad, w - pad, y, pal.divider);
    y += 1 + scale_px(5, dpi);

    // 4. Mở cài đặt
    let open_rect = RECT {
        left: pad,
        top: y,
        right: w - pad,
        bottom: y + row_h,
    };
    let open_idx = zones.len();
    zones.push(HitZone {
        rect: open_rect,
        action: PopupAction::OpenSettings,
    });
    draw_action_row(
        mem_dc,
        open_rect,
        "Mở cài đặt",
        hovered_idx == Some(open_idx),
        false,
        &pal,
        font_semi,
        dpi,
    );
    y += row_h;

    // 5. Thoát ViTV (Soft Coral hover)
    let exit_rect = RECT {
        left: pad,
        top: y,
        right: w - pad,
        bottom: y + row_h,
    };
    let exit_idx = zones.len();
    zones.push(HitZone {
        rect: exit_rect,
        action: PopupAction::Exit,
    });
    draw_action_row(
        mem_dc,
        exit_rect,
        "Thoát ViTV",
        hovered_idx == Some(exit_idx),
        true,
        &pal,
        font_semi,
        dpi,
    );

    // Store computed hit zones back on popup state.
    TRAY_STATE.with(|slot| {
        if let Ok(mut guard) = slot.try_borrow_mut() {
            if let Some(state) = guard.as_mut() {
                if let Some(popup) = state.popup.as_mut() {
                    popup.zones = zones;
                }
            }
        }
    });

    BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);

    DeleteObject(font_regular);
    DeleteObject(font_semi);
    DeleteObject(font_bold);
    DeleteObject(font_small);
    SelectObject(mem_dc, old_bmp);
    DeleteObject(mem_bmp);
    DeleteDC(mem_dc);
    EndPaint(hwnd, &ps);
}

unsafe fn create_ui_font(height_px: i32, weight: u32) -> HFONT {
    let face = to_wide_null("Segoe UI");
    CreateFontW(
        -height_px,
        0,
        0,
        0,
        weight as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH | FF_SWISS) as u32,
        face.as_ptr(),
    )
}

unsafe fn draw_rounded_box(
    hdc: HDC,
    rect: RECT,
    fill: u32,
    stroke: u32,
    stroke_w: i32,
    radius: i32,
) {
    let brush = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, stroke_w.max(1), stroke);
    let old_b = SelectObject(hdc, brush);
    let old_p = SelectObject(hdc, pen);
    RoundRect(hdc, rect.left, rect.top, rect.right, rect.bottom, radius, radius);
    SelectObject(hdc, old_b);
    SelectObject(hdc, old_p);
    DeleteObject(brush);
    DeleteObject(pen);
}

unsafe fn draw_divider(hdc: HDC, x1: i32, x2: i32, y: i32, color: u32) {
    let pen = CreatePen(PS_SOLID, 1, color);
    let old = SelectObject(hdc, pen);
    MoveToEx(hdc, x1, y, null_mut());
    LineTo(hdc, x2, y);
    SelectObject(hdc, old);
    DeleteObject(pen);
}

unsafe fn draw_text(hdc: HDC, mut rect: RECT, text: &str, color: u32, font: HFONT, flags: u32) {
    let wide = to_wide_null(text);
    let old_f = SelectObject(hdc, font);
    SetTextColor(hdc, color);
    DrawTextW(
        hdc,
        wide.as_ptr(),
        (wide.len() - 1) as i32,
        &mut rect,
        flags | DT_SINGLELINE | DT_VCENTER,
    );
    SelectObject(hdc, old_f);
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_mode_pill(
    hdc: HDC,
    rect: RECT,
    label: &str,
    active: bool,
    hovered: bool,
    active_fill: u32,
    active_border: u32,
    active_text: u32,
    pal: &PopupPalette,
    font_bold: HFONT,
    font_semi: HFONT,
    dpi: u32,
) {
    let radius = scale_px(10, dpi);
    let (fill, stroke, stroke_w, text_col, font) = if active {
        (
            active_fill,
            active_border,
            scale_px(2, dpi).max(1),
            active_text,
            font_bold,
        )
    } else if hovered {
        (pal.hover, pal.border, 1, pal.ink_primary, font_semi)
    } else {
        (pal.surface, pal.divider, 1, pal.ink_secondary, font_semi)
    };
    draw_rounded_box(hdc, rect, fill, stroke, stroke_w, radius);
    draw_text(hdc, rect, label, text_col, font, DT_CENTER);
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_kv_row(
    hdc: HDC,
    rect: RECT,
    label: &str,
    value: &str,
    hovered: bool,
    expanded: bool,
    pal: &PopupPalette,
    font_label: HFONT,
    font_val: HFONT,
    dpi: u32,
) {
    if hovered || expanded {
        let bg = if hovered { pal.hover } else { pal.recessed };
        draw_rounded_box(hdc, rect, bg, bg, 1, scale_px(8, dpi));
    }
    let inset = scale_px(8, dpi);
    let left_rc = RECT {
        left: rect.left + inset,
        top: rect.top,
        right: rect.left + scale_px(76, dpi),
        bottom: rect.bottom,
    };
    let right_rc = RECT {
        left: left_rc.right,
        top: rect.top,
        right: rect.right - inset,
        bottom: rect.bottom,
    };
    draw_text(hdc, left_rc, label, pal.ink_primary, font_label, DT_LEFT);
    draw_text(
        hdc,
        right_rc,
        value,
        pal.ink_secondary,
        font_val,
        DT_RIGHT | DT_END_ELLIPSIS,
    );
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_choice_row(
    hdc: HDC,
    rect: RECT,
    label: &str,
    selected: bool,
    hovered: bool,
    pal: &PopupPalette,
    font_regular: HFONT,
    font_semi: HFONT,
    dpi: u32,
) {
    if hovered {
        draw_rounded_box(hdc, rect, pal.hover, pal.hover, 1, scale_px(6, dpi));
    } else if selected {
        draw_rounded_box(hdc, rect, pal.surface, pal.divider, 1, scale_px(6, dpi));
    }

    let check_rc = RECT {
        left: rect.left + scale_px(6, dpi),
        top: rect.top,
        right: rect.left + scale_px(22, dpi),
        bottom: rect.bottom,
    };
    let text_rc = RECT {
        left: check_rc.right + scale_px(2, dpi),
        top: rect.top,
        right: rect.right - scale_px(6, dpi),
        bottom: rect.bottom,
    };

    if selected {
        draw_text(hdc, check_rc, "✓", pal.check_accent, font_semi, DT_CENTER);
        draw_text(
            hdc,
            text_rc,
            label,
            pal.ink_primary,
            font_semi,
            DT_LEFT | DT_END_ELLIPSIS,
        );
    } else {
        draw_text(
            hdc,
            text_rc,
            label,
            pal.ink_secondary,
            font_regular,
            DT_LEFT | DT_END_ELLIPSIS,
        );
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_action_row(
    hdc: HDC,
    rect: RECT,
    label: &str,
    hovered: bool,
    is_exit: bool,
    pal: &PopupPalette,
    font: HFONT,
    dpi: u32,
) {
    let text_col = if hovered && is_exit {
        draw_rounded_box(
            hdc,
            rect,
            pal.exit_hover_bg,
            pal.exit_hover_bg,
            1,
            scale_px(8, dpi),
        );
        pal.exit_hover_text
    } else if hovered {
        draw_rounded_box(hdc, rect, pal.hover, pal.hover, 1, scale_px(8, dpi));
        pal.ink_primary
    } else if is_exit {
        pal.ink_secondary
    } else {
        pal.ink_primary
    };

    let text_rc = RECT {
        left: rect.left + scale_px(8, dpi),
        top: rect.top,
        right: rect.right - scale_px(8, dpi),
        bottom: rect.bottom,
    };
    draw_text(hdc, text_rc, label, text_col, font, DT_LEFT);
}

fn build_notify_icon_data(
    hwnd: HWND,
    cfg: &AppConfig,
    icon_v: HICON,
    icon_e: HICON,
) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY_CALLBACK;
    nid.hIcon = if cfg.enabled_vn { icon_v } else { icon_e };

    let tip = if cfg.enabled_vn {
        format!(
            "ViTV: Tiếng Việt ({} · {})",
            cfg.input_method.display_name(UiLang::Vi),
            cfg.charset.display_name(UiLang::Vi)
        )
    } else {
        "ViTV: Tiếng Anh (E)".to_string()
    };

    let wide: Vec<u16> = tip.encode_utf16().take(nid.szTip.len() - 1).collect();
    for (dst, src) in nid.szTip.iter_mut().zip(wide.iter()) {
        *dst = *src;
    }
    nid
}

/* ============================================================================
   4x Supersampled Transparent Letter-Only Cozy Tray Icons (~78-80% fill)
   ============================================================================ */

/// Generate a crisp, 4x supersampled (128x128 -> 32x32) letter-only Cozy icon on a 100% transparent
/// background (NO square box or frame), centered with ~78-80% vertical fill so edges never clip:
/// - `V` (Vietnamese): plump rounded Honey Gold (`#F7CA63`) fill + subtle warm cream highlight +
///   crisp `#342923` espresso outline (~2px at 32px).
/// - `E` (English): plump rounded Sky Pastel (`#8AC7F2`) fill + subtle light-sky highlight +
///   crisp `#342923` espresso outline (~2px at 32px).
pub(crate) fn render_cozy_badge_rgba(is_vn: bool, size: u32) -> Vec<u8> {
    let ss: u32 = 4;
    let hi_size = size * ss;
    let inv_half = 2.0 / hi_size as f32;
    let aa_width = inv_half * 0.9;

    let (fill_r, fill_g, fill_b, hi_r, hi_g, hi_b) = if is_vn {
        (247.0f32, 202.0f32, 99.0f32, 255.0f32, 245.0f32, 207.0f32)
    } else {
        (138.0f32, 199.0f32, 242.0f32, 216.0f32, 240.0f32, 255.0f32)
    };
    let (ink_r, ink_g, ink_b) = (52.0f32, 41.0f32, 35.0f32);

    let mut out = vec![0u8; (size * size * 4) as usize];
    let samples_per_px = (ss * ss) as f32;

    for y in 0..size {
        for x in 0..size {
            let mut acc_r = 0.0f32;
            let mut acc_g = 0.0f32;
            let mut acc_b = 0.0f32;
            let mut acc_a = 0.0f32;

            for sy in 0..ss {
                let ny = ((y * ss + sy) as f32 + 0.5) * inv_half - 1.0;
                for sx in 0..ss {
                    let nx = ((x * ss + sx) as f32 + 0.5) * inv_half - 1.0;

                    let (spine_d, fill_r_rad, outline_w) = if is_vn {
                        (sdf_cozy_letter_v(nx, ny), 0.175, 0.115)
                    } else {
                        (sdf_cozy_letter_e(nx, ny), 0.130, 0.105)
                    };

                    let outer_d = spine_d - (fill_r_rad + outline_w);
                    let alpha = smoothstep(aa_width, -aa_width, outer_d);
                    if alpha <= 0.0 {
                        continue;
                    }

                    let fill_d = spine_d - fill_r_rad;
                    let fill_mask = smoothstep(aa_width, -aa_width, fill_d);

                    let highlight_d = if is_vn {
                        sdf_cozy_letter_v(nx + 0.040, ny + 0.048) - (fill_r_rad * 0.58)
                    } else {
                        sdf_cozy_letter_e(nx + 0.035, ny + 0.042) - (fill_r_rad * 0.55)
                    };
                    let top_bias = ((0.45 - ny) * 0.7).clamp(0.0, 1.0);
                    let highlight_t = smoothstep(0.05, -0.03, highlight_d) * top_bias * 0.42;

                    let body_r = fill_r + (hi_r - fill_r) * highlight_t;
                    let body_g = fill_g + (hi_g - fill_g) * highlight_t;
                    let body_b = fill_b + (hi_b - fill_b) * highlight_t;

                    let pr = ink_r + (body_r - ink_r) * fill_mask;
                    let pg = ink_g + (body_g - ink_g) * fill_mask;
                    let pb = ink_b + (body_b - ink_b) * fill_mask;

                    acc_r += pr * alpha;
                    acc_g += pg * alpha;
                    acc_b += pb * alpha;
                    acc_a += alpha;
                }
            }

            let idx = ((y * size + x) * 4) as usize;
            if acc_a > 1e-4 {
                let avg_a = acc_a / samples_per_px;
                let r = (acc_r / acc_a).round().clamp(0.0, 255.0) as u8;
                let g = (acc_g / acc_a).round().clamp(0.0, 255.0) as u8;
                let b = (acc_b / acc_a).round().clamp(0.0, 255.0) as u8;
                let a = (avg_a * 255.0).round().clamp(0.0, 255.0) as u8;
                out[idx] = r;
                out[idx + 1] = g;
                out[idx + 2] = b;
                out[idx + 3] = a;
            }
        }
    }

    out
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn sdf_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = (bax * bax + bay * bay).max(1e-6);
    let h = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    (pax - bax * h).hypot(pay - bay * h)
}

/// Plump rounded cozy hand-lettered `V` (~78-80% canvas height, centered cleanly).
fn sdf_cozy_letter_v(x: f32, y: f32) -> f32 {
    let left_arm = sdf_segment(x, y, -0.50, -0.50, 0.0, 0.49);
    let right_arm = sdf_segment(x, y, 0.50, -0.50, 0.0, 0.49);
    left_arm.min(right_arm)
}

/// Plump rounded cozy hand-lettered `E` (~78-80% canvas height, centered cleanly with ~3px padding).
fn sdf_cozy_letter_e(x: f32, y: f32) -> f32 {
    let stem = sdf_segment(x, y, -0.41, -0.55, -0.41, 0.55);
    let top = sdf_segment(x, y, -0.41, -0.55, 0.43, -0.55);
    let mid = sdf_segment(x, y, -0.41, 0.0, 0.30, 0.0);
    let bot = sdf_segment(x, y, -0.41, 0.55, 0.43, 0.55);
    stem.min(top).min(mid).min(bot)
}

fn create_tray_hicon(is_vn: bool) -> Option<HICON> {
    let size: u32 = 32;
    let rgba = render_cozy_badge_rgba(is_vn, size);

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: -(size as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [std::mem::zeroed()],
        };

        let mut bits: *mut std::ffi::c_void = null_mut();
        let hbm_color: HBITMAP =
            CreateDIBSection(null_mut(), &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if hbm_color.is_null() || bits.is_null() {
            return None;
        }

        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (size * size * 4) as usize);
        let row_bytes = (size / 8) as usize;
        let mut mask_bytes = vec![0u8; row_bytes * size as usize];

        for y in 0..size {
            for x in 0..size {
                let p = ((y * size + x) * 4) as usize;
                let a = rgba[p + 3];
                if a == 0 {
                    dst[p] = 0;
                    dst[p + 1] = 0;
                    dst[p + 2] = 0;
                    dst[p + 3] = 0;
                    mask_bytes[y as usize * row_bytes + (x / 8) as usize] |= 0x80 >> (x % 8);
                } else {
                    dst[p] = rgba[p + 2];
                    dst[p + 1] = rgba[p + 1];
                    dst[p + 2] = rgba[p];
                    dst[p + 3] = a;
                }
            }
        }

        let hbm_mask: HBITMAP = CreateBitmap(
            size as i32,
            size as i32,
            1,
            1,
            mask_bytes.as_ptr().cast(),
        );
        if hbm_mask.is_null() {
            DeleteObject(hbm_color.cast());
            return None;
        }

        let icon_info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hicon = CreateIconIndirect(&icon_info);
        DeleteObject(hbm_color.cast());
        DeleteObject(hbm_mask.cast());

        if hicon.is_null() {
            None
        } else {
            Some(hicon)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_letter_icons_have_transparent_background_and_balanced_padding() {
        for is_vn in [true, false] {
            let img = render_cozy_badge_rgba(is_vn, 32);
            assert_eq!(img.len(), 32 * 32 * 4);

            // Outer corners and top/bottom edge rows must remain 100% transparent so nothing clips.
            assert_eq!(img[3], 0, "top-left corner must be transparent");
            assert_eq!(img[(31 * 4) + 3], 0, "top-right corner must be transparent");
            assert_eq!(img[((31 * 32) * 4) + 3], 0, "bottom-left corner must be transparent");
            assert_eq!(
                img[((31 * 32 + 31) * 4) + 3],
                0,
                "bottom-right corner must be transparent"
            );
            for x in 0..32 {
                assert_eq!(img[(x * 4) + 3], 0, "row 0 must stay unclipped");
                assert_eq!(img[((31 * 32 + x) * 4) + 3], 0, "row 31 must stay unclipped");
            }

            let mut min_y = 32usize;
            let mut max_y = 0usize;
            for y in 0..32 {
                for x in 0..32 {
                    if img[((y * 32 + x) * 4) + 3] > 32 {
                        min_y = min_y.min(y);
                        max_y = max_y.max(y);
                    }
                }
            }
            let span = max_y.saturating_sub(min_y) + 1;
            assert!(
                (24..=27).contains(&span),
                "expected ~78-80% vertical fill (24..=27px), got {span}/32 (min_y={min_y}, max_y={max_y})"
            );
        }

        let v_img = render_cozy_badge_rgba(true, 32);
        assert_eq!(v_img[((4 * 32 + 16) * 4) + 3], 0);
        let e_img = render_cozy_badge_rgba(false, 32);
        assert_ne!(v_img, e_img);
    }

    #[test]
    fn cozy_popup_rect_clamps_inside_work_area() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let (w, h) = compute_popup_size(ExpandedSection::Method, 96);
        let rc = compute_popup_rect(POINT { x: 1900, y: 1035 }, work, w, h, true);
        assert!(rc.left >= work.left);
        assert!(rc.top >= work.top);
        assert!(rc.right <= work.right);
        assert!(rc.bottom <= work.bottom);
    }

    #[test]
    fn emit_callbacks_release_borrow_so_reentrant_update_succeeds() {
        use std::cell::Cell;

        let ev_updated = Rc::new(Cell::new(false));
        let wake_updated = Rc::new(Cell::new(false));
        let ev_flag = Rc::clone(&ev_updated);
        let wake_flag = Rc::clone(&wake_updated);

        TRAY_STATE.with(|slot| {
            *slot.borrow_mut() = Some(TrayState {
                hwnd: null_mut(),
                cfg: AppConfig::default(),
                icon_v: null_mut(),
                icon_e: null_mut(),
                taskbar_created_msg: 0,
                just_dbl_clicked: false,
                popup: None,
                on_event: Rc::new(move |_| {
                    // Simulate `TrayIcon::update(&cfg)` borrowing `TRAY_STATE` mutably inside `on_event`.
                    TRAY_STATE.with(|inner| {
                        let mut guard = inner.try_borrow_mut().expect("no BorrowMutError on_event");
                        if let Some(st) = guard.as_mut() {
                            st.cfg.enabled_vn = !st.cfg.enabled_vn;
                            ev_flag.set(true);
                        }
                    });
                }),
                on_wake: Rc::new(move || {
                    // Simulate `TrayIcon::update(&cfg)` borrowing `TRAY_STATE` mutably inside `on_wake`.
                    TRAY_STATE.with(|inner| {
                        let mut guard = inner.try_borrow_mut().expect("no BorrowMutError on_wake");
                        if let Some(st) = guard.as_mut() {
                            st.cfg.enabled_vn = !st.cfg.enabled_vn;
                            wake_flag.set(true);
                        }
                    });
                }),
            });
        });

        emit_event(TrayEvent::ToggleEv);
        emit_wake();

        TRAY_STATE.with(|slot| {
            *slot.borrow_mut() = None;
        });

        assert!(ev_updated.get());
        assert!(wake_updated.get());
    }
}
