use crate::config::{AppConfig, CustomMethodMap, InputMethod};
use crate::engine::syllable::Tone;

/// Candidate transformation actions triggered by a single keystroke under an input method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputAction {
    Tone(Tone),
    RemoveTone,
    /// `Some('a'|'e'|'o')` applies circumflex only to that vowel (Telex/Custom);
    /// `None` applies circumflex to whichever circumflex-capable vowel is present (VNI `6`, VIQR `^`).
    Circumflex(Option<char>),
    /// `a` -> `ă` (VNI `8`, VIQR `(`).
    Breve,
    /// `o` -> `ơ`, `u` -> `ư`, `uo` -> `ươ` (VNI `7`, VIQR `+`/`*`).
    Horn,
    /// `a` -> `ă`, `o` -> `ơ`, `u` -> `ư`, `uo` -> `ươ` (Telex `w`, Custom `horn_breve`).
    HornOrBreve,
    /// `d` -> `đ`.
    StrokeD,
    /// Full Telex `[` / `{` -> `ơ` / `Ơ`.
    StandaloneHornO,
    /// Full Telex `]` / `}` -> `ư` / `Ư`.
    StandaloneHornU,
    /// Full Telex standalone `w` / `W` -> `ư` / `Ư` (when `HornOrBreve` had no vowel target).
    StandaloneWToU,
    /// VIQR `\` escape prefix for the next character.
    ViqrEscape,
}

/// Returns ordered candidate actions for `ch` under the configured input method.
pub fn resolve_actions(ch: char, cfg: &AppConfig) -> Vec<InputAction> {
    let mut actions = Vec::with_capacity(3);
    match cfg.input_method {
        InputMethod::Telex => push_telex_actions(ch, true, &mut actions),
        InputMethod::TelexSimple | InputMethod::TelexSimple2 => {
            push_telex_actions(ch, false, &mut actions);
        }
        InputMethod::Vni => push_vni_actions(ch, &mut actions),
        InputMethod::TelexVni => {
            push_telex_actions(ch, true, &mut actions);
            push_vni_actions(ch, &mut actions);
        }
        InputMethod::Viqr => push_viqr_actions(ch, &mut actions),
        InputMethod::Custom => push_custom_actions(ch, &cfg.custom_method, &mut actions),
    }
    actions
}

/// Returns true if `ch` can participate in Vietnamese typing under `cfg` (either an ASCII letter
/// or an active modifier/shortcut key for the chosen input method).
pub fn is_word_key(ch: char, cfg: &AppConfig) -> bool {
    ch.is_ascii_alphabetic() || !resolve_actions(ch, cfg).is_empty()
}

fn push_telex_actions(ch: char, full_shortcuts: bool, out: &mut Vec<InputAction>) {
    match ch.to_ascii_lowercase() {
        's' => out.push(InputAction::Tone(Tone::Acute)),
        'f' => out.push(InputAction::Tone(Tone::Grave)),
        'r' => out.push(InputAction::Tone(Tone::Hook)),
        'x' => out.push(InputAction::Tone(Tone::Tilde)),
        'j' => out.push(InputAction::Tone(Tone::Dot)),
        'z' => out.push(InputAction::RemoveTone),
        'a' => out.push(InputAction::Circumflex(Some('a'))),
        'e' => out.push(InputAction::Circumflex(Some('e'))),
        'o' => out.push(InputAction::Circumflex(Some('o'))),
        'd' => out.push(InputAction::StrokeD),
        'w' => {
            out.push(InputAction::HornOrBreve);
            if full_shortcuts {
                out.push(InputAction::StandaloneWToU);
            }
        }
        '[' | '{' if full_shortcuts => out.push(InputAction::StandaloneHornO),
        ']' | '}' if full_shortcuts => out.push(InputAction::StandaloneHornU),
        _ => {}
    }
}

fn push_vni_actions(ch: char, out: &mut Vec<InputAction>) {
    match ch {
        '1' => out.push(InputAction::Tone(Tone::Acute)),
        '2' => out.push(InputAction::Tone(Tone::Grave)),
        '3' => out.push(InputAction::Tone(Tone::Hook)),
        '4' => out.push(InputAction::Tone(Tone::Tilde)),
        '5' => out.push(InputAction::Tone(Tone::Dot)),
        '0' => out.push(InputAction::RemoveTone),
        '6' => out.push(InputAction::Circumflex(None)),
        '7' => out.push(InputAction::Horn),
        '8' => out.push(InputAction::Breve),
        '9' => out.push(InputAction::StrokeD),
        _ => {}
    }
}

fn push_viqr_actions(ch: char, out: &mut Vec<InputAction>) {
    match ch {
        '\'' => out.push(InputAction::Tone(Tone::Acute)),
        '`' => out.push(InputAction::Tone(Tone::Grave)),
        '?' => out.push(InputAction::Tone(Tone::Hook)),
        '~' => out.push(InputAction::Tone(Tone::Tilde)),
        '.' => out.push(InputAction::Tone(Tone::Dot)),
        '^' => out.push(InputAction::Circumflex(None)),
        '+' | '*' => out.push(InputAction::Horn),
        '(' => out.push(InputAction::Breve),
        'd' | 'D' => out.push(InputAction::StrokeD),
        '\\' => out.push(InputAction::ViqrEscape),
        _ => {}
    }
}

fn matches_custom(ch: char, spec: &str) -> bool {
    let lower = ch.to_ascii_lowercase();
    spec.chars().any(|c| c.to_ascii_lowercase() == lower)
}

fn push_custom_actions(ch: char, map: &CustomMethodMap, out: &mut Vec<InputAction>) {
    if matches_custom(ch, &map.acute) {
        out.push(InputAction::Tone(Tone::Acute));
    }
    if matches_custom(ch, &map.grave) {
        out.push(InputAction::Tone(Tone::Grave));
    }
    if matches_custom(ch, &map.hook) {
        out.push(InputAction::Tone(Tone::Hook));
    }
    if matches_custom(ch, &map.tilde) {
        out.push(InputAction::Tone(Tone::Tilde));
    }
    if matches_custom(ch, &map.dot) {
        out.push(InputAction::Tone(Tone::Dot));
    }
    if matches_custom(ch, &map.remove_tone) {
        out.push(InputAction::RemoveTone);
    }
    if matches_custom(ch, &map.a_circumflex) {
        out.push(InputAction::Circumflex(Some('a')));
    }
    if matches_custom(ch, &map.e_circumflex) {
        out.push(InputAction::Circumflex(Some('e')));
    }
    if matches_custom(ch, &map.o_circumflex) {
        out.push(InputAction::Circumflex(Some('o')));
    }
    if matches_custom(ch, &map.d_stroke) {
        out.push(InputAction::StrokeD);
    }
    if matches_custom(ch, &map.horn_breve) {
        out.push(InputAction::HornOrBreve);
    }
}
