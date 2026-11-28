use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InputMethod {
    Telex,
    Vni,
    Viqr,
    TelexSimple,
    TelexSimple2,
    TelexVni,
    Custom,
}

impl Default for InputMethod {
    fn default() -> Self {
        Self::Telex
    }
}

impl InputMethod {
    pub const ALL: [InputMethod; 7] = [
        InputMethod::Telex,
        InputMethod::Vni,
        InputMethod::Viqr,
        InputMethod::TelexSimple,
        InputMethod::TelexSimple2,
        InputMethod::TelexVni,
        InputMethod::Custom,
    ];

    pub fn display_name(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (Self::Telex, _) => "Telex",
            (Self::Vni, _) => "VNI",
            (Self::Viqr, _) => "VIQR",
            (Self::TelexSimple, UiLang::Vi) => "Telex đơn giản",
            (Self::TelexSimple, UiLang::En) => "Simple Telex",
            (Self::TelexSimple2, UiLang::Vi) => "Telex đơn giản 2",
            (Self::TelexSimple2, UiLang::En) => "Simple Telex 2",
            (Self::TelexVni, _) => "Telex + VNI",
            (Self::Custom, UiLang::Vi) => "Tự định nghĩa",
            (Self::Custom, UiLang::En) => "Custom",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Charset {
    Unicode,
    UnicodeComposite,
    VniWindows,
    Tcvn3,
    Viqr,
}

impl Default for Charset {
    fn default() -> Self {
        Self::Unicode
    }
}

impl Charset {
    pub const ALL: [Charset; 5] = [
        Charset::Unicode,
        Charset::UnicodeComposite,
        Charset::VniWindows,
        Charset::Tcvn3,
        Charset::Viqr,
    ];

    pub fn display_name(self, lang: UiLang) -> &'static str {
        match (self, lang) {
            (Self::Unicode, _) => "Unicode",
            (Self::UnicodeComposite, UiLang::Vi) => "Unicode tổ hợp",
            (Self::UnicodeComposite, UiLang::En) => "Unicode Composite",
            (Self::VniWindows, _) => "VNI Windows",
            (Self::Tcvn3, _) => "TCVN3 (ABC)",
            (Self::Viqr, _) => "VIQR",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

impl Default for ThemeMode {
    fn default() -> Self {
        Self::System
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UiLang {
    Vi,
    En,
}

impl Default for UiLang {
    fn default() -> Self {
        Self::Vi
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SendStrategy {
    Default,
    ChromiumFix,
    GameScanCode,
    Clipboard,
    Disabled,
}

impl Default for SendStrategy {
    fn default() -> Self {
        Self::Default
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SoundPreset {
    Woodblock,
    Kalimba,
    TeacupBell,
    SoftPop,
    CreamyThock,
    PaperFlip,
}

impl Default for SoundPreset {
    fn default() -> Self {
        Self::Woodblock
    }
}

impl SoundPreset {
    pub const ALL: [SoundPreset; 6] = [
        SoundPreset::Woodblock,
        SoundPreset::Kalimba,
        SoundPreset::TeacupBell,
        SoundPreset::SoftPop,
        SoundPreset::CreamyThock,
        SoundPreset::PaperFlip,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkey {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
    /// Virtual-key code (`VK_*`). `0` means a modifier-only hotkey (e.g., Ctrl+Shift).
    pub key_vk: u32,
}

impl Default for Hotkey {
    fn default() -> Self {
        Self::disabled()
    }
}

impl Hotkey {
    pub const fn disabled() -> Self {
        Self {
            ctrl: false,
            shift: false,
            alt: false,
            win: false,
            key_vk: 0,
        }
    }

    pub const fn ctrl_shift() -> Self {
        Self {
            ctrl: true,
            shift: true,
            alt: false,
            win: false,
            key_vk: 0,
        }
    }

    pub const fn is_disabled(&self) -> bool {
        !self.ctrl && !self.shift && !self.alt && !self.win && self.key_vk == 0
    }

    pub const fn is_modifier_only(&self) -> bool {
        self.key_vk == 0 && (self.ctrl || self.shift || self.alt || self.win)
    }

    pub const fn modifier_count(&self) -> u8 {
        (self.ctrl as u8) + (self.shift as u8) + (self.alt as u8) + (self.win as u8)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomMethodMap {
    pub acute: String,
    pub grave: String,
    pub hook: String,
    pub tilde: String,
    pub dot: String,
    pub remove_tone: String,
    pub a_circumflex: String,
    pub e_circumflex: String,
    pub o_circumflex: String,
    pub d_stroke: String,
    pub horn_breve: String,
}

impl Default for CustomMethodMap {
    fn default() -> Self {
        Self {
            acute: "s".to_string(),
            grave: "f".to_string(),
            hook: "r".to_string(),
            tilde: "x".to_string(),
            dot: "j".to_string(),
            remove_tone: "z".to_string(),
            a_circumflex: "a".to_string(),
            e_circumflex: "e".to_string(),
            o_circumflex: "o".to_string(),
            d_stroke: "d".to_string(),
            horn_breve: "w".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub enabled_vn: bool,
    pub charset: Charset,
    pub input_method: InputMethod,
    pub custom_method: CustomMethodMap,
    pub modern_tone: bool,
    pub free_tone: bool,
    pub auto_capitalize: bool,
    pub allow_fjwz: bool,
    pub spell_check: bool,
    pub toggle_ev_hotkey: Hotkey,
    pub restore_key_hotkey: Hotkey,
    pub auto_app_switch: bool,
    pub app_modes: BTreeMap<String, bool>,
    pub game_mode: bool,
    pub use_special_cases: bool,
    pub special_cases: BTreeMap<String, SendStrategy>,
    pub run_as_admin: bool,
    pub start_with_windows: bool,
    pub show_on_startup: bool,
    pub language: UiLang,
    pub theme: ThemeMode,
    pub sound_notify: bool,
    #[serde(default)]
    pub sound_preset: SoundPreset,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            enabled_vn: true,
            charset: Charset::Unicode,
            input_method: InputMethod::Telex,
            custom_method: CustomMethodMap::default(),
            modern_tone: true,
            free_tone: true,
            auto_capitalize: false,
            allow_fjwz: true,
            spell_check: true,
            toggle_ev_hotkey: Hotkey::ctrl_shift(),
            restore_key_hotkey: Hotkey::disabled(),
            auto_app_switch: true,
            app_modes: BTreeMap::new(),
            game_mode: true,
            use_special_cases: false,
            special_cases: BTreeMap::new(),
            run_as_admin: false,
            start_with_windows: false,
            show_on_startup: true,
            language: UiLang::Vi,
            theme: ThemeMode::System,
            sound_notify: true,
            sound_preset: SoundPreset::Woodblock,
        }
    }
}

pub fn normalize_exe_name(exe: &str) -> String {
    let trimmed = exe.trim();
    let basename = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .trim();
    basename.to_ascii_lowercase()
}

impl AppConfig {
    pub fn normalize(&mut self) {
        let mut normalized_modes = BTreeMap::new();
        for (exe, vn) in &self.app_modes {
            let key = normalize_exe_name(exe);
            if !key.is_empty() {
                normalized_modes.insert(key, *vn);
            }
        }
        self.app_modes = normalized_modes;

        let mut normalized_special = BTreeMap::new();
        for (exe, strategy) in &self.special_cases {
            let key = normalize_exe_name(exe);
            if !key.is_empty() {
                normalized_special.insert(key, *strategy);
            }
        }
        self.special_cases = normalized_special;
    }

    pub fn portable_path() -> Option<PathBuf> {
        env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|dir| dir.join("config.json")))
    }

    pub fn appdata_path() -> Option<PathBuf> {
        env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("ViTV").join("config.json"))
    }

    pub fn load() -> Self {
        let candidates = [Self::portable_path(), Self::appdata_path()];
        for path in candidates.into_iter().flatten() {
            if path.is_file() {
                if let Ok(raw) = fs::read_to_string(&path) {
                    if let Ok(mut cfg) = serde_json::from_str::<Self>(&raw) {
                        cfg.normalize();
                        return cfg;
                    }
                }
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<PathBuf, String> {
        let mut clone = self.clone();
        clone.normalize();
        let json = serde_json::to_string_pretty(&clone)
            .map_err(|e| format!("Failed to serialize config: {e}"))?;

        if let Some(portable) = Self::portable_path() {
            if write_config_file(&portable, &json).is_ok() {
                return Ok(portable);
            }
        }

        if let Some(appdata) = Self::appdata_path() {
            write_config_file(&appdata, &json)
                .map_err(|e| format!("Failed to save config to {}: {e}", appdata.display()))?;
            return Ok(appdata);
        }

        Err("No writable config path available".to_string())
    }
}

fn write_config_file(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, content)?;
    if let Err(_) = fs::rename(&tmp, path) {
        fs::write(path, content)?;
        let _ = fs::remove_file(&tmp);
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeInfo {
    pub is_admin: bool,
    pub system_dark: bool,
    pub active_exe: String,
    pub version: String,
    pub running_apps: Vec<String>,
}

impl Default for RuntimeInfo {
    fn default() -> Self {
        Self {
            is_admin: false,
            system_dark: false,
            active_exe: String::new(),
            version: APP_VERSION.to_string(),
            running_apps: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiCommand {
    GetState,
    UpdateConfig { config: AppConfig },
    ToggleEv,
    SetAppMode { exe: String, vn: bool },
    RemoveAppMode { exe: String },
    SetSpecialCase { exe: String, strategy: SendStrategy },
    RemoveSpecialCase { exe: String },
    ListRunningApps,
    TestSound {
        #[serde(default)]
        preset: Option<SoundPreset>,
    },
    StartDrag,
    MinimizeWindow,
    RelaunchAdmin,
    HideWindow,
    ExitApp,
    SetRecordingHotkey { active: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiEvent {
    State {
        config: AppConfig,
        runtime: RuntimeInfo,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_matches_spec() {
        let cfg = AppConfig::default();
        assert!(cfg.enabled_vn);
        assert_eq!(cfg.charset, Charset::Unicode);
        assert_eq!(cfg.input_method, InputMethod::Telex);
        assert!(cfg.modern_tone);
        assert!(cfg.free_tone);
        assert!(!cfg.auto_capitalize);
        assert!(cfg.allow_fjwz);
        assert!(cfg.spell_check);
        assert_eq!(cfg.toggle_ev_hotkey, Hotkey::ctrl_shift());
        assert!(cfg.restore_key_hotkey.is_disabled());
        assert!(cfg.auto_app_switch);
        assert!(cfg.game_mode);
        assert!(!cfg.use_special_cases);
        assert!(!cfg.run_as_admin);
        assert!(!cfg.start_with_windows);
        assert!(cfg.show_on_startup);
        assert_eq!(cfg.language, UiLang::Vi);
        assert_eq!(cfg.theme, ThemeMode::System);
        assert!(cfg.sound_notify);
        assert_eq!(cfg.sound_preset, SoundPreset::Woodblock);
    }

    #[test]
    fn sound_preset_serialization_and_backwards_compat() {
        // Older config JSON without `sound_preset` should default to Woodblock.
        let legacy_json = r#"{"enabled_vn":false,"sound_notify":true}"#;
        let parsed_legacy: AppConfig = serde_json::from_str(legacy_json).unwrap();
        assert!(!parsed_legacy.enabled_vn);
        assert_eq!(parsed_legacy.sound_preset, SoundPreset::Woodblock);

        // All 6 SoundPreset variants roundtrip cleanly in PascalCase.
        for preset in SoundPreset::ALL {
            let encoded = serde_json::to_string(&preset).unwrap();
            let decoded: SoundPreset = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, preset);
        }

        // TestSound accepts both omitted preset and explicit preset.
        let bare: UiCommand = serde_json::from_str(r#"{"type":"test_sound"}"#).unwrap();
        assert_eq!(bare, UiCommand::TestSound { preset: None });

        let with_preset: UiCommand =
            serde_json::from_str(r#"{"type":"test_sound","preset":"Kalimba"}"#).unwrap();
        assert_eq!(
            with_preset,
            UiCommand::TestSound {
                preset: Some(SoundPreset::Kalimba)
            }
        );

        let drag: UiCommand = serde_json::from_str(r#"{"type":"start_drag"}"#).unwrap();
        assert_eq!(drag, UiCommand::StartDrag);

        let min: UiCommand = serde_json::from_str(r#"{"type":"minimize_window"}"#).unwrap();
        assert_eq!(min, UiCommand::MinimizeWindow);

        let exit: UiCommand = serde_json::from_str(r#"{"type":"exit_app"}"#).unwrap();
        assert_eq!(exit, UiCommand::ExitApp);
        assert_eq!(serde_json::to_string(&exit).unwrap(), r#"{"type":"exit_app"}"#);
        assert_eq!(parsed_legacy.language, UiLang::Vi);
    }

    #[test]
    fn ui_command_and_event_serde_roundtrip() {
        let cmd = UiCommand::SetSpecialCase {
            exe: "brave.exe".to_string(),
            strategy: SendStrategy::ChromiumFix,
        };
        let raw = serde_json::to_string(&cmd).unwrap();
        assert!(raw.contains(r#""type":"set_special_case""#));
        assert!(raw.contains(r#""strategy":"ChromiumFix""#));
        let parsed: UiCommand = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed, cmd);

        let evt = UiEvent::State {
            config: AppConfig::default(),
            runtime: RuntimeInfo::default(),
        };
        let evt_raw = serde_json::to_string(&evt).unwrap();
        assert!(evt_raw.contains(r#""type":"state""#));
        let parsed_evt: UiEvent = serde_json::from_str(&evt_raw).unwrap();
        assert_eq!(parsed_evt, evt);
    }

    #[test]
    fn normalize_exe_keys() {
        assert_eq!(normalize_exe_name(r"C:\Program Files\Brave\Brave.EXE"), "brave.exe");
        assert_eq!(normalize_exe_name("  Code.exe "), "code.exe");
    }
}
