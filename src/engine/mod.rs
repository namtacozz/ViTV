pub mod charset;
pub mod input_method;
pub mod syllable;

use std::collections::VecDeque;

use crate::config::{AppConfig, InputMethod};
use crate::engine::charset::{encode_str, utf16_len};
use crate::engine::input_method::is_word_key;
use crate::engine::syllable::SyllableBuffer;

const MAX_WORD_HISTORY: usize = 32;

/// Result returned by `Engine` telling the platform hook how to update the active text field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyResult {
    /// Number of UTF-16 code units (Backspaces) to delete before emitting `output`.
    pub backspace_count: usize,
    /// Text to inject in the configured target charset.
    pub output: String,
    /// When `false`, the hook should pass the original keystroke through untouched.
    /// When `true`, the hook must swallow the original keystroke and inject `backspace_count` + `output`.
    pub consumed: bool,
}

impl KeyResult {
    pub fn passthrough() -> Self {
        Self {
            backspace_count: 0,
            output: String::new(),
            consumed: false,
        }
    }

    pub fn replace(backspace_count: usize, output: String) -> Self {
        Self {
            backspace_count,
            output,
            consumed: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct WordRecord {
    pub raw: String,
    pub rendered: String,
}

/// Core stateful Vietnamese typing engine.
#[derive(Debug, Clone)]
pub struct Engine {
    buffer: SyllableBuffer,
    /// Exact encoded string currently displayed on screen for the active word,
    /// used to compute minimal UTF-16 backspace diffs across all 5 charsets.
    last_encoded: String,
    /// True when the next typed alphabetic character should be auto-capitalized.
    pub need_cap_next: bool,
    /// Tracks `.` / `!` / `?` waiting for a following Space/Enter/Tab before capitalizing
    /// (prevents `config.json` or `google.com` from capitalizing after `.`).
    pending_sentence_punct: bool,
    /// Recent committed words for inspection/diagnostics.
    word_history: VecDeque<WordRecord>,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    pub fn new() -> Self {
        Self {
            buffer: SyllableBuffer::new(),
            last_encoded: String::new(),
            need_cap_next: false,
            pending_sentence_punct: false,
            word_history: VecDeque::with_capacity(MAX_WORD_HISTORY),
        }
    }

    /// Clears the current word buffer (called on mouse click, arrows, Ctrl+shortcuts, window switch).
    pub fn reset(&mut self) {
        self.buffer.clear();
        self.last_encoded.clear();
        self.need_cap_next = false;
        self.pending_sentence_punct = false;
    }

    /// Resets the current word buffer and explicitly sets sentence auto-capitalize state.
    pub fn reset_sentence(&mut self, cap_next: bool) {
        self.buffer.clear();
        self.last_encoded.clear();
        self.need_cap_next = cap_next;
        self.pending_sentence_punct = false;
    }

    /// Returns whether `ch` belongs to the active input method's word/modifier keys.
    pub fn is_word_key(&self, ch: char, cfg: &AppConfig) -> bool {
        is_word_key(ch, cfg)
    }

    /// Returns the current active word in canonical Unicode NFC.
    pub fn current_word_nfc(&self, cfg: &AppConfig) -> String {
        self.buffer.render_nfc(cfg.modern_tone)
    }

    /// Returns the current raw ASCII keystrokes for the active word.
    pub fn raw_word(&self) -> String {
        self.buffer.raw_string()
    }

    /// Returns recent committed words.
    pub fn word_history(&self) -> &VecDeque<WordRecord> {
        &self.word_history
    }

    /// Processes a single character keystroke.
    pub fn process_char(&mut self, ch: char, cfg: &AppConfig) -> KeyResult {
        if !cfg.enabled_vn {
            return KeyResult::passthrough();
        }

        // Non-word punctuation/delimiters passed to process_char (except active VIQR/Telex/VNI/Custom keys).
        if !is_word_key(ch, cfg) {
            self.process_delimiter(ch, cfg);
            return KeyResult::passthrough();
        }

        // Special case for VIQR `.` and `?` when buffer is empty or bypassed:
        // treat them as sentence punctuation rather than tone keys!
        if cfg.input_method == InputMethod::Viqr
            && matches!(ch, '.' | '?')
            && !self.buffer.viqr_escape_next
            && (self.buffer.is_empty() || self.buffer.bypassed)
        {
            self.process_delimiter(ch, cfg);
            return KeyResult::passthrough();
        }

        // Apply auto-capitalize on the first alphabetic character of a new sentence.
        let mut effective_ch = ch;
        let mut auto_capped = false;
        if self.buffer.is_empty() {
            if cfg.auto_capitalize && self.need_cap_next && ch.is_ascii_alphabetic() {
                if ch.is_ascii_lowercase() {
                    effective_ch = ch.to_ascii_uppercase();
                    auto_capped = true;
                }
                self.need_cap_next = false;
                self.pending_sentence_punct = false;
            } else {
                // Typing a letter directly after `.` without space (e.g. `config.json`) cancels pending punct.
                self.pending_sentence_punct = false;
                if ch.is_ascii_alphabetic() {
                    self.need_cap_next = false;
                }
            }
        }

        let old_encoded = self.last_encoded.clone();
        self.buffer.push_char(effective_ch, cfg);
        let new_nfc = self.buffer.render_nfc(cfg.modern_tone);
        let new_encoded = encode_str(&new_nfc, cfg.charset);

        // VIQR `\` escape prefix buffers invisibly until next char arrives:
        // swallow the backslash so only the escaped character is emitted next.
        if self.buffer.viqr_escape_next && new_encoded == old_encoded {
            return KeyResult::replace(0, String::new());
        }

        self.last_encoded = new_encoded.clone();

        let (bs, out) = compute_utf16_diff(&old_encoded, &new_encoded);

        // If no backspace is needed and the output is literally the original unmodified char,
        // pass through natively for zero latency!
        if !auto_capped && bs == 0 && out.len() == ch.len_utf8() && out.starts_with(ch) {
            KeyResult::passthrough()
        } else {
            KeyResult::replace(bs, out)
        }
    }

    /// Synchronizes internal buffer when the user presses Backspace.
    pub fn process_backspace(&mut self, cfg: &AppConfig) -> KeyResult {
        if !cfg.enabled_vn || self.buffer.is_empty() {
            self.last_encoded.clear();
            return KeyResult::passthrough();
        }

        let old_encoded = self.last_encoded.clone();
        self.buffer.pop_letter(cfg);
        let new_nfc = self.buffer.render_nfc(cfg.modern_tone);
        let new_encoded = encode_str(&new_nfc, cfg.charset);
        self.last_encoded = new_encoded.clone();

        let (bs, out) = compute_utf16_diff(&old_encoded, &new_encoded);

        // If the visual change is simply deleting 1 UTF-16 code unit from the end,
        // let the OS handle Backspace natively!
        if bs == 1 && out.is_empty() {
            KeyResult::passthrough()
        } else {
            KeyResult::replace(bs, out)
        }
    }

    /// Handles word delimiters (Space, Enter, `.`, `!`, `?`, Tab, punctuation) and
    /// updates `auto_capitalize` sentence state.
    pub fn process_delimiter(&mut self, ch: char, cfg: &AppConfig) {
        if !self.buffer.is_empty() {
            let record = WordRecord {
                raw: self.buffer.raw_string(),
                rendered: self.buffer.render_nfc(cfg.modern_tone),
            };
            if self.word_history.len() >= MAX_WORD_HISTORY {
                self.word_history.pop_front();
            }
            self.word_history.push_back(record);
            self.buffer.clear();
            self.last_encoded.clear();
        }

        match ch {
            '\n' | '\r' => {
                self.need_cap_next = true;
                self.pending_sentence_punct = false;
            }
            '.' | '!' | '?' => {
                self.pending_sentence_punct = true;
                self.need_cap_next = false;
            }
            ' ' | '\t' => {
                if self.pending_sentence_punct {
                    self.need_cap_next = true;
                    self.pending_sentence_punct = false;
                }
                // If `need_cap_next` is already true (e.g. after Enter or multiple spaces after `.`), preserve it.
            }
            _ => {
                self.pending_sentence_punct = false;
                self.need_cap_next = false;
            }
        }
    }

    /// Replaces the currently composed Vietnamese word with its original raw ASCII keystrokes.
    pub fn restore_raw_word(&mut self, cfg: &AppConfig) -> KeyResult {
        if !cfg.enabled_vn || self.buffer.is_empty() {
            return KeyResult::passthrough();
        }
        let old_encoded = self.last_encoded.clone();
        if !self.buffer.restore_raw() {
            return KeyResult::passthrough();
        }
        let new_encoded = self.buffer.raw_string();
        self.last_encoded = new_encoded.clone();

        let (bs, out) = compute_utf16_diff(&old_encoded, &new_encoded);
        if bs == 0 && out.is_empty() {
            KeyResult::passthrough()
        } else {
            KeyResult::replace(bs, out)
        }
    }
}

/// Computes minimal `(backspace_utf16_count, insert_text)` to transform `old` into `new`.
fn compute_utf16_diff(old: &str, new: &str) -> (usize, String) {
    let mut prefix_bytes = 0usize;
    for (oc, nc) in old.chars().zip(new.chars()) {
        if oc == nc {
            prefix_bytes += oc.len_utf8();
        } else {
            break;
        }
    }
    let old_tail = &old[prefix_bytes..];
    let new_tail = &new[prefix_bytes..];
    (utf16_len(old_tail), new_tail.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Charset, CustomMethodMap, InputMethod};

    /// Simulates a Windows text box receiving `KeyResult` edits via UTF-16 Backspaces + Unicode output.
    fn apply_result(screen: &mut String, ch: Option<char>, res: KeyResult) {
        if res.consumed {
            let mut units: Vec<u16> = screen.encode_utf16().collect();
            let new_len = units.len().saturating_sub(res.backspace_count);
            units.truncate(new_len);
            *screen = String::from_utf16(&units).expect("valid UTF-16 after backspace");
            screen.push_str(&res.output);
        } else if let Some(c) = ch {
            screen.push(c);
        } else {
            // Native Backspace deletes 1 UTF-16 code unit
            let mut units: Vec<u16> = screen.encode_utf16().collect();
            units.pop();
            *screen = String::from_utf16(&units).expect("valid UTF-16 after native backspace");
        }
    }

    fn type_text(engine: &mut Engine, input: &str, cfg: &AppConfig) -> String {
        let mut screen = String::new();
        for ch in input.chars() {
            if ch == '\x08' {
                let res = engine.process_backspace(cfg);
                apply_result(&mut screen, None, res);
            } else if ch == ' ' || ch == '\n' {
                engine.process_delimiter(ch, cfg);
                screen.push(ch);
            } else {
                let res = engine.process_char(ch, cfg);
                apply_result(&mut screen, Some(ch), res);
            }
        }
        screen
    }

    fn type_word(input: &str, cfg: &AppConfig) -> String {
        let mut engine = Engine::new();
        type_text(&mut engine, input, cfg)
    }

    #[test]
    fn telex_basic_words_and_case_preservation() {
        let cfg = AppConfig::default(); // Telex, Unicode, modern_tone=true, free_tone=true
        assert_eq!(type_word("vieetj", &cfg), "việt");
        assert_eq!(type_word("Vietej", &cfg), "Việt");
        assert_eq!(type_word("VIETEJ", &cfg), "VIỆT");
        assert_eq!(type_word("Vieetj", &cfg), "Việt");
        assert_eq!(type_word("ddi", &cfg), "đi");
        assert_eq!(type_word("Ddi", &cfg), "Đi");
        assert_eq!(type_word("DDi", &cfg), "Đi");
        assert_eq!(type_word("DDI", &cfg), "ĐI");
        assert_eq!(type_word("dduwowcj", &cfg), "được");
        assert_eq!(type_word("duongwd", &cfg), "đương");
        assert_eq!(type_word("duongwdf", &cfg), "đường");
        assert_eq!(type_word("t][ng", &cfg), "tương");
        assert_eq!(type_word("nguowif", &cfg), "người");
        assert_eq!(type_word("nguoifw", &cfg), "người");
        assert_eq!(type_word("nguyeenx", &cfg), "nguyễn");
        assert_eq!(type_word("tieengs", &cfg), "tiếng");
        assert_eq!(type_word("quocos", &cfg), "quốc");
        assert_eq!(type_word("quow", &cfg), "quơ");
        assert_eq!(type_word("gias", &cfg), "giá");
        assert_eq!(type_word("gif", &cfg), "gì");
        assert_eq!(type_word("giuowngf", &cfg), "giường");
        assert_eq!(type_word("muwa", &cfg), "mưa");
        assert_eq!(type_word("cuwar", &cfg), "cửa");
        assert_eq!(type_word("luuw", &cfg), "lưu");
        assert_eq!(type_word("cuuws", &cfg), "cứu");
        assert_eq!(type_word("tuwong", &cfg), "tương");
        assert_eq!(type_word("nguwoif", &cfg), "người");
        assert_eq!(type_word("hoawcj", &cfg), "hoặc");
        assert_eq!(type_word("ruowuj", &cfg), "rượu");
        assert_eq!(type_word("khuyur", &cfg), "khuỷu");
        assert_eq!(type_word("quyeenf", &cfg), "quyền");
        assert_eq!(type_word("nghieng", &cfg), "nghieng");
        assert_eq!(type_word("nghieeng", &cfg), "nghiêng");
        assert_eq!(type_word("nghiax", &cfg), "nghĩa");
        assert_eq!(type_word("ghees", &cfg), "ghế");
        assert_eq!(type_word("kyx", &cfg), "kỹ");
        assert_eq!(type_word("rust", &cfg), "rút");
        assert_eq!(type_word("ruts", &cfg), "rút");
    }

    #[test]
    fn telex_shortcuts_full_vs_simple_and_simple2() {
        let full = AppConfig {
            input_method: InputMethod::Telex,
            ..AppConfig::default()
        };
        assert_eq!(type_word("w", &full), "ư");
        assert_eq!(type_word("W", &full), "Ư");
        assert_eq!(type_word("tw", &full), "tư");
        assert_eq!(type_word("[", &full), "ơ");
        assert_eq!(type_word("{", &full), "Ơ");
        assert_eq!(type_word("]", &full), "ư");
        assert_eq!(type_word("}", &full), "Ư");
        assert_eq!(type_word("uow", &full), "ươ");

        for method in [InputMethod::TelexSimple, InputMethod::TelexSimple2] {
            let cfg = AppConfig {
                input_method: method,
                ..AppConfig::default()
            };
            assert_eq!(type_word("w", &cfg), "w");
            assert_eq!(type_word("[", &cfg), "[");
            assert_eq!(type_word("]", &cfg), "]");
            assert_eq!(type_word("aw", &cfg), "ă");
            assert_eq!(type_word("ow", &cfg), "ơ");
            assert_eq!(type_word("uw", &cfg), "ư");
            assert_eq!(type_word("uow", &cfg), "ươ");
            assert_eq!(type_word("aa", &cfg), "â");
            assert_eq!(type_word("ee", &cfg), "ê");
            assert_eq!(type_word("oo", &cfg), "ô");
            assert_eq!(type_word("dd", &cfg), "đ");
        }
    }

    #[test]
    fn modern_vs_traditional_tone_placement_and_mixed_case() {
        let modern = AppConfig {
            modern_tone: true,
            ..AppConfig::default()
        };
        let old = AppConfig {
            modern_tone: false,
            ..AppConfig::default()
        };

        assert_eq!(type_word("hoaf", &modern), "hoà");
        assert_eq!(type_word("hoaf", &old), "hòa");
        assert_eq!(type_word("Hoaf", &modern), "Hoà");
        assert_eq!(type_word("Hoaf", &old), "Hòa");
        assert_eq!(type_word("HOaf", &modern), "HOà");
        assert_eq!(type_word("HOaf", &old), "HÒa");

        assert_eq!(type_word("khoer", &modern), "khoẻ");
        assert_eq!(type_word("khoer", &old), "khỏe");
        assert_eq!(type_word("oes", &modern), "oé");
        assert_eq!(type_word("oes", &old), "óe");

        assert_eq!(type_word("Thuys", &modern), "Thuý");
        assert_eq!(type_word("Thuys", &old), "Thúy");
        assert_eq!(type_word("Thuyj", &modern), "Thuỵ");
        assert_eq!(type_word("Thuyj", &old), "Thụy");

        // `qu-` always places tone on vowel after `qu` in BOTH styles
        assert_eq!(type_word("quys", &modern), "quý");
        assert_eq!(type_word("quys", &old), "quý");
        assert_eq!(type_word("quas", &modern), "quá");
        assert_eq!(type_word("quas", &old), "quá");

        // Closed syllables always place tone on 2nd vowel in BOTH styles
        assert_eq!(type_word("toans", &modern), "toán");
        assert_eq!(type_word("toans", &old), "toán");
        assert_eq!(type_word("hoasng", &old), "hoáng");
        assert_eq!(type_word("hoasng", &modern), "hoáng");
    }

    #[test]
    fn free_tone_true_vs_false() {
        let free = AppConfig {
            free_tone: true,
            ..AppConfig::default()
        };
        let strict = AppConfig {
            free_tone: false,
            ..AppConfig::default()
        };

        assert_eq!(type_word("hoas", &free), "hoá");
        assert_eq!(type_word("hoas", &strict), "hoá");
        assert_eq!(type_word("hoafng", &strict), "hoàng");
        assert_eq!(type_word("hoangf", &free), "hoàng");
        assert_eq!(type_word("hoangf", &strict), "hoangf");
    }

    #[test]
    fn vni_viqr_telexvni_and_custom_input_methods() {
        // VNI
        let vni = AppConfig {
            input_method: InputMethod::Vni,
            ..AppConfig::default()
        };
        assert_eq!(type_word("vie6t5", &vni), "việt");
        assert_eq!(type_word("d9uo7c5", &vni), "được");
        assert_eq!(type_word("a8n1", &vni), "ắn");
        assert_eq!(type_word("ho2a", &vni), "hoà");
        assert_eq!(type_word("a10", &vni), "a");
        assert_eq!(type_word("a11", &vni), "a1");
        assert_eq!(type_word("d99", &vni), "d9");

        // VIQR
        let viqr = AppConfig {
            input_method: InputMethod::Viqr,
            ..AppConfig::default()
        };
        assert_eq!(type_word("Vie^.t", &viqr), "Việt");
        assert_eq!(type_word("ddu+o+.c", &viqr), "được");
        assert_eq!(type_word("dduo+c.", &viqr), "được");
        assert_eq!(type_word("a(n'", &viqr), "ắn");
        assert_eq!(type_word("a'", &viqr), "á");
        assert_eq!(type_word("a''", &viqr), "a'");
        assert_eq!(type_word("a\\.", &viqr), "a.");
        assert_eq!(type_word("a\\?", &viqr), "a?");
        assert_eq!(type_word("ha~y", &viqr), "hãy");

        // Telex + VNI
        let tv = AppConfig {
            input_method: InputMethod::TelexVni,
            ..AppConfig::default()
        };
        assert_eq!(type_word("vieetj", &tv), "việt");
        assert_eq!(type_word("vie6t5", &tv), "việt");
        assert_eq!(type_word("d9uowc5", &tv), "được");

        // Custom
        let mut custom_map = CustomMethodMap::default();
        custom_map.acute = "1".to_string();
        custom_map.grave = "2".to_string();
        custom_map.d_stroke = "9".to_string();
        custom_map.e_circumflex = "6".to_string();
        let custom = AppConfig {
            input_method: InputMethod::Custom,
            custom_method: custom_map,
            ..AppConfig::default()
        };
        assert_eq!(type_word("d9e61n", &custom), "đến");
        assert_eq!(type_word("ba2n", &custom), "bàn");
    }

    #[test]
    fn double_key_undo_and_z_remove_tone() {
        let cfg = AppConfig::default();
        assert_eq!(type_word("aa", &cfg), "â");
        assert_eq!(type_word("aaa", &cfg), "aa");
        assert_eq!(type_word("ee", &cfg), "ê");
        assert_eq!(type_word("eee", &cfg), "ee");
        assert_eq!(type_word("oo", &cfg), "ô");
        assert_eq!(type_word("ooo", &cfg), "oo");
        assert_eq!(type_word("dd", &cfg), "đ");
        assert_eq!(type_word("ddd", &cfg), "dd");
        assert_eq!(type_word("as", &cfg), "á");
        assert_eq!(type_word("ass", &cfg), "as");
        assert_eq!(type_word("aw", &cfg), "ă");
        assert_eq!(type_word("aww", &cfg), "aw");
        assert_eq!(type_word("ow", &cfg), "ơ");
        assert_eq!(type_word("oww", &cfg), "ow");
        assert_eq!(type_word("uw", &cfg), "ư");
        assert_eq!(type_word("uww", &cfg), "uw");
        assert_eq!(type_word("uow", &cfg), "ươ");
        assert_eq!(type_word("uoww", &cfg), "uow");
        assert_eq!(type_word("ww", &cfg), "w");
        assert_eq!(type_word("[[", &cfg), "[");
        assert_eq!(type_word("]]", &cfg), "]");
        assert_eq!(type_word("asz", &cfg), "a");
        assert_eq!(type_word("vieetjz", &cfg), "viêt");
    }

    #[test]
    fn spell_check_english_preservation_and_fjwz() {
        let cfg = AppConfig {
            spell_check: true,
            allow_fjwz: true,
            ..AppConfig::default()
        };
        assert_eq!(type_word("window", &cfg), "window");
        assert_eq!(type_word("with", &cfg), "with");
        assert_eq!(type_word("file", &cfg), "file");
        assert_eq!(type_word("text", &cfg), "text");
        assert_eq!(type_word("server", &cfg), "server");
        assert_eq!(type_word("browser", &cfg), "browser");
        assert_eq!(type_word("telex", &cfg), "telex");
        assert_eq!(type_word("config", &cfg), "config");
        assert_eq!(type_word("system", &cfg), "system");
        assert_eq!(type_word("github", &cfg), "github");
        assert_eq!(type_word("google", &cfg), "google");
        assert_eq!(type_word("chrome", &cfg), "chrome");
        assert_eq!(type_word("discord", &cfg), "discord");
        assert_eq!(type_word("next", &cfg), "next");
        assert_eq!(type_word("world", &cfg), "world");
        assert_eq!(type_word("format", &cfg), "format");
        assert_eq!(type_word("update", &cfg), "update");
        assert_eq!(type_word("commit", &cfg), "commit");
        assert_eq!(type_word("firefox", &cfg), "firefox");
        assert_eq!(type_word("code", &cfg), "code");
        assert_eq!(type_word("class", &cfg), "class");
        assert_eq!(type_word("main", &cfg), "main");
        assert_eq!(type_word("join", &cfg), "join");
        assert_eq!(type_word("mouse", &cfg), "mouse");
        assert_eq!(type_word("quiet", &cfg), "quiet");
        assert_eq!(type_word("rusty", &cfg), "rusty");

        // Spell check disabled allows arbitrary non-Vietnamese combinations
        let no_spell = AppConfig {
            spell_check: false,
            ..AppConfig::default()
        };
        assert_eq!(type_word("bras", &no_spell), "brá");
        assert_eq!(type_word("text", &no_spell), "tẽt");

        // `allow_fjwz = true` allows `f/j/w/z` as Vietnamese initials
        assert_eq!(type_word("fas", &cfg), "fá");
        assert_eq!(type_word("zas", &cfg), "zá");

        // `allow_fjwz = false` blocks `f/j/w/z` as Vietnamese initials
        let no_fjwz = AppConfig {
            spell_check: true,
            allow_fjwz: false,
            ..AppConfig::default()
        };
        assert_eq!(type_word("fas", &no_fjwz), "fas");
        assert_eq!(type_word("jas", &no_fjwz), "jas");
        assert_eq!(type_word("zas", &no_fjwz), "zas");
        // Standalone `w` -> `ư` in full Telex still works because `ư` is a vowel, not initial `w`
        assert_eq!(type_word("w", &no_fjwz), "ư");
    }

    #[test]
    fn raw_word_restore() {
        let cfg = AppConfig::default();
        let mut engine = Engine::new();
        let mut screen = String::new();
        for ch in "vieetj".chars() {
            let res = engine.process_char(ch, &cfg);
            apply_result(&mut screen, Some(ch), res);
        }
        assert_eq!(screen, "việt");

        let res = engine.restore_raw_word(&cfg);
        assert!(res.consumed);
        apply_result(&mut screen, None, res);
        assert_eq!(screen, "vieetj");

        // Typing after restore appends literally
        let res = engine.process_char('s', &cfg);
        apply_result(&mut screen, Some('s'), res);
        assert_eq!(screen, "vieetjs");
    }

    #[test]
    fn backspace_editing_mid_word_and_tone_repositioning() {
        let modern = AppConfig {
            modern_tone: true,
            ..AppConfig::default()
        };
        // `việt` -> Backspace -> `việ` -> `n` -> `viện`
        assert_eq!(type_word("vieetj\x08n", &modern), "viện");
        // `hoà` -> Backspace -> `hò` (tone moves back to `o`!)
        assert_eq!(type_word("hoaf\x08", &modern), "hò");
        // `tá` -> Backspace -> `t` -> `o` -> `to` (orphaned tone cleared!)
        assert_eq!(type_word("tas\x08o", &modern), "to");

        // Traditional tone: `hoán` -> Backspace -> `hóa` (tone shifts from `a` back to `o`!)
        let old = AppConfig {
            modern_tone: false,
            ..AppConfig::default()
        };
        assert_eq!(type_word("hoans\x08", &old), "hóa");
    }

    #[test]
    fn auto_capitalize_sentence_flow() {
        let cfg = AppConfig {
            auto_capitalize: true,
            ..AppConfig::default()
        };
        let mut engine = Engine::new();
        let out = type_text(&mut engine, "chaof. hoom nay!\ntowis? xins", &cfg);
        assert_eq!(out, "chào. Hôm nay!\nTới? Xín");

        // Dot without space (domain / filename) must NOT auto-capitalize
        let mut engine2 = Engine::new();
        let out2 = type_text(&mut engine2, "config.json", &cfg);
        assert_eq!(out2, "config.json");

        // Explicit reset_sentence(true)
        let mut engine3 = Engine::new();
        engine3.reset_sentence(true);
        let out3 = type_text(&mut engine3, "vieetj", &cfg);
        assert_eq!(out3, "Việt");
    }

    #[test]
    fn all_five_charsets_and_accurate_backspaces() {
        // 1. Unicode NFC
        let nfc = AppConfig {
            charset: Charset::Unicode,
            ..AppConfig::default()
        };
        assert_eq!(type_word("Vieetj", &nfc), "Việt");

        // 2. Unicode Composite (NFD)
        let nfd = AppConfig {
            charset: Charset::UnicodeComposite,
            ..AppConfig::default()
        };
        let nfd_out = type_word("Vieetj", &nfd);
        assert_eq!(nfd_out, "Vie\u{0323}\u{0302}t");
        // Backspace on NFD: deleting `t` then `ệ` shifts tone to `i` -> `Vị` (NFD)
        assert_eq!(type_word("Vieetj\x08\x08", &nfd), "Vi\u{0323}");
        // Deleting sole vowel `ệ` clears tone and deletes all 3 UTF-16 units cleanly
        assert_eq!(type_word("teetj\x08\x08", &nfd), "t");

        // 3. VNI Windows
        let vni_win = AppConfig {
            charset: Charset::VniWindows,
            ..AppConfig::default()
        };
        let vni_out = type_word("Vieetj", &vni_win);
        assert_eq!(vni_out, "Vie\u{00E4}t");
        assert_eq!(type_word("dduwowcj", &vni_win), "\u{00F1}\u{00F6}\u{00F4}\u{00EF}c");
        assert_eq!(type_word("Vieetj\x08\x08", &vni_win), "V\u{00F2}");
        assert_eq!(type_word("teetj\x08\x08", &vni_win), "t");

        // 4. TCVN3 (ABC)
        let tcvn3 = AppConfig {
            charset: Charset::Tcvn3,
            ..AppConfig::default()
        };
        assert_eq!(type_word("Vieetj", &tcvn3), "Vi\u{00D6}t");
        assert_eq!(type_word("Ddi", &tcvn3), "\u{00A7}i");
        assert_eq!(type_word("ddi", &tcvn3), "\u{00AE}i");
        assert_eq!(type_word("teetj\x08\x08", &tcvn3), "t");

        // 5. VIQR output charset
        let viqr_cs = AppConfig {
            charset: Charset::Viqr,
            ..AppConfig::default()
        };
        assert_eq!(type_word("Vieetj", &viqr_cs), "Vie^.t");
        assert_eq!(type_word("dduwowcj", &viqr_cs), "ddu+o+.c");
        assert_eq!(type_word("Vieetj\x08\x08", &viqr_cs), "Vi.");
        assert_eq!(type_word("teetj\x08\x08", &viqr_cs), "t");
    }

    #[test]
    fn reset_and_word_history_tracking() {
        let cfg = AppConfig::default();
        let mut engine = Engine::new();
        let out = type_text(&mut engine, "xin chaof ", &cfg);
        assert_eq!(out, "xin chào ");
        assert_eq!(engine.word_history().len(), 2);
        assert_eq!(engine.word_history()[0].rendered, "xin");
        assert_eq!(engine.word_history()[1].rendered, "chào");
        assert_eq!(engine.word_history()[1].raw, "chaof");

        let _ = engine.process_char('v', &cfg);
        assert_eq!(engine.raw_word(), "v");
        engine.reset();
        assert!(engine.raw_word().is_empty());
        assert!(!engine.need_cap_next);
    }

    #[test]
    fn standalone_w_horn_and_undo_with_fjwz() {
        for method in [InputMethod::Telex, InputMethod::TelexVni] {
            let cfg = AppConfig {
                input_method: method,
                allow_fjwz: true,
                spell_check: true,
                ..AppConfig::default()
            };
            // Standalone `w` / `W` -> `ư` / `Ư` even with `allow_fjwz = true`
            assert_eq!(type_word("w", &cfg), "ư");
            assert_eq!(type_word("W", &cfg), "Ư");
            assert_eq!(type_word("tw", &cfg), "tư");
            assert_eq!(type_word("ngw", &cfg), "ngư");
            assert_eq!(type_word("chw", &cfg), "chư");
            assert_eq!(type_word("ddw", &cfg), "đư");
            assert_eq!(type_word("giw", &cfg), "giư");
            assert_eq!(type_word("giwx", &cfg), "giữ");
            assert_eq!(type_word("giwax", &cfg), "giữa");
            assert_eq!(type_word("ddwocj", &cfg), "được");
            assert_eq!(type_word("ngwoif", &cfg), "người");

            // Double-key undo `ww`->`w`, `WW`->`W`, `tww`->`tw`, then consonant usage when `allow_fjwz = true`
            assert_eq!(type_word("ww", &cfg), "w");
            assert_eq!(type_word("WW", &cfg), "W");
            assert_eq!(type_word("tww", &cfg), "tw");
            assert_eq!(type_word("wwa", &cfg), "wa");
            assert_eq!(type_word("wwas", &cfg), "wá");
            assert_eq!(type_word("www", &cfg), "ww");
            assert_eq!(type_word("wwww", &cfg), "www");

            // Standard `w` vowel modifiers + undo still smooth
            assert_eq!(type_word("aw", &cfg), "ă");
            assert_eq!(type_word("ow", &cfg), "ơ");
            assert_eq!(type_word("uw", &cfg), "ư");
            assert_eq!(type_word("uow", &cfg), "ươ");
            assert_eq!(type_word("aww", &cfg), "aw");
            assert_eq!(type_word("oww", &cfg), "ow");
            assert_eq!(type_word("uww", &cfg), "uw");
            assert_eq!(type_word("uoww", &cfg), "uow");
        }

        // With `allow_fjwz = false`, `wwas` stays `was` (no tone on disallowed `w` initial)
        let no_fjwz = AppConfig {
            input_method: InputMethod::Telex,
            allow_fjwz: false,
            spell_check: true,
            ..AppConfig::default()
        };
        assert_eq!(type_word("w", &no_fjwz), "ư");
        assert_eq!(type_word("ww", &no_fjwz), "w");
        assert_eq!(type_word("wwas", &no_fjwz), "was");
    }

    #[test]
    fn evkey_grade_spell_check_vietnamese_and_english() {
        let cfg = AppConfig {
            spell_check: true,
            allow_fjwz: true,
            modern_tone: true,
            ..AppConfig::default()
        };
        let old_cfg = AppConfig {
            modern_tone: false,
            ..cfg.clone()
        };

        // 45+ tricky valid Vietnamese words must compose with 100% fidelity
        let vn_cases: &[(&str, &str)] = &[
            ("truowngf", "trường"),
            ("truongwf", "trường"),
            ("nghieeng", "nghiêng"),
            ("khuyur", "khuỷu"),
            ("giuowngf", "giường"),
            ("giuongwf", "giường"),
            ("quynhf", "quỳnh"),
            ("ngoawnf", "ngoằn"),
            ("ngoawngf", "ngoằng"),
            ("chuowng", "chương"),
            ("dduwowcj", "được"),
            ("dduocwj", "được"),
            ("luowix", "lưỡi"),
            ("luoixw", "lưỡi"),
            ("xoaif", "xoài"),
            ("hoaf", "hoà"),
            ("thuys", "thuý"),
            ("nguyeenx", "nguyễn"),
            ("tuyeets", "tuyết"),
            ("quyeets", "quyết"),
            ("quyeenf", "quyền"),
            ("khuayss", "khuays"),
            ("khuaays", "khuấy"),
            ("ruowuj", "rượu"),
            ("huowu", "hươu"),
            ("thuyeenf", "thuyền"),
            ("huynhf", "huỳnh"),
            ("tueechs", "tuếch"),
            ("khoets", "khoét"),
            ("loets", "loét"),
            ("hoawcj", "hoặc"),
            ("xoawns", "xoắn"),
            ("ngoawtj", "ngoặt"),
            ("beenj", "bện"),
            ("beenhj", "bệnh"),
            ("leenhj", "lệnh"),
            ("keenh", "kênh"),
            ("xengr", "xẻng"),
            ("cuwar", "cửa"),
            ("luwar", "lửa"),
            ("nuwax", "nữa"),
            ("guwir", "gửi"),
            ("cuuws", "cứu"),
            ("luuw", "lưu"),
            ("giuwax", "giữa"),
            ("giuwx", "giữ"),
            ("quocos", "quốc"),
            ("quow", "quơ"),
            ("nghiax", "nghĩa"),
            ("ghees", "ghế"),
            ("kieens", "kiến"),
            ("kyx", "kỹ"),
            ("tieengs", "tiếng"),
            ("vieetj", "việt"),
        ];
        for &(raw, expected) in vn_cases {
            assert_eq!(type_word(raw, &cfg), expected, "VN case failed for `{raw}`");
        }
        assert_eq!(type_word("hoaf", &old_cfg), "hòa");
        assert_eq!(type_word("thuys", &old_cfg), "thúy");

        // 50+ common English dev & daily words must NOT be mangled
        let en_cases: &[&str] = &[
            "soft", "sort", "text", "next", "left", "gift", "part", "port", "window", "with",
            "what", "where", "which", "world", "work", "word", "write", "web", "wait", "want",
            "watch", "file", "server", "browser", "telex", "config", "system", "github", "google",
            "chrome", "discord", "cursor", "error", "buffer", "array", "password", "offset",
            "session", "coffee", "asset", "docker", "debug", "deploy", "delete", "select",
            "socket", "return", "export", "import", "render", "async", "await", "const", "struct",
            "match", "trait", "crate", "macro", "mutex", "event", "focus", "hover", "color",
            "thread", "target", "button", "border", "margin", "padding", "widget", "width",
            "parser", "version", "person", "source", "sound", "popup", "input", "output", "sing",
            "ring", "king", "ping", "wing", "center", "city", "get", "gen", "script", "project",
            "react", "branch", "remote", "merge", "fetch", "build", "clean", "click", "shift",
            "enter", "space", "escape",
        ];
        for &word in en_cases {
            assert_eq!(type_word(word, &cfg), word, "EN case mangled for `{word}`");
        }

        // With `allow_fjwz = false`, `fast`, `fix`, `just` also remain untouched English
        let no_fjwz = AppConfig {
            allow_fjwz: false,
            ..cfg
        };
        for &word in &["fast", "fix", "just", "jazz", "zero", "zone"] {
            assert_eq!(type_word(word, &no_fjwz), word);
        }
    }

    #[test]
    fn backspace_typo_recovery_resumes_vietnamese() {
        let cfg = AppConfig {
            spell_check: true,
            allow_fjwz: true,
            modern_tone: true,
            ..AppConfig::default()
        };

        // Typo triggers bypass -> Backspace deletes typo -> Vietnamese resumes cleanly!
        assert_eq!(type_word("chaov\x08f", &cfg), "chào");
        assert_eq!(type_word("br\x08anf", &cfg), "bàn");
        assert_eq!(type_word("ce\x08af", &cfg), "cà");
        assert_eq!(type_word("chafv\x08\x08f", &cfg), "chà");
        assert_eq!(type_word("banfl\x08\x08f", &cfg), "bàn");
        assert_eq!(type_word("hoaa\x08f", &cfg), "hoà");

        // Double-key undo -> Backspace -> retype mark/tone -> valid Vietnamese (no stuck lock!)
        assert_eq!(type_word("vieee\x08etj", &cfg), "việt");
        assert_eq!(type_word("ass\x08s", &cfg), "á");
        assert_eq!(type_word("ddd\x08di", &cfg), "đi");
        assert_eq!(type_word("tww\x08w", &cfg), "tư");
        assert_eq!(type_word("tuongww\x08w", &cfg), "tương");
        assert_eq!(type_word("vieetjj\x08j", &cfg), "việt");
        assert_eq!(type_word("aww\x08wn", &cfg), "ăn");

        // Mid-word Backspace must not leave ghost deleted chars in `raw` if a later typo triggers restore
        assert_eq!(type_word("vieetj\x08nk", &cfg), "vieejnk");

        // Manual restore -> Backspace back to valid prefix -> retype Vietnamese resumes cleanly
        let mut engine = Engine::new();
        let mut screen = String::new();
        for ch in "vieetj".chars() {
            let res = engine.process_char(ch, &cfg);
            apply_result(&mut screen, Some(ch), res);
        }
        assert_eq!(screen, "việt");
        let res = engine.restore_raw_word(&cfg);
        apply_result(&mut screen, None, res);
        assert_eq!(screen, "vieetj");
        // Erase `etj` (3 backspaces -> `vie`), then retype `etj` -> `việt`
        for _ in 0..3 {
            let res = engine.process_backspace(&cfg);
            apply_result(&mut screen, None, res);
        }
        assert_eq!(screen, "vie");
        for ch in "etj".chars() {
            let res = engine.process_char(ch, &cfg);
            apply_result(&mut screen, Some(ch), res);
        }
        assert_eq!(screen, "việt");
    }

    #[test]
    fn disabled_vn_passes_everything_through() {
        let cfg = AppConfig {
            enabled_vn: false,
            ..AppConfig::default()
        };
        let mut engine = Engine::new();
        let res = engine.process_char('s', &cfg);
        assert!(!res.consumed);
        assert_eq!(res.backspace_count, 0);
        assert!(res.output.is_empty());
    }
}
