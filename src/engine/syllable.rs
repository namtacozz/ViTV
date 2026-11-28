use crate::config::AppConfig;
use crate::engine::charset::compose_vowel_nfc;
use crate::engine::input_method::{resolve_actions, InputAction};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VowelMark {
    None,
    Circumflex, // â, ê, ô
    Breve,      // ă
    Horn,       // ơ, ư
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    None,
    Acute, // sắc
    Grave, // huyền
    Hook,  // hỏi
    Tilde, // ngã
    Dot,   // nặng
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Letter {
    /// Lowercase ASCII base character (or literal symbol when bypassed/undone).
    pub base: char,
    /// Exact uppercase flag for per-letter case preservation (`VIỆT`, `Việt`, `HOà`).
    pub upper: bool,
    /// Diacritic mark on vowels (`a/e/o/u`).
    pub mark: VowelMark,
    /// Stroke mark on `d` -> `đ`.
    pub stroked: bool,
    /// If this letter was created from a 1-key shortcut (`w`->`ư`, `[`->`ơ`, `]`->`ư`),
    /// remember the original trigger char so double-key undo restores it verbatim.
    pub shortcut_origin: Option<char>,
    /// Prevents re-applying a mark immediately after an explicit double-key undo.
    pub mark_locked: bool,
}

impl Letter {
    pub fn plain(ch: char) -> Self {
        Self {
            base: ch.to_ascii_lowercase(),
            upper: ch.is_ascii_uppercase(),
            mark: VowelMark::None,
            stroked: false,
            shortcut_origin: None,
            mark_locked: false,
        }
    }

    pub fn is_vowel(&self) -> bool {
        matches!(self.base, 'a' | 'e' | 'i' | 'o' | 'u' | 'y')
    }

    pub fn render(&self, tone: Tone) -> char {
        if self.base == 'd' && self.stroked {
            return if self.upper { 'Đ' } else { 'đ' };
        }
        if self.is_vowel() {
            return compose_vowel_nfc(self.base, self.mark, tone, self.upper);
        }
        if self.upper {
            self.base.to_ascii_uppercase()
        } else {
            self.base
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ParsedSyllable {
    /// Initial consonant slice `0..v_start`.
    v_start: usize,
    /// Vowel cluster slice `v_start..v_end`.
    v_end: usize,
    /// Final consonant slice `v_end..len`.
    valid_structure: bool,
}

#[derive(Debug, Clone)]
pub struct SyllableBuffer {
    pub letters: Vec<Letter>,
    pub tone: Tone,
    pub raw: Vec<char>,
    /// True once spell-check restored raw ASCII or user explicitly restored raw word.
    pub bypassed: bool,
    /// True when VIQR `\` was pressed and the next key must be inserted literally.
    pub viqr_escape_next: bool,
    /// True when VIQR `\` escape emitted a literal punctuation char on this word.
    pub viqr_escaped: bool,
    /// Counts how many times a non-None tone was replaced by a different tone in this word
    /// (protects English words like `cursor` with 3+ tone keys).
    pub tone_changes: u8,
}

impl SyllableBuffer {
    pub fn new() -> Self {
        Self {
            letters: Vec::with_capacity(16),
            tone: Tone::None,
            raw: Vec::with_capacity(20),
            bypassed: false,
            viqr_escape_next: false,
            viqr_escaped: false,
            tone_changes: 0,
        }
    }

    pub fn clear(&mut self) {
        self.letters.clear();
        self.tone = Tone::None;
        self.raw.clear();
        self.bypassed = false;
        self.viqr_escape_next = false;
        self.viqr_escaped = false;
        self.tone_changes = 0;
    }

    pub fn is_empty(&self) -> bool {
        self.letters.is_empty() && !self.viqr_escape_next
    }

    pub fn raw_string(&self) -> String {
        self.raw.iter().collect()
    }

    /// Renders the current syllable in canonical Unicode NFC.
    pub fn render_nfc(&self, modern_tone: bool) -> String {
        if self.bypassed {
            return self.letters.iter().map(|l| l.render(Tone::None)).collect();
        }
        let tone_idx = if self.tone != Tone::None {
            self.find_tone_index(modern_tone)
        } else {
            None
        };

        let mut out = String::with_capacity(self.letters.len() * 2);
        for (i, letter) in self.letters.iter().enumerate() {
            let t = if tone_idx == Some(i) {
                self.tone
            } else {
                Tone::None
            };
            out.push(letter.render(t));
        }
        out
    }

    /// Forces raw ASCII restoration of the current word.
    pub fn restore_raw(&mut self) -> bool {
        if self.raw.is_empty() {
            return false;
        }
        let current = self.render_nfc(true);
        let raw_s = self.raw_string();
        if current == raw_s && self.bypassed {
            return false;
        }
        self.letters = self.raw.iter().map(|&c| Letter::plain(c)).collect();
        self.tone = Tone::None;
        self.bypassed = true;
        self.viqr_escape_next = false;
        true
    }

    /// Removes the last logical letter when the user presses Backspace and re-evaluates
    /// Vietnamese validity so deleting a typo resumes Vietnamese composition cleanly.
    pub fn pop_letter(&mut self, cfg: &AppConfig) -> bool {
        if self.viqr_escape_next {
            self.viqr_escape_next = false;
            return true;
        }
        let Some(popped) = self.letters.pop() else {
            return false;
        };

        if self.letters.is_empty() {
            self.clear();
            return true;
        }

        if self.bypassed {
            self.raw.pop();
            // Re-evaluate Vietnamese validity on remaining buffer: if deleting the typo
            // made the prefix valid again, seamlessly resume Vietnamese composition!
            if self.is_valid_vietnamese_prefix(cfg.allow_fjwz) {
                self.bypassed = false;
                self.tone = Tone::None;
                self.tone_changes = 0;
                self.viqr_escaped = false;
                self.sync_raw_to_plain();
            }
        } else {
            // Keep `raw` accurately aligned with the remaining letters so ghost deleted chars
            // never reappear if a later typo triggers raw restoration.
            self.remove_popped_from_raw(popped);

            if !self.letters.iter().any(|l| l.is_vowel()) {
                // All vowels were deleted (e.g. "tá" -> Backspace -> "t"): drop orphaned tone.
                self.tone = Tone::None;
                self.tone_changes = 0;
                if self.letters.iter().all(|l| l.mark == VowelMark::None && !l.stroked) {
                    self.sync_raw_to_plain();
                }
            }
        }

        // Clear stale undo locks on remaining letters so the user can retype marks/tones
        // after pressing Backspace (e.g. `vieee` -> BS -> `vie` + `e` -> `viê`).
        for l in &mut self.letters {
            l.mark_locked = false;
        }
        if self.letters.iter().all(|l| l.base.is_ascii_alphabetic()) {
            self.viqr_escaped = false;
        }
        if self.tone == Tone::None {
            self.tone_changes = 0;
        }
        true
    }

    fn remove_popped_from_raw(&mut self, popped: Letter) {
        let target = popped
            .shortcut_origin
            .map(|c| c.to_ascii_lowercase())
            .unwrap_or(popped.base);
        if let Some(pos) = self
            .raw
            .iter()
            .rposition(|c| c.to_ascii_lowercase() == target)
        {
            self.raw.remove(pos);
            // If a Telex double-vowel (`aa`/`ee`/`oo`) or `dd` was popped, also drop its paired char if adjacent.
            if popped.shortcut_origin.is_none()
                && (popped.mark == VowelMark::Circumflex || popped.stroked)
                && pos > 0
                && self.raw[pos - 1].to_ascii_lowercase() == target
            {
                self.raw.remove(pos - 1);
            }
        } else {
            self.raw.pop();
        }
    }

    /// Feeds one character into the syllable state machine.
    pub fn push_char(&mut self, ch: char, cfg: &AppConfig) {
        if self.viqr_escape_next {
            self.viqr_escape_next = false;
            self.raw.push(ch);
            self.letters.push(Letter::plain(ch));
            // Keep escaped punctuation verbatim (e.g. `a\.` -> `a.`) without restoring `\`.
            self.viqr_escaped = true;
            return;
        }

        if self.bypassed {
            self.raw.push(ch);
            self.letters.push(Letter::plain(ch));
            return;
        }

        let actions = resolve_actions(ch, cfg);

        // Handle VIQR escape prefix `\` before recording in `raw` so raw matches escaped output.
        if actions.contains(&InputAction::ViqrEscape) {
            self.viqr_escape_next = true;
            return;
        }

        self.raw.push(ch);

        let mut handled = false;
        let mut did_undo = false;
        let mut did_shortcut_undo = false;

        for action in actions {
            let is_shortcut = matches!(
                action,
                InputAction::StandaloneWToU
                    | InputAction::StandaloneHornO
                    | InputAction::StandaloneHornU
            );
            match self.try_apply_action(action, ch, cfg) {
                ActionOutcome::Applied => {
                    handled = true;
                    break;
                }
                ActionOutcome::Undone => {
                    handled = true;
                    did_undo = true;
                    did_shortcut_undo = is_shortcut;
                    break;
                }
                ActionOutcome::Ignored => {}
            }
        }

        if did_undo {
            if did_shortcut_undo {
                // Standalone shortcut undo (`ww`->`w`, `tww`->`tw`, `[[`->`[`): drop the
                // undo key from `raw` so `wwas` with `allow_fjwz=false` stays `was`, not `wwas`.
                self.sync_raw_to_plain();
            }
            // Return immediately without running spell-check on the undo keystroke itself so
            // `ass`->`as`, `aaa`->`aa`, `ddd`->`dd`, `aww`->`aw`, `ww`->`w`, `tww`->`tw` hold.
            // Keep `self.raw` intact for non-shortcut undo so continuing an English word
            // (`buffer`, `error`, `password`, `array`) restores the full ASCII spelling!
            return;
        }

        if !handled {
            // Append as a literal letter.
            let prev_len = self.letters.len();
            self.letters.push(Letter::plain(ch));

            // Convenience: in Vietnamese, `ưo` followed by a final consonant or `i`/`u`
            // (e.g. `t u w o n g` -> `tương`, `n g u w o i` -> `ngươi`) upgrades `o` -> `ơ`.
            if prev_len >= 2 && ch.is_ascii_alphabetic() {
                self.maybe_upgrade_uo_horn();
            }
        }

        if cfg.spell_check && !self.viqr_escaped {
            self.check_validity_or_restore(cfg);
        }
    }

    fn sync_raw_to_plain(&mut self) {
        let mut synced = Vec::with_capacity(self.letters.len());
        for l in &self.letters {
            let c = if l.upper {
                l.base.to_ascii_uppercase()
            } else {
                l.base
            };
            synced.push(c);
        }
        self.raw = synced;
    }

    fn maybe_upgrade_uo_horn(&mut self) {
        let Some(parsed) = self.parse_structure() else {
            return;
        };
        let v_len = parsed.v_end - parsed.v_start;
        if v_len >= 2 {
            let i0 = parsed.v_start;
            let i1 = parsed.v_start + 1;
            if self.letters[i0].base == 'u'
                && self.letters[i0].mark == VowelMark::Horn
                && self.letters[i1].base == 'o'
                && self.letters[i1].mark == VowelMark::None
                && !self.letters[i1].mark_locked
            {
                let has_coda = parsed.v_end < self.letters.len();
                let has_third_vowel = v_len >= 3
                    && matches!(self.letters[parsed.v_start + 2].base, 'i' | 'u');
                if has_coda || has_third_vowel {
                    self.letters[i1].mark = VowelMark::Horn;
                }
            }
        }
    }

    fn try_apply_action(&mut self, action: InputAction, ch: char, cfg: &AppConfig) -> ActionOutcome {
        // Standalone shortcuts (`w` -> `ư`, `[` -> `ơ`, `]` -> `ư`)
        match action {
            InputAction::StandaloneHornO => {
                return self.apply_standalone_shortcut('o', VowelMark::Horn, ch, cfg);
            }
            InputAction::StandaloneHornU => {
                return self.apply_standalone_shortcut('u', VowelMark::Horn, ch, cfg);
            }
            InputAction::StandaloneWToU => {
                return self.apply_standalone_shortcut('u', VowelMark::Horn, ch, cfg);
            }
            InputAction::ViqrEscape => return ActionOutcome::Ignored,
            _ => {}
        }

        // Non-standalone actions require at least one existing letter.
        if self.letters.is_empty() {
            return ActionOutcome::Ignored;
        }

        // If spell check is enabled and the current prefix already has an invalid initial
        // (e.g. `br`, `cl`, or `f` when `allow_fjwz=false`), don't transform it.
        if cfg.spell_check && !self.is_initial_valid(cfg.allow_fjwz) {
            return ActionOutcome::Ignored;
        }

        match action {
            InputAction::StrokeD => self.apply_stroke_d(ch, cfg),
            InputAction::Tone(tone) => self.apply_tone(tone, ch, cfg),
            InputAction::RemoveTone => self.apply_remove_tone(),
            InputAction::Circumflex(target) => self.apply_circumflex(target, ch, cfg),
            InputAction::Breve => self.apply_breve(ch, cfg),
            InputAction::Horn => self.apply_horn(ch, cfg),
            InputAction::HornOrBreve => self.apply_horn_or_breve(ch, cfg),
            InputAction::StandaloneHornO
            | InputAction::StandaloneHornU
            | InputAction::StandaloneWToU
            | InputAction::ViqrEscape => ActionOutcome::Ignored,
        }
    }

    fn apply_standalone_shortcut(
        &mut self,
        vowel_base: char,
        mark: VowelMark,
        ch: char,
        cfg: &AppConfig,
    ) -> ActionOutcome {
        // Double-key undo: `ww` -> `w`, `[[` -> `[`, `]]` -> `]`, `tww` -> `tw`
        if let Some(last) = self.letters.last_mut() {
            if let Some(orig) = last.shortcut_origin {
                if orig.to_ascii_lowercase() == ch.to_ascii_lowercase() {
                    let was_upper = last.upper;
                    *last = Letter {
                        base: orig.to_ascii_lowercase(),
                        upper: was_upper,
                        mark: VowelMark::None,
                        stroked: false,
                        shortcut_origin: None,
                        mark_locked: true,
                    };
                    return ActionOutcome::Undone;
                }
            }
        }

        // Only expand standalone shortcut at:
        // 1. Word start (`w` -> `ư`, `[` -> `ơ`, `]` -> `ư`)
        // 2. Directly after a valid initial consonant (`tw`->`tư`, `ngw`->`ngư`, `chw`->`chư`, `đw`->`đư`),
        //    excluding right after a literal `'w'` so `www` never becomes `wư`!
        // 3. Directly after initial `gi` (`giw`->`giư`, `giwx`->`giữ`, `giwax`->`giữa`)
        // 4. `[` -> `ơ` immediately after `ư` (`t][` -> `tươ`).
        let is_bare_gi = self.letters.len() == 2
            && self.letters[0].base == 'g'
            && !self.letters[0].stroked
            && self.letters[1].base == 'i'
            && self.letters[1].mark == VowelMark::None
            && self.tone == Tone::None;

        let can_expand = if self.letters.is_empty() {
            true
        } else if is_bare_gi {
            true
        } else {
            let all_consonants = self.letters.iter().all(|l| !l.is_vowel());
            if all_consonants {
                let prev_is_w = self.letters.last().map_or(false, |l| l.base == 'w');
                if prev_is_w && ch.to_ascii_lowercase() == 'w' {
                    false
                } else if cfg.spell_check {
                    self.is_initial_valid(cfg.allow_fjwz)
                } else {
                    true
                }
            } else if vowel_base == 'o' && mark == VowelMark::Horn {
                matches!(
                    self.letters.last(),
                    Some(l) if l.base == 'u' && l.mark == VowelMark::Horn
                )
            } else {
                false
            }
        };

        if !can_expand {
            return ActionOutcome::Ignored;
        }

        // Uppercase rule for `[`/`{` and `]`/`}` and `w`/`W`
        let upper = match ch {
            '{' | '}' => true,
            _ => ch.is_ascii_uppercase(),
        };

        self.letters.push(Letter {
            base: vowel_base,
            upper,
            mark,
            stroked: false,
            shortcut_origin: Some(ch),
            mark_locked: false,
        });
        ActionOutcome::Applied
    }

    fn apply_stroke_d(&mut self, ch: char, cfg: &AppConfig) -> ActionOutcome {
        // `đ` only exists as initial consonant at index 0.
        if self.letters[0].base != 'd' {
            return ActionOutcome::Ignored;
        }
        // When `free_tone == false`, require adjacency (`dd` / `d9` right after initial `d`).
        if !cfg.free_tone && self.letters.len() != 1 {
            return ActionOutcome::Ignored;
        }
        // Don't stroke `d` if there are already other initial consonants after `d` (e.g. `dr`).
        if self.letters.len() >= 2 && !self.letters[1].is_vowel() {
            return ActionOutcome::Ignored;
        }
        if self.letters[0].mark_locked {
            return ActionOutcome::Ignored;
        }

        if self.letters[0].stroked {
            // Double-key undo: `ddd` -> `dd`, `d99` -> `d9`
            self.letters[0].stroked = false;
            self.letters[0].mark_locked = true;
            let mut literal = Letter::plain(ch);
            literal.mark_locked = true;
            self.letters.push(literal);
            ActionOutcome::Undone
        } else {
            self.letters[0].stroked = true;
            ActionOutcome::Applied
        }
    }

    fn apply_tone(&mut self, tone: Tone, ch: char, cfg: &AppConfig) -> ActionOutcome {
        let Some(parsed) = self.parse_structure() else {
            return ActionOutcome::Ignored;
        };
        if !parsed.valid_structure || parsed.v_start == parsed.v_end {
            // No vowel yet (e.g. initial consonant only, or bare `qu` without following vowel),
            // or already structurally invalid (`C1+V+C2+V`).
            return ActionOutcome::Ignored;
        }

        // Enforce `free_tone = false`: tone key only right after the vowel cluster (no final consonant yet).
        if !cfg.free_tone && parsed.v_end < self.letters.len() {
            return ActionOutcome::Ignored;
        }

        // If double-key undo of same tone: remove tone and append literal trigger char.
        if self.tone == tone {
            self.tone = Tone::None;
            self.tone_changes = 0;
            let mut literal = Letter::plain(ch);
            literal.mark_locked = true;
            self.letters.push(literal);
            return ActionOutcome::Undone;
        }

        // When spell_check is enabled, check checked-syllable tone constraint (`c, ch, p, t`
        // can ONLY take Acute or Dot, never Grave/Hook/Tilde).
        if cfg.spell_check && parsed.v_end < self.letters.len() {
            let final_str = self.slice_lower(parsed.v_end, self.letters.len());
            if matches!(final_str.as_str(), "c" | "ch" | "p" | "t")
                && !matches!(tone, Tone::Acute | Tone::Dot)
            {
                return ActionOutcome::Ignored;
            }
        }

        if self.tone != Tone::None {
            self.tone_changes = self.tone_changes.saturating_add(1);
        }
        self.tone = tone;
        ActionOutcome::Applied
    }

    fn apply_remove_tone(&mut self) -> ActionOutcome {
        if self.tone != Tone::None {
            self.tone = Tone::None;
            self.tone_changes = 0;
            ActionOutcome::Applied
        } else {
            ActionOutcome::Ignored
        }
    }

    fn apply_circumflex(
        &mut self,
        specific: Option<char>,
        ch: char,
        cfg: &AppConfig,
    ) -> ActionOutcome {
        let Some(parsed) = self.parse_structure() else {
            return ActionOutcome::Ignored;
        };
        if !parsed.valid_structure || parsed.v_start == parsed.v_end {
            return ActionOutcome::Ignored;
        }
        // When `free_tone = false`, require no final consonant yet.
        if !cfg.free_tone && parsed.v_end < self.letters.len() {
            return ActionOutcome::Ignored;
        }

        // Find target vowel in `v_start..v_end` (preferring rightmost match so e.g. `iê`, `uô`, `oê` pick `e`/`o`).
        let mut target_idx = None;
        for i in (parsed.v_start..parsed.v_end).rev() {
            let l = &self.letters[i];
            if l.mark_locked {
                continue;
            }
            let matches_base = match specific {
                Some(b) => l.base == b,
                None => matches!(l.base, 'a' | 'e' | 'o'),
            };
            if matches_base {
                target_idx = Some(i);
                break;
            }
        }

        let Some(idx) = target_idx else {
            return ActionOutcome::Ignored;
        };

        // When `free_tone = false` and Telex specific vowel (`aa/ee/oo`), require the vowel to be
        // the last letter (adjacent). For VNI `6` / VIQR `^`, any vowel in the open cluster works.
        if !cfg.free_tone && specific.is_some() && idx + 1 != self.letters.len() {
            return ActionOutcome::Ignored;
        }

        if self.letters[idx].mark == VowelMark::Circumflex {
            // Double-key undo: `aaa` -> `aa`, `a66` -> `a6`, `a^^` -> `a^`
            self.letters[idx].mark = VowelMark::None;
            self.letters[idx].mark_locked = true;
            let mut literal = Letter::plain(ch);
            literal.mark_locked = true;
            self.letters.push(literal);
            ActionOutcome::Undone
        } else {
            self.letters[idx].mark = VowelMark::Circumflex;
            ActionOutcome::Applied
        }
    }

    fn apply_breve(&mut self, ch: char, cfg: &AppConfig) -> ActionOutcome {
        let Some(parsed) = self.parse_structure() else {
            return ActionOutcome::Ignored;
        };
        if !parsed.valid_structure || parsed.v_start == parsed.v_end {
            return ActionOutcome::Ignored;
        }
        if !cfg.free_tone && parsed.v_end < self.letters.len() {
            return ActionOutcome::Ignored;
        }

        let mut target_idx = None;
        for i in (parsed.v_start..parsed.v_end).rev() {
            if self.letters[i].base == 'a' && !self.letters[i].mark_locked {
                target_idx = Some(i);
                break;
            }
        }
        let Some(idx) = target_idx else {
            return ActionOutcome::Ignored;
        };

        if self.letters[idx].mark == VowelMark::Breve {
            self.letters[idx].mark = VowelMark::None;
            self.letters[idx].mark_locked = true;
            let mut literal = Letter::plain(ch);
            literal.mark_locked = true;
            self.letters.push(literal);
            ActionOutcome::Undone
        } else {
            self.letters[idx].mark = VowelMark::Breve;
            ActionOutcome::Applied
        }
    }

    fn apply_horn(&mut self, ch: char, cfg: &AppConfig) -> ActionOutcome {
        self.apply_horn_internal(ch, cfg, false)
    }

    fn apply_horn_or_breve(&mut self, ch: char, cfg: &AppConfig) -> ActionOutcome {
        self.apply_horn_internal(ch, cfg, true)
    }

    fn apply_horn_internal(&mut self, ch: char, cfg: &AppConfig, allow_breve: bool) -> ActionOutcome {
        let Some(parsed) = self.parse_structure() else {
            return ActionOutcome::Ignored;
        };
        if !parsed.valid_structure || parsed.v_start == parsed.v_end {
            return ActionOutcome::Ignored;
        }
        if !cfg.free_tone && parsed.v_end < self.letters.len() {
            return ActionOutcome::Ignored;
        }

        let vs = parsed.v_start;
        let ve = parsed.v_end;
        let v_bases = self.slice_lower(vs, ve);

        // Case 1: `uo` / `uoi` / `uou` -> `ươ` (double-horn!) or undo `ươ` -> `uo` + `ch`.
        if v_bases.starts_with("uo") && !self.letters[vs].mark_locked && !self.letters[vs + 1].mark_locked {
            let u_horn = self.letters[vs].mark == VowelMark::Horn;
            let o_horn = self.letters[vs + 1].mark == VowelMark::Horn;
            if u_horn && o_horn {
                self.letters[vs].mark = VowelMark::None;
                self.letters[vs + 1].mark = VowelMark::None;
                self.letters[vs].mark_locked = true;
                self.letters[vs + 1].mark_locked = true;
                let mut literal = Letter::plain(ch);
                literal.mark_locked = true;
                self.letters.push(literal);
                return ActionOutcome::Undone;
            } else {
                self.letters[vs].mark = VowelMark::Horn;
                self.letters[vs + 1].mark = VowelMark::Horn;
                return ActionOutcome::Applied;
            }
        }

        // Case 2: `oa` with breve allowed (`hoặc`, `xoắn`, `ngoặt`) -> `oă` (NOT `ơa`!).
        if allow_breve && v_bases == "oa" && !self.letters[vs + 1].mark_locked {
            if self.letters[vs + 1].mark == VowelMark::Breve {
                self.letters[vs + 1].mark = VowelMark::None;
                self.letters[vs + 1].mark_locked = true;
                let mut literal = Letter::plain(ch);
                literal.mark_locked = true;
                self.letters.push(literal);
                return ActionOutcome::Undone;
            } else {
                self.letters[vs + 1].mark = VowelMark::Breve;
                return ActionOutcome::Applied;
            }
        }

        // Case 3: `ua` (`mưa`, `chưa`, `cửa`) -> `ưa` (NOT `uă`!).
        if v_bases == "ua" && !self.letters[vs].mark_locked {
            if self.letters[vs].mark == VowelMark::Horn {
                self.letters[vs].mark = VowelMark::None;
                self.letters[vs].mark_locked = true;
                let mut literal = Letter::plain(ch);
                literal.mark_locked = true;
                self.letters.push(literal);
                return ActionOutcome::Undone;
            } else {
                self.letters[vs].mark = VowelMark::Horn;
                return ActionOutcome::Applied;
            }
        }

        // Case 4: `uu` (`lưu`, `cứu`, `hữu`) -> `ưu` (first `u` gets horn, NOT second!).
        if v_bases == "uu" && !self.letters[vs].mark_locked {
            if self.letters[vs].mark == VowelMark::Horn {
                self.letters[vs].mark = VowelMark::None;
                self.letters[vs].mark_locked = true;
                let mut literal = Letter::plain(ch);
                literal.mark_locked = true;
                self.letters.push(literal);
                return ActionOutcome::Undone;
            } else {
                self.letters[vs].mark = VowelMark::Horn;
                return ActionOutcome::Applied;
            }
        }

        // Case 5: Single/general target inside vowel cluster:
        // Check for `o` or `u` first (Horn), or `a` (Breve if allowed).
        let mut target_idx = None;
        for i in (vs..ve).rev() {
            let l = &self.letters[i];
            if l.mark_locked {
                continue;
            }
            if matches!(l.base, 'o' | 'u') || (allow_breve && l.base == 'a') {
                // Skip if this letter is a standalone shortcut `w`->`ư` and user typed `w` again
                // so `StandaloneWToU` can undo `ư` -> `w` instead of `ư` -> `uw`!
                if let Some(orig) = l.shortcut_origin {
                    if orig.to_ascii_lowercase() == ch.to_ascii_lowercase() {
                        return ActionOutcome::Ignored;
                    }
                }
                target_idx = Some(i);
                break;
            }
        }

        let Some(idx) = target_idx else {
            return ActionOutcome::Ignored;
        };

        let desired = if self.letters[idx].base == 'a' {
            VowelMark::Breve
        } else {
            VowelMark::Horn
        };

        if self.letters[idx].mark == desired {
            self.letters[idx].mark = VowelMark::None;
            self.letters[idx].mark_locked = true;
            let mut literal = Letter::plain(ch);
            literal.mark_locked = true;
            self.letters.push(literal);
            ActionOutcome::Undone
        } else {
            self.letters[idx].mark = desired;
            ActionOutcome::Applied
        }
    }

    /// Parses `[initial] + [vowels] + [final]` taking `qu` and `gi` special rules into account.
    fn parse_structure(&self) -> Option<ParsedSyllable> {
        let n = self.letters.len();
        if n == 0 {
            return None;
        }

        // Find first vowel index
        let mut v_start = 0;
        while v_start < n && !self.letters[v_start].is_vowel() {
            v_start += 1;
        }

        if v_start == n {
            // Consonants only so far
            return Some(ParsedSyllable {
                v_start: n,
                v_end: n,
                valid_structure: true,
            });
        }

        // Special initial `qu`: if starts with `q` + `u`, `u` belongs to the initial consonant `qu`.
        if v_start == 1
            && self.letters[0].base == 'q'
            && self.letters[1].base == 'u'
            && self.letters[1].mark == VowelMark::None
        {
            v_start = 2;
        }
        // Special initial `gi`: if starts with `g` + `i` followed by another vowel (`gia`, `gió`, `giết`, `giường`),
        // `gi` is the initial consonant; if NO vowel follows (`gì`, `gìn`), `i` IS the vowel!
        else if v_start == 1
            && self.letters[0].base == 'g'
            && self.letters[1].base == 'i'
            && n > 2
            && self.letters[2].is_vowel()
        {
            v_start = 2;
        }

        let mut v_end = v_start;
        while v_end < n && self.letters[v_end].is_vowel() {
            v_end += 1;
        }

        // After `v_end`, any further vowel means C1 + V + C2 + V (invalid Vietnamese structure!)
        let mut valid_structure = true;
        for i in v_end..n {
            if self.letters[i].is_vowel() {
                valid_structure = false;
                break;
            }
        }

        Some(ParsedSyllable {
            v_start,
            v_end,
            valid_structure,
        })
    }

    /// Determines which vowel index carries the tone according to modern/traditional Vietnamese rules.
    fn find_tone_index(&self, modern_tone: bool) -> Option<usize> {
        let parsed = self.parse_structure()?;
        let vs = parsed.v_start;
        let ve = parsed.v_end;
        let v_len = ve.saturating_sub(vs);
        if v_len == 0 {
            return None;
        }
        if v_len == 1 {
            return Some(vs);
        }

        // Rule 1: If `ươ` is present, tone ALWAYS goes on `ơ`.
        for i in vs..ve {
            if self.letters[i].base == 'o' && self.letters[i].mark == VowelMark::Horn {
                return Some(i);
            }
        }

        // Rule 2: If any vowel has a diacritic mark (â, ă, ê, ô, ơ, ư), tone goes on it.
        for i in vs..ve {
            if self.letters[i].mark != VowelMark::None {
                return Some(i);
            }
        }

        // Rule 3: 3 unmarked vowels (triphthongs: oai, oay, oeo, uya, uyu, etc.) -> middle vowel.
        if v_len >= 3 {
            return Some(vs + 1);
        }

        // Rule 4: 2 unmarked vowels (diphthongs).
        let has_final = ve < self.letters.len();
        if has_final {
            // Closed syllable (toán, hoàng, loét, huýt, huỳnh...) -> 2nd vowel.
            return Some(vs + 1);
        }

        // Open 2-vowel syllable: check modern vs traditional pairs (`oa`, `oe`, `uy`).
        let b0 = self.letters[vs].base;
        let b1 = self.letters[vs + 1].base;
        if matches!((b0, b1), ('o', 'a') | ('o', 'e') | ('u', 'y')) {
            if modern_tone {
                Some(vs + 1) // oà, oé, uý, Hoà, Thuý
            } else {
                Some(vs) // òa, óe, úy, Hòa, Thúy
            }
        } else {
            // All other open diphthongs (ai, ao, au, ay, eo, ia, iu, oi, ua, ui) -> 1st vowel.
            Some(vs)
        }
    }

    fn slice_lower(&self, start: usize, end: usize) -> String {
        self.letters[start..end].iter().map(|l| l.base).collect()
    }

    fn is_initial_valid(&self, allow_fjwz: bool) -> bool {
        let Some(parsed) = self.parse_structure() else {
            return true;
        };
        let init_end = parsed.v_start;
        if init_end == 0 {
            return true;
        }
        // `đ` only valid as lone initial `đ`
        if self.letters[0..init_end].iter().any(|l| l.stroked) {
            return init_end == 1 && self.letters[0].base == 'd' && self.letters[0].stroked;
        }
        let init = self.slice_lower(0, init_end);
        is_valid_initial_str(&init, allow_fjwz)
    }

    /// Runs smart Vietnamese spelling check; if the current syllable cannot be a valid
    /// Vietnamese word (or valid prefix of one), automatically restores the raw ASCII letters.
    fn check_validity_or_restore(&mut self, cfg: &AppConfig) {
        if self.tone_changes < 2 && self.is_valid_vietnamese_prefix(cfg.allow_fjwz) {
            return;
        }
        // Restore raw ASCII letters and bypass further Vietnamese transforms for this word!
        self.letters = self.raw.iter().map(|&c| Letter::plain(c)).collect();
        self.tone = Tone::None;
        self.tone_changes = 0;
        self.bypassed = true;
    }

    /// Checks whether the current syllable is a valid Vietnamese syllable OR a valid typing prefix.
    pub fn is_valid_vietnamese_prefix(&self, allow_fjwz: bool) -> bool {
        if self.letters.is_empty() {
            return true;
        }
        // Any non-ASCII-alphabetic literal inside a word breaks Vietnamese validity
        if self.letters.iter().any(|l| !l.base.is_ascii_alphabetic()) {
            return false;
        }

        let Some(parsed) = self.parse_structure() else {
            return true;
        };
        if !parsed.valid_structure {
            return false;
        }

        // 1. Check initial consonant
        if !self.is_initial_valid(allow_fjwz) {
            return false;
        }

        let vs = parsed.v_start;
        let ve = parsed.v_end;

        // Consonants only so far (including bare `qu`)
        if vs == ve {
            return true;
        }

        let init = self.slice_lower(0, vs);
        let has_final = ve < self.letters.len();
        let final_str = if has_final {
            // `đ` cannot appear in final consonant
            if self.letters[ve..].iter().any(|l| l.stroked) {
                return false;
            }
            self.slice_lower(ve, self.letters.len())
        } else {
            String::new()
        };

        // 2. Check initial + first vowel orthography rules
        let v0 = self.letters[vs];
        match init.as_str() {
            "q" => return false, // `q` must be followed by `u` (parsed as `qu`)
            "c" => {
                // `c` never precedes `e, ê, i, y` (Vietnamese uses `k`)
                if matches!(v0.base, 'e' | 'i' | 'y') {
                    return false;
                }
            }
            "k" => {
                // `k` precedes `e, ê, i, y`
                if !matches!(v0.base, 'e' | 'i' | 'y') {
                    return false;
                }
            }
            "g" => {
                // `g` (when not `gi` or `gh`) never precedes `e, ê`
                if v0.base == 'e' {
                    return false;
                }
            }
            "gh" | "ngh" => {
                // `gh`, `ngh` only precede `e, ê, i`
                if !matches!(v0.base, 'e' | 'i') {
                    return false;
                }
            }
            "ng" => {
                // `ng` never precedes `e, ê, i` (uses `ngh`)
                if matches!(v0.base, 'e' | 'i') {
                    return false;
                }
            }
            "gi" => {
                // `gi` initial cannot precede `i` or `y` (e.g. `gii`, `giy`)
                if matches!(v0.base, 'i' | 'y') {
                    return false;
                }
            }
            "qu" => {
                // `qu` cannot precede `u`, `ư`, `iê` (uses `yê`: quyết, quyền)
                if v0.base == 'u' {
                    return false;
                }
                if v0.base == 'i' && ve - vs >= 2 && self.letters[vs + 1].base == 'e' {
                    return false;
                }
            }
            _ => {}
        }

        // 3. Check final consonant validity
        if has_final && !is_valid_final_str(&final_str) {
            return false;
        }

        // 4. Checked-syllable tone rule: `c, ch, p, t` can ONLY carry None (while typing), Acute, or Dot!
        if has_final
            && matches!(final_str.as_str(), "c" | "ch" | "p" | "t")
            && !matches!(self.tone, Tone::None | Tone::Acute | Tone::Dot)
        {
            return false;
        }

        // 5. Check vowel cluster validity (open vs closed compatibility)
        let v_key = self.vowel_cluster_key(vs, ve);
        if !is_valid_vowel_cluster(&v_key, has_final) {
            return false;
        }

        // 6. Complete Vietnamese rhyme + coda phonotactic compatibility table
        if has_final && !is_valid_rhyme_coda(&v_key, &final_str, &init) {
            return false;
        }

        true
    }

    fn vowel_cluster_key(&self, vs: usize, ve: usize) -> String {
        let mut s = String::with_capacity((ve - vs) * 2);
        for l in &self.letters[vs..ve] {
            s.push(compose_vowel_nfc(l.base, l.mark, Tone::None, false));
        }
        s
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionOutcome {
    Applied,
    Undone,
    Ignored,
}

fn is_valid_initial_str(s: &str, allow_fjwz: bool) -> bool {
    if matches!(
        s,
        "" | "b"
            | "c"
            | "ch"
            | "d"
            | "g"
            | "gh"
            | "gi"
            | "h"
            | "k"
            | "kh"
            | "l"
            | "m"
            | "n"
            | "ng"
            | "ngh"
            | "nh"
            | "p"
            | "ph"
            | "q"
            | "qu"
            | "r"
            | "s"
            | "t"
            | "th"
            | "tr"
            | "v"
            | "x"
    ) {
        return true;
    }
    if allow_fjwz && matches!(s, "f" | "j" | "w" | "z") {
        return true;
    }
    false
}

fn is_valid_final_str(s: &str) -> bool {
    matches!(s, "c" | "ch" | "m" | "n" | "ng" | "nh" | "p" | "t")
}

/// Validates EVKey-grade `(vowel_cluster, final_consonant)` compatibility in Vietnamese,
/// keeping valid typing prefixes (`c` for `ch`, `n` for `ng`/`nh`) intact while composing.
fn is_valid_rhyme_coda(v: &str, f: &str, init: &str) -> bool {
    match v {
        // Bare `y` only takes finals after `qu` (`quýt`, `quỳnh`, `quých`)
        "y" => init == "qu" && matches!(f, "c" | "ch" | "n" | "nh" | "p" | "t"),
        // `i` NEVER takes final `ng` (`sing`, `ring`, `king`, `ping`, `wing` are English!)
        "i" => matches!(f, "c" | "ch" | "m" | "n" | "nh" | "p" | "t"),
        // `a` and `oa` take all 8 Vietnamese finals
        "a" | "oa" => true,
        // `e` (including typing prefix for `ê`) takes all 8 (`xẻng`, `lệnh`, `mệt`, `đẹp`, `kem`, `tên`)
        "e" => true,
        // `ê` takes `c/ch/m/n/nh/p/t` (not bare `ng`; `iêng` has `v == "iê"`)
        "ê" => matches!(f, "c" | "ch" | "m" | "n" | "nh" | "p" | "t"),
        // `ă`, `â`, `o`, `ô`, `u`, `iê`/`ie`, `yê`/`ye`, `uô`/`uo`, `ươ`/`ưo`, `oă` never take `ch`/`nh`
        "ă" | "â" | "o" | "ô" | "u" | "iê" | "ie" | "yê" | "ye" | "uô" | "uo" | "ươ" | "ưo"
        | "oă" => matches!(f, "c" | "m" | "n" | "ng" | "p" | "t"),
        // `ơ` takes `c/m/n/p/t` (never `ch/ng/nh`)
        "ơ" => matches!(f, "c" | "m" | "n" | "p" | "t"),
        // `ư` takes `c/m/n/ng/t` (never `ch/nh/p`)
        "ư" => matches!(f, "c" | "m" | "n" | "ng" | "t"),
        // `uâ` takes `n/ng/t` (`xuân`, `tuần`, `khuâng`, `luật`)
        "uâ" => matches!(f, "n" | "ng" | "t"),
        // `oe` takes `n/t` (`hoen`, `loét`, `khoét`, `ngoẹt`)
        "oe" => matches!(f, "n" | "t"),
        // `oo` takes `c/ng` (`boong`, `xoong`, `moóc`, plus `n` typing prefix for `ng`)
        "oo" => matches!(f, "c" | "n" | "ng"),
        // `uy` takes `ch/n/nh/p/t` (`huých`, `huynh`, `huỳnh`, `tuýp`, `buýt`, `suýt`, plus `c` prefix for `ch`)
        "uy" => matches!(f, "c" | "ch" | "n" | "nh" | "p" | "t"),
        // `uê`/`ue` takes `ch/n/nh` (`tuếch`, `huênh`, `xuềnh`, plus `c` prefix for `ch`)
        "uê" | "ue" => matches!(f, "c" | "ch" | "n" | "nh"),
        // `uyê`/`uye` takes `n/t` (`nguyễn`, `quyền`, `thuyền`, `quyết`, `tuyết`, `duyệt`)
        "uyê" | "uye" => matches!(f, "n" | "t"),
        _ => false,
    }
}

fn is_valid_vowel_cluster(v: &str, has_final: bool) -> bool {
    // 1-vowel clusters: all 12 are valid both open (or as prefix) and closed
    if matches!(
        v,
        "a" | "ă" | "â" | "e" | "ê" | "i" | "o" | "ô" | "ơ" | "u" | "ư" | "y"
    ) {
        return true;
    }

    // Closed-capable vowel clusters (valid both while open/typing AND with a final consonant)
    if matches!(
        v,
        "iê" | "ie"
            | "oa"
            | "oă"
            | "oe"
            | "oo"
            | "uâ"
            | "uê"
            | "ue"
            | "uô"
            | "uo"
            | "ươ"
            | "ưo"
            | "uy"
            | "uyê"
            | "uye"
            | "yê"
            | "ye"
    ) {
        return true;
    }

    // Open-only diphthongs and triphthongs: NEVER valid with a final consonant!
    // (Catches `window` -> `ưin`, `with` -> `ưit`, `main` -> `ain`, `join` -> `oin`, `quit` -> `uit`, etc.)
    if !has_final
        && matches!(
            v,
            "ai" | "ao"
                | "au"
                | "ay"
                | "âu"
                | "ây"
                | "eo"
                | "êu"
                | "ia"
                | "iu"
                | "oi"
                | "ôi"
                | "ơi"
                | "ua"
                | "ui"
                | "uơ"
                | "ưa"
                | "ưi"
                | "ưu"
                | "uu"
                | "iêu"
                | "ieu"
                | "yêu"
                | "yeu"
                | "oai"
                | "oay"
                | "oeo"
                | "uây"
                | "uay"
                | "uôi"
                | "uoi"
                | "ươi"
                | "ưoi"
                | "ươu"
                | "ưou"
                | "uou"
                | "uya"
                | "uyu"
        )
    {
        return true;
    }

    false
}
