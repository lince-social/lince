//! Key combinations and the rules for binding them (parity SK21, SK31, SK40, SK45–SK48, SK51,
//! SK56–SK57, SK63–SK69; `05d` §6 "What can be bound"). Plain data and pure functions: the
//! shortcut editor checks a candidate on its draft with them, and the Program and the Stage read
//! the same written form from `interface.lingua`.

use std::collections::BTreeMap;
use std::sync::Arc;

/// Modifier bits. `MOD` stands for the configured Mod key (Super or Alt).
pub mod m {
    pub const MOD: u8 = 1;
    pub const CTRL: u8 = 2;
    pub const ALT: u8 = 4;
    pub const SHIFT: u8 = 8;
    pub const SUPER: u8 = 16;
}

/// The key Mod stands for (SK46).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ModKey {
    #[default]
    Super,
    Alt,
}

impl ModKey {
    pub fn label(self) -> &'static str {
        match self {
            ModKey::Super => "Super",
            ModKey::Alt => "Alt",
        }
    }
}

/// A binding's scope (`05d` §6: four scopes; SK24).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scope {
    Interface,
    Canvas3d,
    Desktop,
    Park,
}

impl Scope {
    /// As the editor shows it.
    pub fn label(self) -> &'static str {
        match self {
            Scope::Interface => "Interface",
            Scope::Canvas3d => "3D canvas",
            Scope::Desktop => "Canvas and desktop",
            Scope::Park => "Park session",
        }
    }

    /// As the file writes it.
    pub fn file(self) -> &'static str {
        match self {
            Scope::Interface => "native",
            Scope::Canvas3d => "canvas-3d",
            Scope::Desktop => "desktop",
            Scope::Park => "park",
        }
    }
}

/// The keys a binding may use (SK40), then the mouse buttons (SK42–SK44).
pub const KEYS: [&str; 74] = [
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "Delete", "Backspace", "Escape", "Tab", "Enter", "Space", "Insert", "Home", "End", "PageUp", "PageDown", "Left", "Right", "Up", "Down", "Minus", "Equal", "BracketLeft", "BracketRight", "Backslash", "Slash", "Comma", "Period", "Semicolon", "Quote", "Backquote",
];
/// The hardware keys, which desktop bindings may use without a modifier (SK39, SK65).
pub const HARDWARE: [&str; 10] = ["Print", "XF86AudioLowerVolume", "XF86AudioRaiseVolume", "XF86AudioMute", "XF86AudioPlay", "XF86AudioNext", "XF86AudioPrev", "XF86MonBrightnessDown", "XF86MonBrightnessUp", "XF86AudioMicMute"];
pub const MOUSE: [&str; 5] = ["MouseLeft", "MouseRight", "MouseMiddle", "MouseBack", "MouseForward"];

/// A key combination: modifiers and one key or mouse button.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Chord {
    pub mods: u8,
    pub key: Arc<str>,
}

impl Chord {
    pub fn new(mods: u8, key: &str) -> Chord {
        Chord { mods, key: Arc::from(key) }
    }

    pub fn is_mouse(&self) -> bool {
        MOUSE.contains(&&*self.key)
    }

    /// The modifiers the keyboard must hold, with Mod resolved (SK47).
    pub fn physical(&self, mk: ModKey) -> u8 {
        let mut p = self.mods & !m::MOD;
        if self.mods & m::MOD != 0 {
            p |= match mk {
                ModKey::Super => m::SUPER,
                ModKey::Alt => m::ALT,
            };
        }
        p
    }

    /// As written and shown: "Mod+Ctrl+Alt+Shift+Super+Key" in that order (SK21, SK68).
    pub fn text(&self) -> String {
        let mut s = String::new();
        for (bit, name) in [(m::MOD, "Mod"), (m::CTRL, "Ctrl"), (m::ALT, "Alt"), (m::SHIFT, "Shift"), (m::SUPER, "Super")] {
            if self.mods & bit != 0 {
                s.push_str(name);
                s.push('+');
            }
        }
        s.push_str(&self.key);
        s
    }

    /// The physical form ("Super+H" for "Mod+H" while Mod is Super).
    pub fn physical_text(&self, mk: ModKey) -> String {
        Chord { mods: self.physical(mk), key: self.key.clone() }.text()
    }
}

/// Reads a written combination (SK68–SK69): modifiers in any case, "control", "meta", "command"
/// accepted, spaces around "+"; "Unbound" in any case means none.
pub fn parse(text: &str) -> Result<Option<Chord>, &'static str> {
    if text.len() > 80 {
        return Err("Use a key with optional Mod, Ctrl, Alt, Shift or Super modifiers.");
    }
    if text.trim().eq_ignore_ascii_case("unbound") {
        return Ok(None);
    }
    let parts: Vec<&str> = text.split('+').map(str::trim).collect();
    let Some((key, mods)) = parts.split_last() else {
        return Err("Use a key with optional Mod, Ctrl, Alt, Shift or Super modifiers.");
    };
    let mut bits = 0u8;
    for p in mods {
        let b = match p.to_ascii_lowercase().as_str() {
            "mod" => m::MOD,
            "ctrl" | "control" => m::CTRL,
            "alt" => m::ALT,
            "shift" => m::SHIFT,
            "super" | "meta" | "command" => m::SUPER,
            _ => return Err("Use Mod, Ctrl, Alt, Shift or Super before the key."),
        };
        if bits & b != 0 {
            return Err("Each modifier can appear only once.");
        }
        bits |= b;
    }
    let canon = KEYS.iter().chain(HARDWARE.iter()).chain(MOUSE.iter()).find(|k| k.eq_ignore_ascii_case(key));
    match canon {
        Some(k) => Ok(Some(Chord::new(bits, k))),
        None => Err("Unknown key. Use letters, digits, F1–F12, arrows or names such as Delete."),
    }
}

/// Whether `c` may be bound in `scope` while Mod is `mk` (SK44, SK45, SK63–SK66): the refusal
/// otherwise. `mouse` says whether the command takes a mouse button.
pub fn check(c: &Chord, scope: Scope, mouse: bool, mk: ModKey) -> Result<(), &'static str> {
    if mouse != c.is_mouse() {
        return Err(if mouse { "Press a mouse button with Ctrl, Alt or Super for this command." } else { "This physical key is not supported for shortcuts yet." });
    }
    let p = c.physical(mk);
    let held = p & (m::CTRL | m::ALT | m::SUPER);
    if mouse {
        return if held == 0 { Err("Mouse move/resize needs Ctrl, Alt or Super so ordinary clicks stay available.") } else { Ok(()) };
    }
    let k = &*c.key;
    if p & (m::CTRL | m::ALT) == (m::CTRL | m::ALT) && k.len() >= 2 && k.starts_with('F') && k[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)) {
        return Err("Ctrl+Alt+F1–F12 is reserved for switching Linux virtual terminals.");
    }
    match scope {
        Scope::Interface | Scope::Canvas3d => {
            if matches!(k, "Escape" | "Tab" | "Enter" | "Space") {
                return Err("That key is reserved for focus, activation or cancellation.");
            }
            let editing = matches!(k, "A" | "C" | "X" | "V" | "Z" | "Y" | "Backspace" | "Delete" | "Home" | "End" | "Left" | "Right" | "Up" | "Down");
            if (p & (m::CTRL | m::SUPER) != 0 && p & m::ALT == 0 && editing) || (p & m::ALT != 0 && matches!(k, "Home" | "End")) {
                return Err("That shortcut is reserved for text editing.");
            }
            Ok(())
        }
        Scope::Desktop | Scope::Park => {
            if held == 0 && !HARDWARE.contains(&k) {
                return Err("Desktop shortcuts need Ctrl, Alt or Super.");
            }
            Ok(())
        }
    }
}

/// A command that can be bound.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandDef {
    /// Its identity in the file ("focus.left").
    pub id: Arc<str>,
    pub name: Arc<str>,
    pub scope: Scope,
    pub default: Option<Chord>,
    pub mouse: bool,
}

/// Bindings as the file holds them: Mod, and an entry for each command the user set (`None`: an
/// explicit Unbound; no entry: the default, SK57).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bindings {
    pub mod_key: ModKey,
    pub set: BTreeMap<Arc<str>, Option<Chord>>,
}

impl Bindings {
    /// The command's combination: its entry, else its default. While Mod is Alt, "Toggle edit
    /// mode" (Alt+E) is Unbound by default, so it does not collide with Mod+E (SK48).
    pub fn of(&self, cmd: &CommandDef) -> Option<Chord> {
        if let Some(e) = self.set.get(&cmd.id) {
            return e.clone();
        }
        if self.mod_key == ModKey::Alt && &*cmd.id == "edit.toggle" {
            return None;
        }
        cmd.default.clone()
    }

    /// Commands sharing a combination, by its physical form: every group of two or more (SK51).
    /// Keys and mouse buttons never conflict (SK45).
    pub fn conflicts(&self, cmds: &[CommandDef]) -> Vec<Vec<Arc<str>>> {
        let mut by: BTreeMap<(u8, Arc<str>), Vec<Arc<str>>> = BTreeMap::new();
        for c in cmds {
            if let Some(ch) = self.of(c) {
                by.entry((ch.physical(self.mod_key), ch.key.clone())).or_default().push(c.id.clone());
            }
        }
        by.into_values().filter(|v| v.len() > 1).collect()
    }

    /// The commands that share `id`'s combination.
    pub fn others(&self, cmds: &[CommandDef], id: &str) -> Vec<Arc<str>> {
        self.conflicts(cmds).into_iter().find(|g| g.iter().any(|x| &**x == id)).map(|g| g.into_iter().filter(|x| &**x != id).collect()).unwrap_or_default()
    }

    /// Whether `id` differs from `active` (as text or as keys, SK56).
    pub fn changed(&self, active: &Bindings, cmd: &CommandDef) -> bool {
        let (a, b) = (self.of(cmd), active.of(cmd));
        a.as_ref().map(Chord::text) != b.as_ref().map(Chord::text) || a.map(|c| (c.physical(self.mod_key), c.key)) != b.map(|c| (c.physical(active.mod_key), c.key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_combinations_are_read_and_normalised() {
        assert_eq!(parse("shift + control + d").map(|c| c.map(|c| c.text())), Ok(Some("Ctrl+Shift+D".into())));
        assert_eq!(parse("UNBOUND"), Ok(None));
        assert_eq!(parse("Mod+meta+h").map(|c| c.map(|c| c.text())), Ok(Some("Mod+Super+H".into())));
        assert_eq!(parse("Ctrl+Ctrl+A"), Err("Each modifier can appear only once."));
        assert_eq!(parse("Hyper+A"), Err("Use Mod, Ctrl, Alt, Shift or Super before the key."));
        assert_eq!(parse("Mod+Banana"), Err("Unknown key. Use letters, digits, F1–F12, arrows or names such as Delete."));
        assert_eq!(parse(&"A".repeat(81)), Err("Use a key with optional Mod, Ctrl, Alt, Shift or Super modifiers."));
        assert_eq!(Chord::new(m::MOD, "H").physical_text(ModKey::Super), "Super+H");
    }

    #[test]
    fn the_reserved_keys_are_refused_with_their_messages() {
        let c = |t: &str| parse(t).unwrap().unwrap();
        let s = ModKey::Super;
        assert_eq!(check(&c("Ctrl+Alt+F3"), Scope::Desktop, false, s), Err("Ctrl+Alt+F1–F12 is reserved for switching Linux virtual terminals."));
        assert_eq!(check(&c("Left"), Scope::Desktop, false, s), Err("Desktop shortcuts need Ctrl, Alt or Super."));
        assert!(check(&c("Print"), Scope::Desktop, false, s).is_ok());
        assert!(check(&c("Super+Space"), Scope::Desktop, false, s).is_ok());
        assert!(check(&c("Mod+Left"), Scope::Desktop, false, s).is_ok());
        assert_eq!(check(&c("Shift+Tab"), Scope::Interface, false, s), Err("That key is reserved for focus, activation or cancellation."));
        assert_eq!(check(&c("Ctrl+Z"), Scope::Interface, false, s), Err("That shortcut is reserved for text editing."));
        assert_eq!(check(&c("Mod+Left"), Scope::Interface, false, s), Err("That shortcut is reserved for text editing."));
        assert!(check(&c("Ctrl+Alt+Z"), Scope::Interface, false, s).is_ok());
        assert_eq!(check(&c("Alt+Home"), Scope::Interface, false, s), Err("That shortcut is reserved for text editing."));
        assert!(check(&c("Delete"), Scope::Interface, false, s).is_ok(), "plain Delete is allowed");
        assert_eq!(check(&c("MouseLeft"), Scope::Desktop, true, s), Err("Mouse move/resize needs Ctrl, Alt or Super so ordinary clicks stay available."));
        assert!(check(&c("Mod+MouseRight"), Scope::Desktop, true, s).is_ok());
        assert_eq!(check(&c("Mod+H"), Scope::Desktop, true, s), Err("Press a mouse button with Ctrl, Alt or Super for this command."));
    }

    #[test]
    fn conflicts_follow_the_physical_keys_and_defaults_give_way() {
        let cmd = |id: &str, d: &str| CommandDef { id: id.into(), name: id.into(), scope: Scope::Desktop, default: parse(d).unwrap(), mouse: false };
        let cmds = vec![cmd("focus.left", "Mod+H"), cmd("focus.down", "Mod+J"), cmd("edit.toggle", "Alt+E"), cmd("edit.desktop", "Mod+E")];
        let mut b = Bindings::default();
        assert!(b.conflicts(&cmds).is_empty());
        b.set.insert("focus.down".into(), parse("Super+H").unwrap());
        assert_eq!(b.others(&cmds, "focus.left"), vec![Arc::<str>::from("focus.down")], "Mod+H and Super+H are one key while Mod is Super");
        b.mod_key = ModKey::Alt;
        assert!(b.others(&cmds, "focus.left").is_empty());
        assert_eq!(b.of(&cmds[2]), None, "Toggle edit mode gives way to Mod+E while Mod is Alt");
        let active = Bindings::default();
        assert!(b.changed(&active, &cmds[0]), "switching Mod changes every Mod binding");
    }
}
