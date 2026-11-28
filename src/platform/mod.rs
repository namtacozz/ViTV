pub mod apps;
pub mod hook;
pub mod system;
pub mod tray;
pub mod webview;

use windows_sys::Win32::UI::WindowsAndMessaging::WM_APP;

/// Window class name for the hidden Win32 tray & IPC message window.
pub const TRAY_WINDOW_CLASS: &str = "ViTV_TrayWindow";

/// Posted (including by a second instance) to open/focus the Settings window.
pub const WM_VITV_SHOW_SETTINGS: u32 = WM_APP + 100;

/// Posted from background/UI threads to wake the main thread and drain queued actions.
pub const WM_VITV_WAKE: u32 = WM_APP + 101;
