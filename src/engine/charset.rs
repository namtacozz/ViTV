use crate::config::Charset;
use crate::engine::syllable::{Tone, VowelMark};

/// Counts UTF-16 code units, matching Windows `SendInput` / `VK_BACK` character steps.
#[inline]
pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Composes a single Vietnamese vowel into canonical Unicode NFC.
pub fn compose_vowel_nfc(base: char, mark: VowelMark, tone: Tone, upper: bool) -> char {
    let base_idx = match base.to_ascii_lowercase() {
        'a' => match mark {
            VowelMark::None => 0,
            VowelMark::Breve => 1,
            VowelMark::Circumflex => 2,
            VowelMark::Horn => 0,
        },
        'e' => match mark {
            VowelMark::Circumflex => 4,
            _ => 3,
        },
        'i' => 5,
        'o' => match mark {
            VowelMark::None | VowelMark::Breve => 6,
            VowelMark::Circumflex => 7,
            VowelMark::Horn => 8,
        },
        'u' => match mark {
            VowelMark::Horn => 10,
            _ => 9,
        },
        'y' => 11,
        other => {
            return if upper {
                other.to_ascii_uppercase()
            } else {
                other.to_ascii_lowercase()
            };
        }
    };

    let tone_idx = match tone {
        Tone::None => 0,
        Tone::Acute => 1,
        Tone::Grave => 2,
        Tone::Hook => 3,
        Tone::Tilde => 4,
        Tone::Dot => 5,
    };

    const LOWER: [[char; 6]; 12] = [
        ['a', 'á', 'à', 'ả', 'ã', 'ạ'],
        ['ă', 'ắ', 'ằ', 'ẳ', 'ẵ', 'ặ'],
        ['â', 'ấ', 'ầ', 'ẩ', 'ẫ', 'ậ'],
        ['e', 'é', 'è', 'ẻ', 'ẽ', 'ẹ'],
        ['ê', 'ế', 'ề', 'ể', 'ễ', 'ệ'],
        ['i', 'í', 'ì', 'ỉ', 'ĩ', 'ị'],
        ['o', 'ó', 'ò', 'ỏ', 'õ', 'ọ'],
        ['ô', 'ố', 'ồ', 'ổ', 'ỗ', 'ộ'],
        ['ơ', 'ớ', 'ờ', 'ở', 'ỡ', 'ợ'],
        ['u', 'ú', 'ù', 'ủ', 'ũ', 'ụ'],
        ['ư', 'ứ', 'ừ', 'ử', 'ữ', 'ự'],
        ['y', 'ý', 'ỳ', 'ỷ', 'ỹ', 'ỵ'],
    ];

    const UPPER: [[char; 6]; 12] = [
        ['A', 'Á', 'À', 'Ả', 'Ã', 'Ạ'],
        ['Ă', 'Ắ', 'Ằ', 'Ẳ', 'Ẵ', 'Ặ'],
        ['Â', 'Ấ', 'Ầ', 'Ẩ', 'Ẫ', 'Ậ'],
        ['E', 'É', 'È', 'Ẻ', 'Ẽ', 'Ẹ'],
        ['Ê', 'Ế', 'Ề', 'Ể', 'Ễ', 'Ệ'],
        ['I', 'Í', 'Ì', 'Ỉ', 'Ĩ', 'Ị'],
        ['O', 'Ó', 'Ò', 'Ỏ', 'Õ', 'Ọ'],
        ['Ô', 'Ố', 'Ồ', 'Ổ', 'Ỗ', 'Ộ'],
        ['Ơ', 'Ớ', 'Ờ', 'Ở', 'Ỡ', 'Ợ'],
        ['U', 'Ú', 'Ù', 'Ủ', 'Ũ', 'Ụ'],
        ['Ư', 'Ứ', 'Ừ', 'Ử', 'Ữ', 'Ự'],
        ['Y', 'Ý', 'Ỳ', 'Ỷ', 'Ỹ', 'Ỵ'],
    ];

    if upper {
        UPPER[base_idx][tone_idx]
    } else {
        LOWER[base_idx][tone_idx]
    }
}

/// Decomposes a canonical Unicode NFC Vietnamese vowel into `(base_lowercase, mark, tone, upper)`.
pub fn decompose_vowel_nfc(ch: char) -> Option<(char, VowelMark, Tone, bool)> {
    const BASES: [(char, VowelMark); 12] = [
        ('a', VowelMark::None),
        ('a', VowelMark::Breve),
        ('a', VowelMark::Circumflex),
        ('e', VowelMark::None),
        ('e', VowelMark::Circumflex),
        ('i', VowelMark::None),
        ('o', VowelMark::None),
        ('o', VowelMark::Circumflex),
        ('o', VowelMark::Horn),
        ('u', VowelMark::None),
        ('u', VowelMark::Horn),
        ('y', VowelMark::None),
    ];
    const TONES: [Tone; 6] = [
        Tone::None,
        Tone::Acute,
        Tone::Grave,
        Tone::Hook,
        Tone::Tilde,
        Tone::Dot,
    ];

    for &(base, mark) in &BASES {
        for &tone in &TONES {
            if compose_vowel_nfc(base, mark, tone, false) == ch {
                return Some((base, mark, tone, false));
            }
            if compose_vowel_nfc(base, mark, tone, true) == ch {
                return Some((base, mark, tone, true));
            }
        }
    }
    None
}

/// Converts a canonical Unicode NFC Vietnamese string into the target `Charset`.
pub fn encode_str(nfc: &str, charset: Charset) -> String {
    match charset {
        Charset::Unicode => nfc.to_string(),
        Charset::UnicodeComposite => {
            let mut out = String::with_capacity(nfc.len() * 2);
            for ch in nfc.chars() {
                encode_char_nfd(ch, &mut out);
            }
            out
        }
        Charset::VniWindows => {
            let mut out = String::with_capacity(nfc.len() * 2);
            for ch in nfc.chars() {
                encode_char_vni_windows(ch, &mut out);
            }
            out
        }
        Charset::Tcvn3 => {
            let mut out = String::with_capacity(nfc.len());
            for ch in nfc.chars() {
                out.push(encode_char_tcvn3(ch));
            }
            out
        }
        Charset::Viqr => {
            let mut out = String::with_capacity(nfc.len() * 2);
            for ch in nfc.chars() {
                encode_char_viqr(ch, &mut out);
            }
            out
        }
    }
}

fn encode_char_nfd(ch: char, out: &mut String) {
    if ch == 'đ' || ch == 'Đ' {
        // U+0111 / U+0110 do not decompose in Unicode NFD.
        out.push(ch);
        return;
    }
    let Some((base, mark, tone, upper)) = decompose_vowel_nfc(ch) else {
        out.push(ch);
        return;
    };

    out.push(if upper {
        base.to_ascii_uppercase()
    } else {
        base
    });

    // Canonical Unicode NFD ordering by Combining Class (ccc):
    // horn (U+031B): ccc 216
    // dot below (U+0323): ccc 220
    // circumflex (U+0302) / breve (U+0306): ccc 230
    // acute / grave / hook / tilde: ccc 230 (after base diacritic)
    if mark == VowelMark::Horn {
        out.push('\u{031B}');
    }
    if tone == Tone::Dot {
        out.push('\u{0323}');
    }
    match mark {
        VowelMark::Circumflex => out.push('\u{0302}'),
        VowelMark::Breve => out.push('\u{0306}'),
        VowelMark::None | VowelMark::Horn => {}
    }
    match tone {
        Tone::Acute => out.push('\u{0301}'),
        Tone::Grave => out.push('\u{0300}'),
        Tone::Hook => out.push('\u{0309}'),
        Tone::Tilde => out.push('\u{0303}'),
        Tone::None | Tone::Dot => {}
    }
}

fn encode_char_vni_windows(ch: char, out: &mut String) {
    match ch {
        'đ' => {
            out.push('\u{00F1}');
            return;
        }
        'Đ' => {
            out.push('\u{00D1}');
            return;
        }
        _ => {}
    }

    let Some((base, mark, tone, upper)) = decompose_vowel_nfc(ch) else {
        out.push(ch);
        return;
    };

    if mark == VowelMark::None && tone == Tone::None {
        out.push(ch);
        return;
    }

    // Special 1-char VNI-Windows mappings for `i` and `ỵ`/`Ỵ`
    if base == 'i' {
        let mapped = match (tone, upper) {
            (Tone::Acute, false) => '\u{00ED}',
            (Tone::Grave, false) => '\u{00EC}',
            (Tone::Hook, false) => '\u{00E6}',
            (Tone::Tilde, false) => '\u{00F3}',
            (Tone::Dot, false) => '\u{00F2}',
            (Tone::Acute, true) => '\u{00CD}',
            (Tone::Grave, true) => '\u{00CC}',
            (Tone::Hook, true) => '\u{00C6}',
            (Tone::Tilde, true) => '\u{00D3}',
            (Tone::Dot, true) => '\u{00D2}',
            (Tone::None, _) => ch,
        };
        out.push(mapped);
        return;
    }

    if base == 'y' && tone == Tone::Dot {
        out.push(if upper { '\u{00CE}' } else { '\u{00EE}' });
        return;
    }

    // Base glyph for ơ/ư is a dedicated VNI codepoint, then optional plain tone suffix
    if mark == VowelMark::Horn {
        let base_glyph = match (base, upper) {
            ('o', false) => '\u{00F4}',
            ('o', true) => '\u{00D4}',
            ('u', false) => '\u{00F6}',
            ('u', true) => '\u{00D6}',
            _ => ch,
        };
        out.push(base_glyph);
        if let Some(tone_suffix) = vni_plain_tone(tone, upper) {
            out.push(tone_suffix);
        }
        return;
    }

    // Standard base ASCII letter + VNI diacritic/tone suffix
    out.push(if upper {
        base.to_ascii_uppercase()
    } else {
        base
    });

    let suffix = match mark {
        VowelMark::None => vni_plain_tone(tone, upper),
        VowelMark::Circumflex => Some(match (tone, upper) {
            (Tone::None, false) => '\u{00E2}',
            (Tone::Acute, false) => '\u{00E1}',
            (Tone::Grave, false) => '\u{00E0}',
            (Tone::Hook, false) => '\u{00E5}',
            (Tone::Tilde, false) => '\u{00E3}',
            (Tone::Dot, false) => '\u{00E4}',
            (Tone::None, true) => '\u{00C2}',
            (Tone::Acute, true) => '\u{00C1}',
            (Tone::Grave, true) => '\u{00C0}',
            (Tone::Hook, true) => '\u{00C5}',
            (Tone::Tilde, true) => '\u{00C3}',
            (Tone::Dot, true) => '\u{00C4}',
        }),
        VowelMark::Breve => Some(match (tone, upper) {
            (Tone::None, false) => '\u{00EA}',
            (Tone::Acute, false) => '\u{00E9}',
            (Tone::Grave, false) => '\u{00E8}',
            (Tone::Hook, false) => '\u{00FA}',
            (Tone::Tilde, false) => '\u{00FC}',
            (Tone::Dot, false) => '\u{00EB}',
            (Tone::None, true) => '\u{00CA}',
            (Tone::Acute, true) => '\u{00C9}',
            (Tone::Grave, true) => '\u{00C8}',
            (Tone::Hook, true) => '\u{00DA}',
            (Tone::Tilde, true) => '\u{00DC}',
            (Tone::Dot, true) => '\u{00CB}',
        }),
        VowelMark::Horn => unreachable!(),
    };

    if let Some(s) = suffix {
        out.push(s);
    }
}

fn vni_plain_tone(tone: Tone, upper: bool) -> Option<char> {
    match (tone, upper) {
        (Tone::None, _) => None,
        (Tone::Acute, false) => Some('\u{00F9}'),
        (Tone::Grave, false) => Some('\u{00F8}'),
        (Tone::Hook, false) => Some('\u{00FB}'),
        (Tone::Tilde, false) => Some('\u{00F5}'),
        (Tone::Dot, false) => Some('\u{00EF}'),
        (Tone::Acute, true) => Some('\u{00D9}'),
        (Tone::Grave, true) => Some('\u{00D8}'),
        (Tone::Hook, true) => Some('\u{00DB}'),
        (Tone::Tilde, true) => Some('\u{00D5}'),
        (Tone::Dot, true) => Some('\u{00CF}'),
    }
}

fn encode_char_tcvn3(ch: char) -> char {
    match ch {
        // Uppercase untoned diacritics (TCVN 5712:1993)
        'Ă' => '\u{00A1}',
        'Â' => '\u{00A2}',
        'Ê' => '\u{00A3}',
        'Ô' => '\u{00A4}',
        'Ơ' => '\u{00A5}',
        'Ư' => '\u{00A6}',
        'Đ' => '\u{00A7}',
        // Lowercase untoned diacritics
        'ă' => '\u{00A8}',
        'â' => '\u{00A9}',
        'ê' => '\u{00AA}',
        'ô' => '\u{00AB}',
        'ơ' => '\u{00AC}',
        'ư' => '\u{00AD}',
        'đ' => '\u{00AE}',
        // Toned vowels (TCVN3 shares single-byte codepoints for toned upper/lower)
        'à' | 'À' => '\u{00B5}',
        'ả' | 'Ả' => '\u{00B6}',
        'ã' | 'Ã' => '\u{00B7}',
        'á' | 'Á' => '\u{00B8}',
        'ạ' | 'Ạ' => '\u{00B9}',
        'ằ' | 'Ằ' => '\u{00BB}',
        'ẳ' | 'Ẳ' => '\u{00BC}',
        'ẵ' | 'Ẵ' => '\u{00BD}',
        'ắ' | 'Ắ' => '\u{00BE}',
        'ặ' | 'Ặ' => '\u{00C6}',
        'ầ' | 'Ầ' => '\u{00C7}',
        'ẩ' | 'Ẩ' => '\u{00C8}',
        'ẫ' | 'Ẫ' => '\u{00C9}',
        'ấ' | 'Ấ' => '\u{00CA}',
        'ậ' | 'Ậ' => '\u{00CB}',
        'è' | 'È' => '\u{00CC}',
        'ẻ' | 'Ẻ' => '\u{00CE}',
        'ẽ' | 'Ẽ' => '\u{00CF}',
        'é' | 'É' => '\u{00D0}',
        'ẹ' | 'Ẹ' => '\u{00D1}',
        'ề' | 'Ề' => '\u{00D2}',
        'ể' | 'Ể' => '\u{00D3}',
        'ễ' | 'Ễ' => '\u{00D4}',
        'ế' | 'Ế' => '\u{00D5}',
        'ệ' | 'Ệ' => '\u{00D6}',
        'ì' | 'Ì' => '\u{00D7}',
        'ỉ' | 'Ỉ' => '\u{00D8}',
        'ĩ' | 'Ĩ' => '\u{00DC}',
        'í' | 'Í' => '\u{00DD}',
        'ị' | 'Ị' => '\u{00DE}',
        'ò' | 'Ò' => '\u{00DF}',
        'ỏ' | 'Ỏ' => '\u{00E1}',
        'õ' | 'Õ' => '\u{00E2}',
        'ó' | 'Ó' => '\u{00E3}',
        'ọ' | 'Ọ' => '\u{00E4}',
        'ồ' | 'Ồ' => '\u{00E5}',
        'ổ' | 'Ổ' => '\u{00E6}',
        'ỗ' | 'Ỗ' => '\u{00E7}',
        'ố' | 'Ố' => '\u{00E8}',
        'ộ' | 'Ộ' => '\u{00E9}',
        'ờ' | 'Ờ' => '\u{00EA}',
        'ở' | 'Ở' => '\u{00EB}',
        'ỡ' | 'Ỡ' => '\u{00EC}',
        'ớ' | 'Ớ' => '\u{00ED}',
        'ợ' | 'Ợ' => '\u{00EE}',
        'ù' | 'Ù' => '\u{00EF}',
        'ủ' | 'Ủ' => '\u{00F1}',
        'ũ' | 'Ũ' => '\u{00F2}',
        'ú' | 'Ú' => '\u{00F3}',
        'ụ' | 'Ụ' => '\u{00F4}',
        'ừ' | 'Ừ' => '\u{00F5}',
        'ử' | 'Ử' => '\u{00F6}',
        'ữ' | 'Ữ' => '\u{00F7}',
        'ứ' | 'Ứ' => '\u{00F8}',
        'ự' | 'Ự' => '\u{00F9}',
        'ỳ' | 'Ỳ' => '\u{00FA}',
        'ỷ' | 'Ỷ' => '\u{00FB}',
        'ỹ' | 'Ỹ' => '\u{00FC}',
        'ý' | 'Ý' => '\u{00FD}',
        'ỵ' | 'Ỵ' => '\u{00FE}',
        other => other,
    }
}

fn encode_char_viqr(ch: char, out: &mut String) {
    match ch {
        'đ' => {
            out.push_str("dd");
            return;
        }
        'Đ' => {
            out.push_str("DD");
            return;
        }
        _ => {}
    }

    let Some((base, mark, tone, upper)) = decompose_vowel_nfc(ch) else {
        out.push(ch);
        return;
    };

    out.push(if upper {
        base.to_ascii_uppercase()
    } else {
        base
    });

    match mark {
        VowelMark::Circumflex => out.push('^'),
        VowelMark::Breve => out.push('('),
        VowelMark::Horn => out.push('+'),
        VowelMark::None => {}
    }

    match tone {
        Tone::Acute => out.push('\''),
        Tone::Grave => out.push('`'),
        Tone::Hook => out.push('?'),
        Tone::Tilde => out.push('~'),
        Tone::Dot => out.push('.'),
        Tone::None => {}
    }
}
