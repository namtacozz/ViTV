#![cfg_attr(not(test), windows_subsystem = "windows")]

pub mod config;
pub mod engine;
pub mod platform;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::env;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND,
};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, FindWindowW, GetMessageW, PostMessageW, PostQuitMessage, TranslateMessage,
    MSG,
};

use crate::config::{
    normalize_exe_name, AppConfig, RuntimeInfo, UiCommand, UiEvent, APP_VERSION,
};
use crate::platform::apps::{self, ForegroundInfo, ForegroundWatcher};
use crate::platform::hook::HookManager;
use crate::platform::system;
use crate::platform::tray::{TrayEvent, TrayIcon};
use crate::platform::webview::{self, WebViewHandle};
use crate::platform::{TRAY_WINDOW_CLASS, WM_VITV_SHOW_SETTINGS, WM_VITV_WAKE};

const SINGLE_INSTANCE_MUTEX_GLOBAL: &str = "Global\\ViTV_SingleInstance_Mutex";
const SINGLE_INSTANCE_MUTEX_LOCAL: &str = "Local\\ViTV_SingleInstance_Mutex";

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    fn acquire() -> Result<Self, bool> {
        unsafe {
            let global_w = to_wide_null(SINGLE_INSTANCE_MUTEX_GLOBAL);
            let mut handle = CreateMutexW(null(), 0, global_w.as_ptr());
            if handle.is_null() {
                let local_w = to_wide_null(SINGLE_INSTANCE_MUTEX_LOCAL);
                handle = CreateMutexW(null(), 0, local_w.as_ptr());
            }
            if handle.is_null() {
                // Failed to create mutex due to OS error; allow running rather than crashing.
                return Ok(Self { handle: null_mut() });
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(handle);
                return Err(true);
            }
            Ok(Self { handle })
        }
    }

    fn release(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
            self.handle = null_mut();
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.release();
    }
}

fn notify_existing_instance() {
    let class_w = to_wide_null(TRAY_WINDOW_CLASS);
    unsafe {
        let hwnd = FindWindowW(class_w.as_ptr(), null());
        if !hwnd.is_null() {
            let _ = PostMessageW(hwnd, WM_VITV_SHOW_SETTINGS, 0, 0);
        }
    }
}

fn has_silent_flag() -> bool {
    env::args().skip(1).any(|arg| {
        let lower = arg.to_ascii_lowercase();
        lower == "--silent" || lower == "-silent" || lower == "/silent"
    })
}

enum InternalAction {
    UiCmd(UiCommand),
    PushState,
    ToggleEvFromHook,
}

struct AppController {
    config: Arc<RwLock<AppConfig>>,
    active_app: Arc<RwLock<ForegroundInfo>>,
    recording_hotkey: Arc<AtomicBool>,
    webview_handle: Arc<Mutex<Option<WebViewHandle>>>,
    webview_opening: Arc<AtomicBool>,
    pending_actions: Arc<Mutex<VecDeque<InternalAction>>>,
    tray_hwnd: Arc<std::sync::atomic::AtomicIsize>,
    tray: Option<TrayIcon>,
    hook: Option<HookManager>,
    watcher: Option<ForegroundWatcher>,
    instance_guard: Option<SingleInstanceGuard>,
    is_admin: bool,
    running_apps_cache: Vec<String>,
}

impl AppController {
    fn new(
        initial_cfg: AppConfig,
        is_admin: bool,
        instance_guard: SingleInstanceGuard,
    ) -> Self {
        let fg = apps::get_foreground_info();
        let initial_app = if apps::is_shell_tray_or_overlay(&fg.exe, &fg.class_name) {
            ForegroundInfo::default()
        } else {
            fg
        };
        Self {
            config: Arc::new(RwLock::new(initial_cfg)),
            active_app: Arc::new(RwLock::new(initial_app)),
            recording_hotkey: Arc::new(AtomicBool::new(false)),
            webview_handle: Arc::new(Mutex::new(None)),
            webview_opening: Arc::new(AtomicBool::new(false)),
            pending_actions: Arc::new(Mutex::new(VecDeque::new())),
            tray_hwnd: Arc::new(std::sync::atomic::AtomicIsize::new(0)),
            tray: None,
            hook: None,
            watcher: None,
            instance_guard: Some(instance_guard),
            is_admin,
            running_apps_cache: Vec::new(),
        }
    }

    fn snapshot_config(&self) -> AppConfig {
        self.config
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    fn build_state_event(&self) -> UiEvent {
        let config = self.snapshot_config();
        let active_exe = self
            .active_app
            .read()
            .map(|g| g.exe.clone())
            .unwrap_or_default();
        let runtime = RuntimeInfo {
            is_admin: self.is_admin,
            system_dark: system::is_system_dark_mode(),
            active_exe,
            version: APP_VERSION.to_string(),
            running_apps: self.running_apps_cache.clone(),
        };
        UiEvent::State { config, runtime }
    }

    fn push_state_to_webview(&self) {
        let event = self.build_state_event();
        if let Ok(mut guard) = self.webview_handle.lock() {
            if let Some(handle) = guard.as_ref() {
                if !handle.send_event(&event) {
                    *guard = None;
                }
            }
        }
    }

    fn reset_engine(&self) {
        if let Some(hook) = &self.hook {
            hook.reset_engine();
        }
    }

    fn update_tray(&self, cfg: &AppConfig) {
        if let Some(tray) = &self.tray {
            tray.update(cfg);
        }
    }

    fn open_or_focus_settings(&mut self) {
        if let Ok(mut guard) = self.webview_handle.lock() {
            if let Some(handle) = guard.as_ref() {
                if handle.focus() {
                    return;
                }
                *guard = None;
            }
        }

        if self
            .webview_opening
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }

        self.running_apps_cache = apps::list_running_gui_apps();
        let initial_event = self.build_state_event();

        let pending_for_cmd = Arc::clone(&self.pending_actions);
        let tray_hwnd_for_cmd = Arc::clone(&self.tray_hwnd);
        let on_command: Arc<dyn Fn(UiCommand) + Send + Sync + 'static> =
            Arc::new(move |cmd: UiCommand| {
                if let Ok(mut q) = pending_for_cmd.lock() {
                    q.push_back(InternalAction::UiCmd(cmd));
                }
                wake_main_thread(&tray_hwnd_for_cmd);
            });

        let webview_slot_for_close = Arc::clone(&self.webview_handle);
        let opening_for_close = Arc::clone(&self.webview_opening);
        let recording_for_close = Arc::clone(&self.recording_hotkey);
        let on_closed: Arc<dyn Fn() + Send + Sync + 'static> = Arc::new(move || {
            recording_for_close.store(false, Ordering::SeqCst);
            if let Ok(mut guard) = webview_slot_for_close.lock() {
                *guard = None;
            }
            opening_for_close.store(false, Ordering::SeqCst);
        });

        let webview_slot = Arc::clone(&self.webview_handle);
        let opening_flag = Arc::clone(&self.webview_opening);
        let tray_hwnd_for_ready = Arc::clone(&self.tray_hwnd);
        let pending_for_ready = Arc::clone(&self.pending_actions);

        // Launch on a helper thread so the Win32 low-level keyboard hook message pump never stalls.
        let _ = thread::Builder::new()
            .name("vitv-webview-launcher".to_string())
            .spawn(move || {
                match webview::open_settings_window(initial_event, on_command, on_closed) {
                    Ok(handle) => {
                        if let Ok(mut guard) = webview_slot.lock() {
                            *guard = Some(handle);
                        }
                        opening_flag.store(false, Ordering::SeqCst);
                        if let Ok(mut q) = pending_for_ready.lock() {
                            q.push_back(InternalAction::PushState);
                        }
                        wake_main_thread(&tray_hwnd_for_ready);
                    }
                    Err(_) => {
                        opening_flag.store(false, Ordering::SeqCst);
                    }
                }
            });
    }

    fn toggle_ev(&mut self) {
        let active = self
            .active_app
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();

        let updated_cfg = {
            let Ok(mut cfg) = self.config.write() else {
                return;
            };
            let new_vn = !cfg.enabled_vn;
            cfg.enabled_vn = new_vn;
            if cfg.auto_app_switch
                && !active.exe.is_empty()
                && !apps::is_shell_tray_or_overlay(&active.exe, &active.class_name)
            {
                cfg.app_modes.insert(active.exe, new_vn);
            }
            cfg.clone()
        };

        // Update engine, tray icon, chime, and UI immediately before disk I/O so toggling feels instant.
        self.reset_engine();
        self.update_tray(&updated_cfg);
        if updated_cfg.sound_notify {
            system::play_toggle_sound(updated_cfg.enabled_vn, updated_cfg.sound_preset);
        }
        self.push_state_to_webview();
        let _ = updated_cfg.save();
    }

    fn handle_foreground_change(&mut self, info: ForegroundInfo) {
        if apps::is_shell_tray_or_overlay(&info.exe, &info.class_name) {
            // Never let taskbar/tray/popup/ViTV focus hijack the active user app or flip E/V mode.
            return;
        }

        if let Ok(mut active) = self.active_app.write() {
            *active = info.clone();
        }

        self.reset_engine();

        let mut tray_needs_update = None;
        if let Ok(mut cfg) = self.config.write() {
            if cfg.auto_app_switch && !info.exe.is_empty() {
                if let Some(&saved_vn) = cfg.app_modes.get(&info.exe) {
                    if cfg.enabled_vn != saved_vn {
                        cfg.enabled_vn = saved_vn;
                        tray_needs_update = Some(cfg.clone());
                    }
                }
            }
        }

        if let Some(cfg) = tray_needs_update {
            self.update_tray(&cfg);
        }
        self.push_state_to_webview();
    }

    fn handle_tray_event(&mut self, ev: TrayEvent) {
        match ev {
            TrayEvent::OpenSettings => {
                self.open_or_focus_settings();
            }
            TrayEvent::ToggleEv => {
                self.toggle_ev();
            }
            TrayEvent::SetInputMethod(method) => {
                let updated = {
                    let Ok(mut cfg) = self.config.write() else {
                        return;
                    };
                    cfg.input_method = method;
                    let _ = cfg.save();
                    cfg.clone()
                };
                self.reset_engine();
                self.update_tray(&updated);
                self.push_state_to_webview();
            }
            TrayEvent::SetCharset(charset) => {
                let updated = {
                    let Ok(mut cfg) = self.config.write() else {
                        return;
                    };
                    cfg.charset = charset;
                    let _ = cfg.save();
                    cfg.clone()
                };
                self.reset_engine();
                self.update_tray(&updated);
                self.push_state_to_webview();
            }
            TrayEvent::Exit => {
                self.shutdown_and_quit();
            }
        }
    }

    fn handle_ui_command(&mut self, cmd: UiCommand) {
        match cmd {
            UiCommand::GetState => {
                self.running_apps_cache = apps::list_running_gui_apps();
                self.push_state_to_webview();
            }
            UiCommand::UpdateConfig { mut config } => {
                config.normalize();
                let prev = self.snapshot_config();

                let startup_changed = prev.start_with_windows != config.start_with_windows
                    || (config.start_with_windows && prev.run_as_admin != config.run_as_admin);
                let ev_changed = prev.enabled_vn != config.enabled_vn;

                if ev_changed && config.auto_app_switch {
                    let active = self
                        .active_app
                        .read()
                        .map(|g| g.clone())
                        .unwrap_or_default();
                    if !active.exe.is_empty()
                        && !apps::is_shell_tray_or_overlay(&active.exe, &active.class_name)
                    {
                        config.app_modes.insert(active.exe, config.enabled_vn);
                    }
                }

                if let Ok(mut guard) = self.config.write() {
                    *guard = config.clone();
                    let _ = guard.save();
                }

                if startup_changed {
                    let start = config.start_with_windows;
                    let admin = config.run_as_admin;
                    let _ = thread::Builder::new()
                        .name("vitv-startup-sync".to_string())
                        .spawn(move || {
                            let _ = system::set_startup(start, admin);
                        });
                }

                self.reset_engine();
                self.update_tray(&config);
                if ev_changed && config.sound_notify {
                    system::play_toggle_sound(config.enabled_vn, config.sound_preset);
                }
                self.push_state_to_webview();
            }
            UiCommand::ToggleEv => {
                self.toggle_ev();
            }
            UiCommand::SetAppMode { exe, vn } => {
                let key = normalize_exe_name(&exe);
                if key.is_empty() {
                    return;
                }
                let active_exe = self
                    .active_app
                    .read()
                    .map(|g| g.exe.clone())
                    .unwrap_or_default();
                let updated = {
                    let Ok(mut cfg) = self.config.write() else {
                        return;
                    };
                    cfg.app_modes.insert(key.clone(), vn);
                    if cfg.auto_app_switch && active_exe == key {
                        cfg.enabled_vn = vn;
                    }
                    let _ = cfg.save();
                    cfg.clone()
                };
                self.update_tray(&updated);
                self.push_state_to_webview();
            }
            UiCommand::RemoveAppMode { exe } => {
                let key = normalize_exe_name(&exe);
                if let Ok(mut cfg) = self.config.write() {
                    cfg.app_modes.remove(&key);
                    let _ = cfg.save();
                }
                self.push_state_to_webview();
            }
            UiCommand::SetSpecialCase { exe, strategy } => {
                let key = normalize_exe_name(&exe);
                if key.is_empty() {
                    return;
                }
                if let Ok(mut cfg) = self.config.write() {
                    cfg.special_cases.insert(key, strategy);
                    let _ = cfg.save();
                }
                self.push_state_to_webview();
            }
            UiCommand::RemoveSpecialCase { exe } => {
                let key = normalize_exe_name(&exe);
                if let Ok(mut cfg) = self.config.write() {
                    cfg.special_cases.remove(&key);
                    let _ = cfg.save();
                }
                self.push_state_to_webview();
            }
            UiCommand::ListRunningApps => {
                self.running_apps_cache = apps::list_running_gui_apps();
                self.push_state_to_webview();
            }
            UiCommand::TestSound { preset } => {
                let cfg = self.snapshot_config();
                let chosen = preset.unwrap_or(cfg.sound_preset);
                system::play_toggle_sound(cfg.enabled_vn, chosen);
            }
            UiCommand::StartDrag | UiCommand::MinimizeWindow => {
                // Handled directly on the WebView2 UI thread.
            }
            UiCommand::RelaunchAdmin => {
                if let Ok(mut cfg) = self.config.write() {
                    cfg.run_as_admin = true;
                    let _ = cfg.save();
                }
                if self.is_admin {
                    self.push_state_to_webview();
                    return;
                }
                // Release single-instance mutex BEFORE launching elevated process so it won't bounce.
                if let Some(guard) = self.instance_guard.as_mut() {
                    guard.release();
                }
                match system::relaunch_as_admin() {
                    Ok(()) => {
                        self.shutdown_and_quit();
                    }
                    Err(_) => {
                        // User declined UAC; re-acquire mutex and stay alive cleanly.
                        if let Ok(new_guard) = SingleInstanceGuard::acquire() {
                            self.instance_guard = Some(new_guard);
                        }
                        self.push_state_to_webview();
                    }
                }
            }
            UiCommand::HideWindow => {
                self.close_webview();
            }
            UiCommand::ExitApp => {
                self.shutdown_and_quit();
            }
            UiCommand::SetRecordingHotkey { active } => {
                self.recording_hotkey.store(active, Ordering::SeqCst);
            }
        }
    }

    fn drain_pending_actions(&mut self) {
        let actions: Vec<InternalAction> = {
            let Ok(mut q) = self.pending_actions.lock() else {
                return;
            };
            q.drain(..).collect()
        };

        for action in actions {
            match action {
                InternalAction::UiCmd(cmd) => self.handle_ui_command(cmd),
                InternalAction::PushState => self.push_state_to_webview(),
                InternalAction::ToggleEvFromHook => self.toggle_ev(),
            }
        }
    }

    fn close_webview(&self) {
        self.recording_hotkey.store(false, Ordering::SeqCst);
        if let Ok(mut guard) = self.webview_handle.lock() {
            if let Some(handle) = guard.take() {
                handle.close();
            }
        }
    }

    fn shutdown_and_quit(&mut self) {
        self.close_webview();
        unsafe {
            PostQuitMessage(0);
        }
    }

    fn cleanup(&mut self) {
        self.close_webview();
        self.watcher.take();
        self.hook.take();
        self.tray.take();
        self.instance_guard.take();
    }
}

fn wake_main_thread(tray_hwnd: &std::sync::atomic::AtomicIsize) {
    let raw = tray_hwnd.load(Ordering::Acquire);
    if raw != 0 {
        unsafe {
            let _ = PostMessageW(raw as HWND, WM_VITV_WAKE, 0, 0);
        }
    }
}

fn main() {
    system::enable_dpi_awareness();

    let silent = has_silent_flag();
    let cfg = AppConfig::load();
    let is_admin = system::is_elevated();

    // If user configured `run_as_admin` and we are not elevated yet, request UAC elevation before
    // acquiring the single-instance mutex so the elevated instance takes over cleanly.
    if cfg.run_as_admin && !is_admin {
        if system::relaunch_as_admin().is_ok() {
            return;
        }
    }

    let instance_guard = match SingleInstanceGuard::acquire() {
        Ok(guard) => guard,
        Err(_already_running) => {
            if !silent {
                notify_existing_instance();
            }
            return;
        }
    };

    // If elevated with autostart + run_as_admin enabled, ensure Task Scheduler entry is synced.
    if cfg.start_with_windows && cfg.run_as_admin && is_admin {
        let _ = thread::Builder::new()
            .name("vitv-startup-init".to_string())
            .spawn(|| {
                let _ = system::set_startup(true, true);
            });
    }

    let should_open_settings = cfg.show_on_startup && !silent;
    let controller = Rc::new(RefCell::new(AppController::new(
        cfg.clone(),
        is_admin,
        instance_guard,
    )));

    // 1. Install native system tray icon + hidden message window.
    let tray_ctrl_ev = Rc::clone(&controller);
    let tray_ctrl_wake = Rc::clone(&controller);
    let tray = match TrayIcon::new(
        &cfg,
        Box::new(move |ev| {
            if let Ok(mut ctrl) = tray_ctrl_ev.try_borrow_mut() {
                ctrl.handle_tray_event(ev);
            }
        }),
        Box::new(move || {
            if let Ok(mut ctrl) = tray_ctrl_wake.try_borrow_mut() {
                ctrl.drain_pending_actions();
            }
        }),
    ) {
        Ok(t) => t,
        Err(_) => return,
    };

    {
        let mut ctrl = controller.borrow_mut();
        ctrl.tray_hwnd.store(tray.hwnd(), Ordering::Release);
        ctrl.tray = Some(tray);
    }

    // 2. Install low-level keyboard & mouse hooks (dispatching ToggleEv asynchronously via WM_VITV_WAKE
    //    so the hook callback itself stays ultra-fast and never re-enters RefCell!).
    let hook_config = Arc::clone(&controller.borrow().config);
    let hook_recording = Arc::clone(&controller.borrow().recording_hotkey);
    let hook_active_app = Arc::clone(&controller.borrow().active_app);
    let hook_pending = Arc::clone(&controller.borrow().pending_actions);
    let hook_tray_hwnd = Arc::clone(&controller.borrow().tray_hwnd);

    if let Ok(hook) = HookManager::install(
        hook_config,
        hook_recording,
        hook_active_app,
        Box::new(move || {
            if let Ok(mut q) = hook_pending.lock() {
                q.push_back(InternalAction::ToggleEvFromHook);
            }
            wake_main_thread(&hook_tray_hwnd);
        }),
    ) {
        controller.borrow_mut().hook = Some(hook);
    }

    // 3. Install event-driven foreground window watcher (0% idle CPU).
    let watcher_ctrl = Rc::clone(&controller);
    if let Ok(watcher) = ForegroundWatcher::install(Box::new(move |info| {
        if let Ok(mut ctrl) = watcher_ctrl.try_borrow_mut() {
            ctrl.handle_foreground_change(info);
        }
    })) {
        controller.borrow_mut().watcher = Some(watcher);
    }

    // 4. Open lazy WebView2 Settings window on startup if requested.
    if should_open_settings {
        controller.borrow_mut().open_or_focus_settings();
    }

    // 5. Run native Win32 message loop (0% idle CPU).
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // 6. Cleanly unhook keyboard/mouse/WinEvent, remove tray icon, and close WebView2.
    controller.borrow_mut().cleanup();
}
