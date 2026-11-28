use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Accessibility::{
    SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK,
};
use windows_sys::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, EVENT_SYSTEM_FOREGROUND,
    GWL_EXSTYLE, GWL_STYLE, WINEVENT_OUTOFCONTEXT, WS_CAPTION, WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::config::normalize_exe_name;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ForegroundInfo {
    pub hwnd: isize,
    pub exe: String,
    pub class_name: String,
    pub is_game: bool,
    pub is_chromium: bool,
}

const CHROMIUM_BROWSERS: &[&str] = &[
    "chrome.exe",
    "msedge.exe",
    "brave.exe",
    "opera.exe",
    "opera_gx.exe",
    "vivaldi.exe",
    "arc.exe",
    "chromium.exe",
    "coccoc.exe",
];

const GAME_ENGINE_CLASSES: &[&str] = &[
    "UnityWndClass",
    "UnrealWindow",
    "LaunchUnrealUWindowsClient",
    "SDL_app",
    "GLFW30",
    "CryENGINE",
    "RiotWindowClass",
    "Valve001",
    "D3DProxyWindow",
    "Direct3DWindowClass",
    "Godot_Engine",
    "LWJGL",
    "Frostbite",
    "Source2",
];

const NON_GAME_EXES: &[&str] = &[
    "explorer.exe",
    "vitv.exe",
    "chrome.exe",
    "msedge.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
    "arc.exe",
    "chromium.exe",
    "coccoc.exe",
    "firefox.exe",
    "code.exe",
    "devenv.exe",
    "notepad.exe",
    "notepad++.exe",
    "windowsterminal.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "discord.exe",
    "slack.exe",
    "telegram.exe",
    "zalo.exe",
    "vlc.exe",
    "mpv.exe",
    "potplayermini64.exe",
    "applicationframehost.exe",
    "shellexperiencehost.exe",
    "searchhost.exe",
    "startmenuexperiencehost.exe",
];

const SHELL_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
];

/// Query metadata about the currently active foreground window.
pub fn get_foreground_info() -> ForegroundInfo {
    let hwnd = unsafe { GetForegroundWindow() };
    get_window_info(hwnd)
}

pub(crate) fn get_window_info(hwnd: HWND) -> ForegroundInfo {
    if hwnd.is_null() {
        return ForegroundInfo::default();
    }
    let exe = get_window_exe(hwnd).unwrap_or_default();
    let class_name = get_window_class(hwnd);
    let is_chromium = is_chromium_browser(&exe, &class_name);
    let is_game = is_game_window(hwnd as isize, &exe);
    ForegroundInfo {
        hwnd: hwnd as isize,
        exe,
        class_name,
        is_game,
        is_chromium,
    }
}

/// Detect whether a window belongs to the Windows taskbar, system tray, notification overflow,
/// Start/Search overlay, or ViTV's own windows. These should never hijack `active_app` or get
/// recorded into per-app `app_modes`.
pub fn is_shell_tray_or_overlay(exe: &str, class_name: &str) -> bool {
    let normalized = normalize_exe_name(exe);
    if normalized == "vitv.exe" {
        return true;
    }

    const OVERLAY_CLASSES: &[&str] = &[
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "NotifyIconOverflowWindow",
        "TopLevelWindowForOverflowXamlIsland",
        "ViTV_CozyTrayPopup",
        "TrayNotifyWnd",
        "Progman",
        "WorkerW",
    ];
    if OVERLAY_CLASSES
        .iter()
        .any(|c| class_name.eq_ignore_ascii_case(c))
    {
        return true;
    }

    if class_name.eq_ignore_ascii_case("Windows.UI.Core.CoreWindow")
        && matches!(
            normalized.as_str(),
            "explorer.exe"
                | "shellexperiencehost.exe"
                | "searchhost.exe"
                | "startmenuexperiencehost.exe"
        )
    {
        return true;
    }

    false
}

/// Detect whether the given window / executable belongs to a Chromium-based browser
/// whose omnibox inline-autocomplete benefits from `ChromiumFix`.
pub fn is_chromium_browser(exe: &str, class_name: &str) -> bool {
    let normalized = normalize_exe_name(exe);
    if !normalized.is_empty() {
        return CHROMIUM_BROWSERS.contains(&normalized.as_str());
    }
    class_name == "Chrome_WidgetWin_1"
}

/// Detect whether a window is likely a fullscreen or engine-backed game.
pub fn is_game_window(hwnd: isize, exe: &str) -> bool {
    let hwnd_ptr = hwnd as HWND;
    if hwnd_ptr.is_null() {
        return false;
    }

    let normalized = normalize_exe_name(exe);
    let class_name = get_window_class(hwnd_ptr);

    if SHELL_CLASSES.iter().any(|c| class_name.eq_ignore_ascii_case(c)) {
        return false;
    }

    // Known game engine window classes are always treated as games.
    if GAME_ENGINE_CLASSES
        .iter()
        .any(|c| class_name.eq_ignore_ascii_case(c))
    {
        return true;
    }

    // Check Windows Shell user notification state (Direct3D exclusive fullscreen).
    unsafe {
        let mut state: i32 = 0;
        if SHQueryUserNotificationState(&mut state) == 0 {
            if state == QUNS_RUNNING_D3D_FULL_SCREEN {
                return true;
            }
            if state == QUNS_BUSY && !is_known_non_game(&normalized) {
                return true;
            }
        }
    }

    if is_known_non_game(&normalized) {
        return false;
    }

    // Borderless fullscreen heuristic for unknown executables.
    unsafe {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(hwnd_ptr, &mut rect) == 0 {
            return false;
        }
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width <= 0 || height <= 0 {
            return false;
        }

        let monitor = MonitorFromWindow(hwnd_ptr, MONITOR_DEFAULTTONEAREST);
        if monitor.is_null() {
            return false;
        }
        let mut mon_info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            rcWork: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            dwFlags: 0,
        };
        if GetMonitorInfoW(monitor, &mut mon_info) == 0 {
            return false;
        }

        let covers_monitor = rect.left <= mon_info.rcMonitor.left
            && rect.top <= mon_info.rcMonitor.top
            && rect.right >= mon_info.rcMonitor.right
            && rect.bottom >= mon_info.rcMonitor.bottom;

        if covers_monitor {
            let style = GetWindowLongPtrW(hwnd_ptr, GWL_STYLE) as u32;
            let borderless = (style & WS_CAPTION) != WS_CAPTION || (style & WS_POPUP) != 0;
            if borderless {
                return true;
            }
        }
    }

    false
}

fn is_known_non_game(normalized_exe: &str) -> bool {
    normalized_exe.is_empty() || NON_GAME_EXES.contains(&normalized_exe)
}

/// Enumerate visible top-level GUI windows and return a sorted, deduplicated list of `.exe` names.
pub fn list_running_gui_apps() -> Vec<String> {
    let mut apps = BTreeSet::<String>::new();
    let ptr = (&mut apps as *mut BTreeSet<String>) as LPARAM;
    unsafe {
        EnumWindows(Some(enum_windows_proc), ptr);
    }
    apps.into_iter().collect()
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    if GetWindowTextLengthW(hwnd) == 0 {
        return 1;
    }

    let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    if (ex_style & WS_EX_TOOLWINDOW) != 0 {
        return 1;
    }

    // Skip cloaked UWP background windows.
    let mut cloaked: u32 = 0;
    let hr = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED as u32,
        (&mut cloaked as *mut u32).cast(),
        std::mem::size_of::<u32>() as u32,
    );
    if hr == 0 && cloaked != 0 {
        return 1;
    }

    if let Some(exe) = get_window_exe(hwnd) {
        if !exe.is_empty() && exe != "vitv.exe" {
            let set = &mut *(lparam as *mut BTreeSet<String>);
            set.insert(exe);
        }
    }
    1
}

fn get_window_exe(hwnd: HWND) -> Option<String> {
    unsafe {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }

        let mut buf = [0u16; 512];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(process);

        if ok == 0 || size == 0 {
            return None;
        }

        let full_path = String::from_utf16_lossy(&buf[..size as usize]);
        let normalized = normalize_exe_name(&full_path);
        if normalized.is_empty() {
            None
        } else {
            Some(normalized)
        }
    }
}

fn get_window_class(hwnd: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 128];
        let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len > 0 {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        }
    }
}

thread_local! {
    static FOREGROUND_CALLBACK: RefCell<Option<Box<dyn Fn(ForegroundInfo) + 'static>>> =
        const { RefCell::new(None) };
}

/// Event-driven foreground window watcher backed by `SetWinEventHook` (0% idle CPU).
pub struct ForegroundWatcher {
    hook: HWINEVENTHOOK,
}

impl ForegroundWatcher {
    pub fn install(on_change: Box<dyn Fn(ForegroundInfo) + 'static>) -> Result<Self, String> {
        FOREGROUND_CALLBACK.with(|slot| {
            *slot.borrow_mut() = Some(on_change);
        });

        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                null_mut(),
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };

        if hook.is_null() {
            FOREGROUND_CALLBACK.with(|slot| {
                *slot.borrow_mut() = None;
            });
            return Err("SetWinEventHook(EVENT_SYSTEM_FOREGROUND) failed".to_string());
        }

        Ok(Self { hook })
    }
}

impl Drop for ForegroundWatcher {
    fn drop(&mut self) {
        if !self.hook.is_null() {
            unsafe {
                UnhookWinEvent(self.hook);
            }
            self.hook = null_mut();
        }
        FOREGROUND_CALLBACK.with(|slot| {
            *slot.borrow_mut() = None;
        });
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if event != EVENT_SYSTEM_FOREGROUND || hwnd.is_null() {
        return;
    }
    let info = get_window_info(hwnd);
    FOREGROUND_CALLBACK.with(|slot| {
        if let Some(cb) = slot.borrow().as_ref() {
            cb(info);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chromium_browser_detection() {
        assert!(is_chromium_browser("chrome.exe", "Chrome_WidgetWin_1"));
        assert!(is_chromium_browser("Brave.EXE", "Chrome_WidgetWin_1"));
        assert!(is_chromium_browser("msedge.exe", ""));
        assert!(is_chromium_browser("coccoc.exe", "Chrome_WidgetWin_1"));
        assert!(!is_chromium_browser("code.exe", "Chrome_WidgetWin_1"));
        assert!(!is_chromium_browser("notepad.exe", "Notepad"));
    }

    #[test]
    fn shell_tray_and_overlay_detection() {
        assert!(is_shell_tray_or_overlay("explorer.exe", "Shell_TrayWnd"));
        assert!(is_shell_tray_or_overlay(
            "explorer.exe",
            "NotifyIconOverflowWindow"
        ));
        assert!(is_shell_tray_or_overlay(
            "explorer.exe",
            "TopLevelWindowForOverflowXamlIsland"
        ));
        assert!(is_shell_tray_or_overlay("vitv.exe", "ViTV_CozyTrayPopup"));
        assert!(is_shell_tray_or_overlay("ViTV.exe", "WRY_WINDOW"));
        assert!(is_shell_tray_or_overlay(
            "shellexperiencehost.exe",
            "Windows.UI.Core.CoreWindow"
        ));
        // Normal File Explorer folder window must NOT be filtered out.
        assert!(!is_shell_tray_or_overlay("explorer.exe", "CabinetWClass"));
        assert!(!is_shell_tray_or_overlay("notepad.exe", "Notepad"));
    }
}
