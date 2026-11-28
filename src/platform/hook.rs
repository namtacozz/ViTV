use std::cell::{Cell, RefCell};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HGLOBAL, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardLayout, MapVirtualKeyW, SendInput, ToUnicodeEx,
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
    KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_DOWN,
    VK_END, VK_ESCAPE, VK_HOME, VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN,
    VK_MENU, VK_NEXT, VK_PRIOR, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN,
    VK_SHIFT, VK_SPACE, VK_TAB, VK_UP, VK_V,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetWindowThreadProcessId, SetWindowsHookExW,
    UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, WH_KEYBOARD_LL, WH_MOUSE_LL,
    WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_RBUTTONDOWN, WM_SYSKEYDOWN,
    WM_SYSKEYUP,
};

use crate::config::{AppConfig, Hotkey, InputMethod, SendStrategy};
use crate::engine::Engine;
use crate::platform::apps::ForegroundInfo;

/// Magic `dwExtraInfo` marker placed on all synthetic `SendInput` events so our
/// low-level keyboard hook immediately ignores its own injected keystrokes.
pub const VITV_EXTRA_INFO: usize = 0x5649_5456;

/// Unassigned virtual key injected while Alt/Win is held on a matched hotkey so
/// releasing Alt/Win never triggers the foreground window's menu bar (`SC_KEYMENU`)
/// or Start menu.
const VK_MENU_MASK: u16 = 0xE8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HotkeyAction {
    ToggleEv,
    RestoreRaw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyHotkeyDecision {
    PassThrough,
    SwallowOnly,
    Trigger(HotkeyAction),
}

struct SendJob {
    backspace_count: usize,
    output: String,
    strategy: SendStrategy,
}

struct HookState {
    config: Arc<RwLock<AppConfig>>,
    recording_hotkey: Arc<AtomicBool>,
    active_app: Arc<RwLock<ForegroundInfo>>,
    on_toggle_ev: Box<dyn Fn() + 'static>,
    engine: Engine,
    async_sender: Sender<SendJob>,

    // Modifier-only hotkey state machine (e.g., Ctrl+Shift triggers cleanly on release)
    mod_ctrl: bool,
    mod_shift: bool,
    mod_alt: bool,
    mod_win: bool,
    mod_combo_armed: Option<HotkeyAction>,
    mod_combo_dirty: bool,

    // Tracks an active modifier+key hotkey (e.g. Alt+Z) to suppress key auto-repeat
    // and swallow its matching WM_KEYUP / WM_SYSKEYUP cleanly.
    suppressed_hotkey_vk: Option<u32>,
}

thread_local! {
    static HOOK_STATE: RefCell<Option<HookState>> = const { RefCell::new(None) };
    static INJECTING: Cell<bool> = const { Cell::new(false) };
}

/// Manages the low-level Win32 keyboard & mouse hooks (`WH_KEYBOARD_LL` + `WH_MOUSE_LL`).
pub struct HookManager {
    kb_hook: HHOOK,
    mouse_hook: HHOOK,
    sender_thread: Option<JoinHandle<()>>,
}

impl HookManager {
    pub fn install(
        config: Arc<RwLock<AppConfig>>,
        recording_hotkey: Arc<AtomicBool>,
        active_app: Arc<RwLock<ForegroundInfo>>,
        on_toggle_ev: Box<dyn Fn() + 'static>,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel::<SendJob>();
        let sender_thread = thread::Builder::new()
            .name("vitv-sendinput".to_string())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    match job.strategy {
                        SendStrategy::GameScanCode => {
                            inject_game_scancode(job.backspace_count, &job.output);
                        }
                        SendStrategy::Clipboard => {
                            inject_clipboard(job.backspace_count, &job.output);
                        }
                        SendStrategy::ChromiumFix => {
                            inject_chromium_fix(job.backspace_count, &job.output);
                        }
                        SendStrategy::Default => {
                            inject_default(job.backspace_count, &job.output);
                        }
                        SendStrategy::Disabled => {}
                    }
                }
            })
            .map_err(|e| format!("Failed to spawn SendInput worker thread: {e}"))?;

        HOOK_STATE.with(|slot| {
            *slot.borrow_mut() = Some(HookState {
                config,
                recording_hotkey,
                active_app,
                on_toggle_ev,
                engine: Engine::new(),
                async_sender: tx,
                mod_ctrl: false,
                mod_shift: false,
                mod_alt: false,
                mod_win: false,
                mod_combo_armed: None,
                mod_combo_dirty: false,
                suppressed_hotkey_vk: None,
            });
        });

        let kb_hook = unsafe {
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_keyboard_proc), null_mut(), 0)
        };
        if kb_hook.is_null() {
            HOOK_STATE.with(|slot| *slot.borrow_mut() = None);
            let _ = sender_thread.join();
            return Err("SetWindowsHookExW(WH_KEYBOARD_LL) failed".to_string());
        }

        let mouse_hook = unsafe {
            SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), null_mut(), 0)
        };
        if mouse_hook.is_null() {
            unsafe { UnhookWindowsHookEx(kb_hook) };
            HOOK_STATE.with(|slot| *slot.borrow_mut() = None);
            let _ = sender_thread.join();
            return Err("SetWindowsHookExW(WH_MOUSE_LL) failed".to_string());
        }

        Ok(Self {
            kb_hook,
            mouse_hook,
            sender_thread: Some(sender_thread),
        })
    }

    /// Clear the active Vietnamese word buffer (called on foreground switch, mode change, etc.).
    pub fn reset_engine(&self) {
        HOOK_STATE.with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut() {
                if let Some(state) = guard.as_mut() {
                    state.engine.reset();
                }
            }
        });
    }
}

impl Drop for HookManager {
    fn drop(&mut self) {
        if !self.kb_hook.is_null() {
            unsafe { UnhookWindowsHookEx(self.kb_hook) };
            self.kb_hook = null_mut();
        }
        if !self.mouse_hook.is_null() {
            unsafe { UnhookWindowsHookEx(self.mouse_hook) };
            self.mouse_hook = null_mut();
        }
        HOOK_STATE.with(|slot| {
            *slot.borrow_mut() = None;
        });
        if let Some(handle) = self.sender_thread.take() {
            let _ = handle.join();
        }
    }
}

unsafe extern "system" fn low_level_mouse_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code >= 0 {
        let msg = w_param as u32;
        if msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN || msg == WM_MBUTTONDOWN {
            HOOK_STATE.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    if let Some(state) = guard.as_mut() {
                        state.engine.reset();
                    }
                }
            });
        }
    }
    CallNextHookEx(null_mut(), n_code, w_param, l_param)
}

unsafe extern "system" fn low_level_keyboard_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code < 0 || l_param == 0 {
        return CallNextHookEx(null_mut(), n_code, w_param, l_param);
    }

    let kb = &*(l_param as *const KBDLLHOOKSTRUCT);

    // Immediately ignore our own synthetic SendInput keystrokes (zero infinite loops).
    if kb.dwExtraInfo == VITV_EXTRA_INFO || INJECTING.with(|f| f.get()) {
        return CallNextHookEx(null_mut(), n_code, w_param, l_param);
    }

    let msg = w_param as u32;
    let is_key_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    let is_key_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
    if !is_key_down && !is_key_up {
        return CallNextHookEx(null_mut(), n_code, w_param, l_param);
    }

    let mut consumed = false;
    let mut trigger_toggle_ev = false;

    HOOK_STATE.with(|slot| {
        let Ok(mut guard) = slot.try_borrow_mut() else {
            return;
        };
        let Some(state) = guard.as_mut() else {
            return;
        };

        // Pause hook processing while the user is recording a new hotkey in Settings.
        if state.recording_hotkey.load(Ordering::Relaxed) {
            state.reset_modifier_tracking();
            return;
        }

        let cfg = match state.config.read() {
            Ok(g) => g.clone(),
            Err(_) => return,
        };

        let vk = kb.vkCode;

        // 1. Track modifier keys & handle modifier-only hotkeys (e.g., Ctrl+Shift on release).
        if is_modifier_vk(vk) {
            // Re-sync other modifiers from live OS state so a missed keyup from UAC/Alt+Tab
            // can never leave a ghost modifier stuck.
            let (os_ctrl, os_shift, os_alt, os_win) = live_os_modifiers(kb.flags);
            if let Some(action) = state.handle_modifier_event_synced(
                vk,
                is_key_down,
                (os_ctrl, os_shift, os_alt, os_win),
                &cfg,
            ) {
                match action {
                    HotkeyAction::ToggleEv => {
                        state.engine.reset();
                        trigger_toggle_ev = true;
                    }
                    HotkeyAction::RestoreRaw => {
                        if cfg.enabled_vn {
                            let strategy = resolve_strategy(&cfg, &state.active_app);
                            if strategy != SendStrategy::Disabled {
                                let res = state.engine.restore_raw_word(&cfg);
                                if res.consumed {
                                    dispatch_send(
                                        &state.async_sender,
                                        strategy,
                                        res.backspace_count,
                                        res.output,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            return;
        }

        // Non-modifier key press invalidates any pending modifier-only hotkey combo.
        if is_key_down {
            state.mod_combo_dirty = true;
            state.mod_combo_armed = None;
        }

        // 2. Check modifier+key hotkeys (handles WM_KEYDOWN, WM_SYSKEYDOWN, WM_KEYUP, WM_SYSKEYUP,
        //    auto-repeat suppression, and LLKHF_ALTDOWN for Alt+key combos like Alt+Z).
        let (ctrl, shift, alt, win) = live_os_modifiers(kb.flags);
        match state.evaluate_key_hotkey(vk, is_key_down, (ctrl, shift, alt, win), &cfg) {
            KeyHotkeyDecision::Trigger(action) => {
                // Prevent Windows from focusing the foreground app's menu bar / Start menu
                // when Alt or Win is released after we swallow the hotkey's main key.
                if alt || win {
                    send_menu_mask_key();
                }
                match action {
                    HotkeyAction::ToggleEv => {
                        state.engine.reset();
                        trigger_toggle_ev = true;
                    }
                    HotkeyAction::RestoreRaw => {
                        if cfg.enabled_vn {
                            let strategy = resolve_strategy(&cfg, &state.active_app);
                            if strategy != SendStrategy::Disabled {
                                let res = state.engine.restore_raw_word(&cfg);
                                if res.consumed {
                                    dispatch_send(
                                        &state.async_sender,
                                        strategy,
                                        res.backspace_count,
                                        res.output,
                                    );
                                }
                            }
                        }
                    }
                }
                consumed = true;
                return;
            }
            KeyHotkeyDecision::SwallowOnly => {
                consumed = true;
                return;
            }
            KeyHotkeyDecision::PassThrough => {}
        }

        if !is_key_down {
            return;
        }

        // 3. If Vietnamese typing is disabled, leave all normal keys untouched.
        if !cfg.enabled_vn {
            return;
        }

        let strategy = resolve_strategy(&cfg, &state.active_app);
        if strategy == SendStrategy::Disabled {
            state.engine.reset();
            return;
        }

        // 4. Shortcuts with Ctrl / Alt / Win reset the word buffer and pass through.
        if ctrl || alt || win {
            state.engine.reset();
            return;
        }

        // 5. Navigation & control keys.
        let vk_u16 = vk as u16;
        if matches!(
            vk_u16,
            VK_LEFT
                | VK_RIGHT
                | VK_UP
                | VK_DOWN
                | VK_HOME
                | VK_END
                | VK_PRIOR
                | VK_NEXT
                | VK_ESCAPE
                | VK_DELETE
                | VK_INSERT
        ) {
            state.engine.reset();
            return;
        }

        if vk_u16 == VK_RETURN {
            state.engine.process_delimiter('\n', &cfg);
            return;
        }
        if vk_u16 == VK_TAB {
            state.engine.process_delimiter('\t', &cfg);
            return;
        }
        if vk_u16 == VK_SPACE {
            state.engine.process_delimiter(' ', &cfg);
            return;
        }

        if vk_u16 == VK_BACK {
            let res = state.engine.process_backspace(&cfg);
            if res.consumed {
                dispatch_send(
                    &state.async_sender,
                    strategy,
                    res.backspace_count,
                    res.output,
                );
                consumed = true;
            }
            return;
        }

        // 6. Translate printable character without mutating OS dead-key state.
        let Some(ch) = vk_to_char(vk, kb.scanCode, shift) else {
            return;
        };

        // Sentence punctuation delimiters (except in VIQR where '.', '?' can be tone modifiers).
        if matches!(ch, '.' | '!' | '?') && cfg.input_method != InputMethod::Viqr {
            state.engine.process_delimiter(ch, &cfg);
            return;
        }

        let res = state.engine.process_char(ch, &cfg);
        if res.consumed {
            dispatch_send(
                &state.async_sender,
                strategy,
                res.backspace_count,
                res.output,
            );
            consumed = true;
        } else if matches!(ch, '.' | '!' | '?') {
            state.engine.process_delimiter(ch, &cfg);
        }
    });

    // Invoke toggle callback outside the RefCell borrow to avoid re-entrancy borrow panics.
    if trigger_toggle_ev {
        HOOK_STATE.with(|slot| {
            if let Ok(guard) = slot.try_borrow() {
                if let Some(state) = guard.as_ref() {
                    (state.on_toggle_ev)();
                }
            }
        });
    }

    if consumed {
        1
    } else {
        CallNextHookEx(null_mut(), n_code, w_param, l_param)
    }
}

impl HookState {
    fn reset_modifier_tracking(&mut self) {
        self.mod_ctrl = false;
        self.mod_shift = false;
        self.mod_alt = false;
        self.mod_win = false;
        self.mod_combo_armed = None;
        self.mod_combo_dirty = false;
        self.suppressed_hotkey_vk = None;
    }

    fn handle_modifier_event_synced(
        &mut self,
        vk: u32,
        is_key_down: bool,
        os_mods: (bool, bool, bool, bool),
        cfg: &AppConfig,
    ) -> Option<HotkeyAction> {
        let (os_ctrl, os_shift, os_alt, os_win) = os_mods;
        // Start from authoritative live OS state for non-changing modifiers,
        // then apply the exact transition for the key currently being processed.
        self.mod_ctrl = os_ctrl;
        self.mod_shift = os_shift;
        self.mod_alt = os_alt;
        self.mod_win = os_win;
        self.handle_modifier_event(vk, is_key_down, cfg)
    }

    fn handle_modifier_event(
        &mut self,
        vk: u32,
        is_key_down: bool,
        cfg: &AppConfig,
    ) -> Option<HotkeyAction> {
        match vk as u16 {
            VK_CONTROL | VK_LCONTROL | VK_RCONTROL => self.mod_ctrl = is_key_down,
            VK_SHIFT | VK_LSHIFT | VK_RSHIFT => self.mod_shift = is_key_down,
            VK_MENU | VK_LMENU | VK_RMENU => self.mod_alt = is_key_down,
            VK_LWIN | VK_RWIN => self.mod_win = is_key_down,
            _ => {}
        }

        let any_down = self.mod_ctrl || self.mod_shift || self.mod_alt || self.mod_win;

        if is_key_down {
            if !self.mod_combo_dirty {
                if matches_modifier_only_hotkey(
                    &cfg.toggle_ev_hotkey,
                    self.mod_ctrl,
                    self.mod_shift,
                    self.mod_alt,
                    self.mod_win,
                ) {
                    self.mod_combo_armed = Some(HotkeyAction::ToggleEv);
                } else if matches_modifier_only_hotkey(
                    &cfg.restore_key_hotkey,
                    self.mod_ctrl,
                    self.mod_shift,
                    self.mod_alt,
                    self.mod_win,
                ) {
                    self.mod_combo_armed = Some(HotkeyAction::RestoreRaw);
                } else if self.mod_combo_armed.is_some() {
                    self.mod_combo_armed = None;
                    self.mod_combo_dirty = true;
                }
            }
            None
        } else {
            let triggered = if !self.mod_combo_dirty {
                self.mod_combo_armed.take()
            } else {
                None
            };

            if !any_down {
                self.mod_combo_dirty = false;
                self.mod_combo_armed = None;
            }
            triggered
        }
    }

    /// Evaluate modifier+key hotkeys (`Alt+Z`, `Ctrl+Alt+R`, etc.) on both key-down
    /// (`WM_KEYDOWN` / `WM_SYSKEYDOWN`) and key-up (`WM_KEYUP` / `WM_SYSKEYUP`).
    /// Prevents auto-repeat double-toggles and swallows the matching key-up event cleanly.
    fn evaluate_key_hotkey(
        &mut self,
        vk: u32,
        is_key_down: bool,
        mods: (bool, bool, bool, bool),
        cfg: &AppConfig,
    ) -> KeyHotkeyDecision {
        if !is_key_down {
            if self.suppressed_hotkey_vk == Some(vk) {
                self.suppressed_hotkey_vk = None;
                return KeyHotkeyDecision::SwallowOnly;
            }
            return KeyHotkeyDecision::PassThrough;
        }

        // Suppress OS key auto-repeat while the hotkey key is held down.
        if self.suppressed_hotkey_vk == Some(vk) {
            return KeyHotkeyDecision::SwallowOnly;
        }

        let (ctrl, shift, alt, win) = mods;
        if matches_key_hotkey(&cfg.toggle_ev_hotkey, vk, ctrl, shift, alt, win) {
            self.suppressed_hotkey_vk = Some(vk);
            return KeyHotkeyDecision::Trigger(HotkeyAction::ToggleEv);
        }

        if cfg.enabled_vn && matches_key_hotkey(&cfg.restore_key_hotkey, vk, ctrl, shift, alt, win)
        {
            self.suppressed_hotkey_vk = Some(vk);
            return KeyHotkeyDecision::Trigger(HotkeyAction::RestoreRaw);
        }

        KeyHotkeyDecision::PassThrough
    }
}

fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk as u16,
        VK_CONTROL
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_SHIFT
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_MENU
            | VK_LMENU
            | VK_RMENU
            | VK_LWIN
            | VK_RWIN
    )
}

fn is_vk_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

/// Authoritative live modifier snapshot directly from OS state and `KBDLLHOOKSTRUCT.flags`.
/// Never OR'd with cached hook booleans so missed keyups cannot wedge modifier detection.
fn live_os_modifiers(kb_flags: u32) -> (bool, bool, bool, bool) {
    let ctrl = is_vk_down(VK_CONTROL) || is_vk_down(VK_LCONTROL) || is_vk_down(VK_RCONTROL);
    let shift = is_vk_down(VK_SHIFT) || is_vk_down(VK_LSHIFT) || is_vk_down(VK_RSHIFT);
    let alt = (kb_flags & LLKHF_ALTDOWN) != 0
        || is_vk_down(VK_MENU)
        || is_vk_down(VK_LMENU)
        || is_vk_down(VK_RMENU);
    let win = is_vk_down(VK_LWIN) || is_vk_down(VK_RWIN);
    (ctrl, shift, alt, win)
}

/// Inject an unassigned menu-mask key (`0xE8`) tagged with `VITV_EXTRA_INFO` so releasing
/// Alt/Win after a swallowed hotkey never focuses the foreground app's menu bar.
fn send_menu_mask_key() {
    INJECTING.with(|f| f.set(true));
    let mask = [
        make_vk_input(VK_MENU_MASK, 0),
        make_vk_input(VK_MENU_MASK, KEYEVENTF_KEYUP),
    ];
    send_inputs(&mask);
    INJECTING.with(|f| f.set(false));
}

fn matches_modifier_only_hotkey(
    hk: &Hotkey,
    ctrl: bool,
    shift: bool,
    alt: bool,
    win: bool,
) -> bool {
    hk.is_modifier_only()
        && hk.ctrl == ctrl
        && hk.shift == shift
        && hk.alt == alt
        && hk.win == win
}

fn matches_key_hotkey(
    hk: &Hotkey,
    vk: u32,
    ctrl: bool,
    shift: bool,
    alt: bool,
    win: bool,
) -> bool {
    !hk.is_disabled()
        && !hk.is_modifier_only()
        && hk.key_vk == vk
        && hk.ctrl == ctrl
        && hk.shift == shift
        && hk.alt == alt
        && hk.win == win
}

fn resolve_strategy(cfg: &AppConfig, active_app: &Arc<RwLock<ForegroundInfo>>) -> SendStrategy {
    let Ok(app) = active_app.read() else {
        return SendStrategy::Default;
    };

    if cfg.use_special_cases {
        if let Some(&strategy) = cfg.special_cases.get(&app.exe) {
            return strategy;
        }
    }

    if cfg.game_mode && app.is_game {
        return SendStrategy::GameScanCode;
    }

    if app.is_chromium {
        return SendStrategy::ChromiumFix;
    }

    SendStrategy::Default
}

fn vk_to_char(vk: u32, scan_code: u32, shift: bool) -> Option<char> {
    unsafe {
        let mut key_state = [0u8; 256];
        if shift {
            key_state[VK_SHIFT as usize] = 0x80;
        }
        if (GetKeyState(VK_CAPITAL as i32) & 1) != 0 {
            key_state[VK_CAPITAL as usize] = 0x01;
        }

        let hwnd = GetForegroundWindow();
        let tid = if hwnd.is_null() {
            0
        } else {
            GetWindowThreadProcessId(hwnd, null_mut())
        };
        let hkl = GetKeyboardLayout(tid);

        let mut buf = [0u16; 8];
        // Flag 0x04 preserves OS keyboard dead-key state on Windows 10 1607+.
        let count = ToUnicodeEx(
            vk,
            scan_code,
            key_state.as_ptr(),
            buf.as_mut_ptr(),
            buf.len() as i32,
            0x04,
            hkl,
        );
        if count == 1 {
            char::from_u32(buf[0] as u32)
        } else {
            None
        }
    }
}

fn dispatch_send(
    async_sender: &Sender<SendJob>,
    strategy: SendStrategy,
    backspace_count: usize,
    output: String,
) {
    if backspace_count == 0 && output.is_empty() {
        return;
    }
    match strategy {
        SendStrategy::Default => {
            INJECTING.with(|f| f.set(true));
            inject_default(backspace_count, &output);
            INJECTING.with(|f| f.set(false));
        }
        SendStrategy::ChromiumFix => {
            INJECTING.with(|f| f.set(true));
            inject_chromium_fix(backspace_count, &output);
            INJECTING.with(|f| f.set(false));
        }
        SendStrategy::GameScanCode | SendStrategy::Clipboard => {
            // Execute timed/clipboard injection off the WH_KEYBOARD_LL thread so the hook never blocks.
            let _ = async_sender.send(SendJob {
                backspace_count,
                output,
                strategy,
            });
        }
        SendStrategy::Disabled => {}
    }
}

fn make_vk_input(vk: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: VITV_EXTRA_INFO,
            },
        },
    }
}

fn make_scancode_input(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: VITV_EXTRA_INFO,
            },
        },
    }
}

fn make_unicode_input(code_unit: u16, up: bool) -> INPUT {
    let flags = if up {
        KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
    } else {
        KEYEVENTF_UNICODE
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: code_unit,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: VITV_EXTRA_INFO,
            },
        },
    }
}

fn send_inputs(inputs: &[INPUT]) {
    if inputs.is_empty() {
        return;
    }
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

fn inject_default(backspace_count: usize, output: &str) {
    let utf16_len = output.encode_utf16().count();
    let mut inputs = Vec::with_capacity((backspace_count + utf16_len) * 2);

    for _ in 0..backspace_count {
        inputs.push(make_vk_input(VK_BACK, 0));
        inputs.push(make_vk_input(VK_BACK, KEYEVENTF_KEYUP));
    }
    for u in output.encode_utf16() {
        inputs.push(make_unicode_input(u, false));
        inputs.push(make_unicode_input(u, true));
    }

    send_inputs(&inputs);
}

/// Chromium/Edge/Brave omnibox fix:
/// Sending a Space cancels any highlighted inline URL autocomplete selection without accepting it;
/// then `backspace_count + 1` backspaces delete the sentinel space and the previous characters,
/// followed by a separate batch for the Unicode replacement string.
fn inject_chromium_fix(backspace_count: usize, output: &str) {
    if backspace_count > 0 {
        let mut clear_inputs = Vec::with_capacity((backspace_count + 2) * 2);
        clear_inputs.push(make_unicode_input(0x0020, false));
        clear_inputs.push(make_unicode_input(0x0020, true));
        for _ in 0..(backspace_count + 1) {
            clear_inputs.push(make_vk_input(VK_BACK, 0));
            clear_inputs.push(make_vk_input(VK_BACK, KEYEVENTF_KEYUP));
        }
        send_inputs(&clear_inputs);
    }

    if !output.is_empty() {
        let mut out_inputs = Vec::with_capacity(output.encode_utf16().count() * 2);
        for u in output.encode_utf16() {
            out_inputs.push(make_unicode_input(u, false));
            out_inputs.push(make_unicode_input(u, true));
        }
        send_inputs(&out_inputs);
    }
}

/// Game engine compatible injection:
/// Uses hardware scan codes (`MAPVK_VK_TO_VSC` + `KEYEVENTF_SCANCODE`) for Backspace
/// and tiny 1-2ms pacing between backspaces and Unicode characters so game input loops don't drop events.
fn inject_game_scancode(backspace_count: usize, output: &str) {
    let bs_scan = unsafe { MapVirtualKeyW(VK_BACK as u32, MAPVK_VK_TO_VSC) as u16 };

    for _ in 0..backspace_count {
        let pair = [
            make_scancode_input(VK_BACK, bs_scan, KEYEVENTF_SCANCODE),
            make_scancode_input(VK_BACK, bs_scan, KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP),
        ];
        send_inputs(&pair);
        thread::sleep(Duration::from_millis(1));
    }

    if backspace_count > 0 && !output.is_empty() {
        thread::sleep(Duration::from_millis(2));
    }

    for u in output.encode_utf16() {
        let pair = [make_unicode_input(u, false), make_unicode_input(u, true)];
        send_inputs(&pair);
        thread::sleep(Duration::from_millis(1));
    }
}

/// Clipboard paste fallback for apps rejecting `KEYEVENTF_UNICODE`:
/// Best-effort saves/restores CF_UNICODETEXT clipboard text and pastes via `Ctrl+V`.
fn inject_clipboard(backspace_count: usize, output: &str) {
    if backspace_count > 0 {
        let mut bs = Vec::with_capacity(backspace_count * 2);
        for _ in 0..backspace_count {
            bs.push(make_vk_input(VK_BACK, 0));
            bs.push(make_vk_input(VK_BACK, KEYEVENTF_KEYUP));
        }
        send_inputs(&bs);
        thread::sleep(Duration::from_millis(5));
    }

    if output.is_empty() {
        return;
    }

    let previous = read_clipboard_unicode();
    if !write_clipboard_unicode(output) {
        inject_default(0, output);
        return;
    }

    let paste = [
        make_vk_input(VK_CONTROL, 0),
        make_vk_input(VK_V, 0),
        make_vk_input(VK_V, KEYEVENTF_KEYUP),
        make_vk_input(VK_CONTROL, KEYEVENTF_KEYUP),
    ];
    send_inputs(&paste);

    if let Some(prev_text) = previous {
        thread::sleep(Duration::from_millis(30));
        let _ = write_clipboard_unicode(&prev_text);
    }
}

fn open_clipboard_retry() -> bool {
    for _ in 0..4 {
        if unsafe { OpenClipboard(null_mut()) } != 0 {
            return true;
        }
        thread::sleep(Duration::from_millis(2));
    }
    false
}

fn read_clipboard_unicode() -> Option<String> {
    if !open_clipboard_retry() {
        return None;
    }
    let result = unsafe {
        let handle: HGLOBAL = GetClipboardData(CF_UNICODETEXT as u32);
        if handle.is_null() {
            None
        } else {
            let ptr = GlobalLock(handle) as *const u16;
            if ptr.is_null() {
                None
            } else {
                let mut len = 0usize;
                while *ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                let text = String::from_utf16_lossy(slice);
                GlobalUnlock(handle);
                Some(text)
            }
        }
    };
    unsafe { CloseClipboard() };
    result
}

fn write_clipboard_unicode(text: &str) -> bool {
    if !open_clipboard_retry() {
        return false;
    }

    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    let ok = unsafe {
        if EmptyClipboard() == 0 {
            false
        } else {
            let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
            if hmem.is_null() {
                false
            } else {
                let ptr = GlobalLock(hmem) as *mut u16;
                if ptr.is_null() {
                    false
                } else {
                    std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                    GlobalUnlock(hmem);
                    !SetClipboardData(CF_UNICODETEXT as u32, hmem).is_null()
                }
            }
        }
    };

    unsafe { CloseClipboard() };
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_hook_state(cfg: AppConfig) -> HookState {
        let (tx, _rx) = mpsc::channel();
        HookState {
            config: Arc::new(RwLock::new(cfg)),
            recording_hotkey: Arc::new(AtomicBool::new(false)),
            active_app: Arc::new(RwLock::new(ForegroundInfo::default())),
            on_toggle_ev: Box::new(|| {}),
            engine: Engine::new(),
            async_sender: tx,
            mod_ctrl: false,
            mod_shift: false,
            mod_alt: false,
            mod_win: false,
            mod_combo_armed: None,
            mod_combo_dirty: false,
            suppressed_hotkey_vk: None,
        }
    }

    #[test]
    fn modifier_only_ctrl_shift_triggers_once_on_release() {
        let cfg = AppConfig::default();
        let mut st = dummy_hook_state(cfg.clone());

        assert_eq!(st.handle_modifier_event(VK_LCONTROL as u32, true, &cfg), None);
        assert_eq!(st.handle_modifier_event(VK_LSHIFT as u32, true, &cfg), None);
        assert_eq!(
            st.handle_modifier_event(VK_LSHIFT as u32, false, &cfg),
            Some(HotkeyAction::ToggleEv)
        );
        assert_eq!(st.handle_modifier_event(VK_LCONTROL as u32, false, &cfg), None);
    }

    #[test]
    fn modifier_only_ctrl_shift_aborts_if_other_key_pressed() {
        let cfg = AppConfig::default();
        let mut st = dummy_hook_state(cfg.clone());

        st.handle_modifier_event(VK_LCONTROL as u32, true, &cfg);
        st.handle_modifier_event(VK_LSHIFT as u32, true, &cfg);
        st.mod_combo_dirty = true;
        st.mod_combo_armed = None;
        assert_eq!(st.handle_modifier_event(VK_LSHIFT as u32, false, &cfg), None);
        assert_eq!(st.handle_modifier_event(VK_LCONTROL as u32, false, &cfg), None);
    }

    #[test]
    fn alt_z_matches_syskeydown_suppresses_repeat_and_swallows_syskeyup() {
        let mut cfg = AppConfig::default();
        cfg.toggle_ev_hotkey = Hotkey {
            ctrl: false,
            shift: false,
            alt: true,
            win: false,
            key_vk: 0x5A, // 'Z'
        };
        let mut st = dummy_hook_state(cfg.clone());

        // Simulate stale cached Ctrl flag from a missed keyup: live OS mods must win!
        st.mod_ctrl = true;

        // WM_SYSKEYDOWN for 'Z' with LLKHF_ALTDOWN active
        let alt_from_flags = (LLKHF_ALTDOWN & LLKHF_ALTDOWN) != 0;
        assert!(alt_from_flags);
        let is_down_sys = WM_SYSKEYDOWN == WM_KEYDOWN || WM_SYSKEYDOWN == WM_SYSKEYDOWN;
        assert!(is_down_sys);

        assert_eq!(
            st.evaluate_key_hotkey(0x5A, true, (false, false, alt_from_flags, false), &cfg),
            KeyHotkeyDecision::Trigger(HotkeyAction::ToggleEv)
        );
        // Auto-repeat WM_SYSKEYDOWN must swallow without toggling a second time
        assert_eq!(
            st.evaluate_key_hotkey(0x5A, true, (false, false, alt_from_flags, false), &cfg),
            KeyHotkeyDecision::SwallowOnly
        );
        // Matching WM_SYSKEYUP must swallow and re-arm for the next press
        let is_up_sys = WM_SYSKEYUP == WM_KEYUP || WM_SYSKEYUP == WM_SYSKEYUP;
        assert!(is_up_sys);
        assert_eq!(
            st.evaluate_key_hotkey(0x5A, false, (false, false, alt_from_flags, false), &cfg),
            KeyHotkeyDecision::SwallowOnly
        );
        // Next Alt+Z press triggers cleanly again
        assert_eq!(
            st.evaluate_key_hotkey(0x5A, true, (false, false, alt_from_flags, false), &cfg),
            KeyHotkeyDecision::Trigger(HotkeyAction::ToggleEv)
        );
    }

    #[test]
    fn strategy_resolution_precedence() {
        let mut cfg = AppConfig::default();
        let app = Arc::new(RwLock::new(ForegroundInfo {
            hwnd: 1,
            exe: "chrome.exe".to_string(),
            class_name: "Chrome_WidgetWin_1".to_string(),
            is_game: false,
            is_chromium: true,
        }));
        assert_eq!(resolve_strategy(&cfg, &app), SendStrategy::ChromiumFix);

        cfg.use_special_cases = true;
        cfg.special_cases
            .insert("chrome.exe".to_string(), SendStrategy::Clipboard);
        assert_eq!(resolve_strategy(&cfg, &app), SendStrategy::Clipboard);

        cfg.use_special_cases = false;
        let game = Arc::new(RwLock::new(ForegroundInfo {
            hwnd: 2,
            exe: "valorant.exe".to_string(),
            class_name: "UnrealWindow".to_string(),
            is_game: true,
            is_chromium: false,
        }));
        assert_eq!(resolve_strategy(&cfg, &game), SendStrategy::GameScanCode);
    }
}
