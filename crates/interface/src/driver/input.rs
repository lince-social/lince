//! Keys as the Stage's key path takes them: a keysym, the evdev code of its key, the modifiers
//! and the text the key types (a US layout, as the program's scripted runs use).

/// One key of a chord or of typed text.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub keysym: u32,
    /// The evdev code (`input-event-codes.h`).
    pub code: u32,
    /// The wire's modifier bits (`lince_wire::Mods`).
    pub mods: u32,
    /// What the key types, when it types.
    pub text: Option<Box<str>>,
}

/// The evdev codes of the letters a to z.
const LETTERS: [u32; 26] = [
    30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45,
    21, 44,
];

/// Keys by the names the shortcut editor writes: keysym and evdev code.
const NAMED: [(&str, u32, u32); 30] = [
    ("Tab", 0xff09, 15),
    ("Enter", 0xff0d, 28),
    ("Return", 0xff0d, 28),
    ("Escape", 0xff1b, 1),
    ("Space", 0x20, 57),
    ("Backspace", 0xff08, 14),
    ("Delete", 0xffff, 111),
    ("Insert", 0xff63, 110),
    ("Left", 0xff51, 105),
    ("Up", 0xff52, 103),
    ("Right", 0xff53, 106),
    ("Down", 0xff54, 108),
    ("Home", 0xff50, 102),
    ("End", 0xff57, 107),
    ("PageUp", 0xff55, 104),
    ("PageDown", 0xff56, 109),
    ("F1", 0xffbe, 59),
    ("F2", 0xffbf, 60),
    ("F3", 0xffc0, 61),
    ("F4", 0xffc1, 62),
    ("F5", 0xffc2, 63),
    ("F6", 0xffc3, 64),
    ("F7", 0xffc4, 65),
    ("F8", 0xffc5, 66),
    ("F9", 0xffc6, 67),
    ("F10", 0xffc7, 68),
    ("F11", 0xffc8, 87),
    ("F12", 0xffc9, 88),
    ("Minus", 0x2d, 12),
    ("Equal", 0x3d, 13),
];

/// The evdev code of a lowercase letter or a digit.
fn code_of(c: char) -> Option<u32> {
    match c {
        'a'..='z' => Some(LETTERS[c as usize - 'a' as usize]),
        '1'..='9' => Some(c as u32 - '1' as u32 + 2),
        '0' => Some(11),
        _ => None,
    }
}

/// A written chord (`Tab`, `Ctrl+Z`, `Shift+Tab`, `Mod+Space`): modifiers in any case, then a
/// key by its name, a letter or a digit. `Mod` is the logo key, as in the default bindings.
pub fn chord(text: &str) -> Result<Key, String> {
    let parts: Vec<&str> = text.split('+').map(str::trim).collect();
    let Some((key, modifiers)) = parts.split_last() else {
        return Err(format!("{text} names no key"));
    };
    let mut mods = 0;
    for m in modifiers {
        mods |= match m.to_ascii_lowercase().as_str() {
            "shift" => lince_wire::Mods::SHIFT,
            "ctrl" | "control" => lince_wire::Mods::CTRL,
            "alt" => lince_wire::Mods::ALT,
            "super" | "mod" | "meta" => lince_wire::Mods::SUPER,
            other => {
                return Err(format!(
                    "{other} is not a modifier: use Shift, Ctrl, Alt, Super or Mod"
                ));
            }
        };
    }
    let shift = mods & lince_wire::Mods::SHIFT != 0;
    let types = mods & !lince_wire::Mods::SHIFT == 0;
    if let Some((_, keysym, code)) = NAMED
        .iter()
        .find(|(name, _, _)| name.eq_ignore_ascii_case(key))
    {
        let keysym = if *keysym == 0xff09 && shift {
            0xfe20
        } else {
            *keysym
        };
        let text: Option<Box<str>> = match keysym {
            0x20 | 0x2d | 0x3d if types && !shift => {
                char::from_u32(keysym).map(|c| c.to_string().into())
            }
            _ => None,
        };
        return Ok(Key {
            keysym,
            code: *code,
            mods,
            text,
        });
    }
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if code_of(c.to_ascii_lowercase()).is_some() => {
            let lower = c.to_ascii_lowercase();
            let shown = if shift {
                lower.to_ascii_uppercase()
            } else {
                lower
            };
            let text: Option<Box<str>> = (types && (!shift || lower.is_ascii_alphabetic()))
                .then(|| shown.to_string().into());
            Ok(Key {
                keysym: shown as u32,
                code: code_of(lower).unwrap_or(0),
                mods,
                text,
            })
        }
        _ => Err(format!(
            "{key} is not a key the driver knows: use a letter, a digit, F1–F12, Tab, Enter, Escape, Space, Backspace, Delete, Insert, Home, End, PageUp, PageDown, Minus, Equal or an arrow"
        )),
    }
}

/// The key that types a character, if a key of the driver's layout does: a letter (with Shift
/// for a capital), a digit, a space.
pub fn typed(c: char) -> Option<Key> {
    let text: Option<Box<str>> = Some(c.to_string().into());
    if c == ' ' {
        return Some(Key {
            keysym: 0x20,
            code: 57,
            mods: 0,
            text,
        });
    }
    if c.is_ascii_uppercase() {
        return Some(Key {
            keysym: c as u32,
            code: code_of(c.to_ascii_lowercase())?,
            mods: lince_wire::Mods::SHIFT,
            text,
        });
    }
    Some(Key {
        keysym: c as u32,
        code: code_of(c)?,
        mods: 0,
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_read_as_the_stage_takes_keys() {
        assert_eq!(
            chord("Tab"),
            Ok(Key {
                keysym: 0xff09,
                code: 15,
                mods: 0,
                text: None
            })
        );
        assert_eq!(
            chord("shift+tab"),
            Ok(Key {
                keysym: 0xfe20,
                code: 15,
                mods: lince_wire::Mods::SHIFT,
                text: None
            })
        );
        assert_eq!(
            chord("Ctrl+Z"),
            Ok(Key {
                keysym: u32::from(b'z'),
                code: 44,
                mods: lince_wire::Mods::CTRL,
                text: None
            })
        );
        assert_eq!(
            chord("a"),
            Ok(Key {
                keysym: u32::from(b'a'),
                code: 30,
                mods: 0,
                text: Some("a".into())
            })
        );
        assert_eq!(chord("Space").map(|k| k.text), Ok(Some(" ".into())));
        assert!(chord("Hyper+A").is_err() && chord("Ctrl+").is_err() && chord("Nope").is_err());
    }

    #[test]
    fn typed_characters_have_keys_or_are_committed() {
        assert_eq!(
            typed('p'),
            Some(Key {
                keysym: u32::from(b'p'),
                code: 25,
                mods: 0,
                text: Some("p".into())
            })
        );
        assert_eq!(
            typed('P').map(|k| (k.code, k.mods)),
            Some((25, lince_wire::Mods::SHIFT))
        );
        assert_eq!(typed(' ').map(|k| k.code), Some(57));
        assert_eq!(typed('é'), None, "committed as an input method commits it");
    }
}
