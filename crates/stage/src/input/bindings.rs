//! The Stage's key bindings: step 4 of the key order (design: `02e` §10.2 "Key routing",
//! `05d` §6), a chord — the modifiers that count and a keysym — to a command of
//! [`lince_wire::screen::command`].
//!
//! The table holds what the shell runs itself; by default `Delete` (and the keypad's) deletes the
//! selection (`05ac` §6), `Ctrl+Z` undoes and `Ctrl+Shift+Z` or `Ctrl+Y` redoes (DS-84), and the
//! logo key with `Tab` steps the most-recently-used switcher (`Shift` back; DS-89), and the logo
//! key with a left or a right press of the mouse moves or resizes what is under the pointer (a
//! pointer chord: its key is `command::pointer_key` of the button; DS-110). The
//! Program can rebind (`Stage::set_binding`), as the shortcut editor's saved table will. The Stage
//! consults it only while no capture, no modal and no keyboard focus would take the key (DS-35): a
//! field types its own `Delete` and undoes its own text. A chord's letter compares case-free, so
//! `Caps Lock` or `Shift` turning `z` into `Z` keeps the chord (`Shift` itself still counts).

use lince_wire::screen::command;
use lince_wire::{Keysym, Mods, button};
use std::collections::HashMap;

/// XKB keysyms the default table names.
pub mod keysym {
    pub const DELETE: u32 = 0xffff;
    pub const KP_DELETE: u32 = 0xff9f;
    pub const BACKSPACE: u32 = 0xff08;
    pub const HOME: u32 = 0xff50;
    pub const LEFT: u32 = 0xff51;
    pub const DOWN: u32 = 0xff54;
    pub const END: u32 = 0xff57;
    pub const Y: u32 = 0x79;
    pub const Z: u32 = 0x7a;
    pub const TAB: u32 = 0xff09;
    /// What `Shift+Tab` types.
    pub const ISO_LEFT_TAB: u32 = 0xfe20;
}

/// The modifiers a chord compares: Shift, Ctrl, Alt and the logo key; locks do not count.
pub const CHORD_MODS: u32 = Mods::SHIFT | Mods::CTRL | Mods::ALT | Mods::SUPER;

/// Whether a key with `mods` is the desktop's whatever has the keyboard (DS-56): it carries the logo
/// key and is not a chord `05d` §6 reserves for text editing (the logo key with A, C, X, V, Z, Y,
/// BackSpace, Delete, Home, End or an arrow, without Alt).
pub fn desktop_chord(mods: Mods, keysym: Keysym) -> bool {
    if hardware_key(keysym) {
        return true;
    }
    if mods.0 & Mods::SUPER == 0 {
        return false;
    }
    let editing = matches!(
        keysym,
        0x61 | 0x63
            | 0x76
            | 0x78
            | 0x79
            | 0x7a
            | 0x41
            | 0x43
            | 0x56
            | 0x58
            | 0x59
            | 0x5a
            | keysym::BACKSPACE
            | keysym::DELETE
            | keysym::HOME
            | keysym::END
    ) || (keysym::LEFT..=keysym::DOWN).contains(&keysym);
    !editing || mods.0 & Mods::ALT != 0
}

/// Whether a keysym is a hardware key: XF86's block (brightness, volume, mute, the media keys)
/// or `Print`. No text field types with them, so a chord bound to one is the desktop's whatever
/// has the keyboard ([`desktop_chord`]).
pub fn hardware_key(keysym: Keysym) -> bool {
    (0x1008_ff00..=0x1008_ffff).contains(&keysym) || keysym == 0xff61
}

/// Modifiers and a keysym.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    pub mods: u32,
    pub keysym: Keysym,
}

impl Chord {
    /// The chord of a key with these modifiers (locks dropped, a Latin capital letter as its small
    /// one: `Caps Lock` and `Shift` give the capital's keysym).
    pub fn new(mods: Mods, keysym: Keysym) -> Chord {
        Chord {
            mods: mods.0 & CHORD_MODS,
            keysym: fold_letter(keysym),
        }
    }
}

/// A Latin capital letter's keysym as its small letter's (XKB's `A`–`Z` are 0x41–0x5a, `a`–`z`
/// 0x61–0x7a); any other keysym as it is.
pub fn fold_letter(keysym: Keysym) -> Keysym {
    if (0x41..=0x5a).contains(&keysym) {
        keysym + 0x20
    } else {
        keysym
    }
}

/// Chords to commands.
#[derive(Clone, Debug)]
pub struct Bindings {
    map: HashMap<Chord, u32>,
    /// The commands a held chord sends again (DS-118): the Program marks them.
    repeating: Vec<u32>,
    /// The command of the chord held now, when it repeats, and when it is sent next.
    held: Option<(u32, crate::time::Ns)>,
    /// The commands whose chord runs while an element holds the keyboard ([`Bindings::global`]),
    /// sorted: the Program marks them.
    global: Vec<u32>,
}

impl Default for Bindings {
    /// The shell's defaults: `Delete` and the keypad's `Delete` delete the selection; `Ctrl+Z`
    /// undoes, `Ctrl+Shift+Z` and `Ctrl+Y` redo (DS-84).
    fn default() -> Self {
        let mut map = HashMap::new();
        for k in [keysym::DELETE, keysym::KP_DELETE] {
            map.insert(Chord { mods: 0, keysym: k }, command::DELETE_SELECTION);
        }
        map.insert(Chord::new(Mods(Mods::CTRL), keysym::Z), command::UNDO);
        map.insert(
            Chord::new(Mods(Mods::CTRL | Mods::SHIFT), keysym::Z),
            command::REDO,
        );
        map.insert(Chord::new(Mods(Mods::CTRL), keysym::Y), command::REDO);
        map.insert(
            Chord::new(Mods(Mods::SUPER), keysym::TAB),
            command::SWITCH_RECENT,
        );
        for k in [keysym::TAB, keysym::ISO_LEFT_TAB] {
            map.insert(
                Chord::new(Mods(Mods::SUPER | Mods::SHIFT), k),
                command::SWITCH_RECENT_BACK,
            );
        }
        map.insert(
            Chord::new(Mods(Mods::SUPER), command::pointer_key(button::LEFT)),
            command::POINTER_MOVE,
        );
        map.insert(
            Chord::new(Mods(Mods::SUPER), command::pointer_key(button::RIGHT)),
            command::POINTER_RESIZE,
        );
        Bindings {
            map,
            repeating: Vec::new(),
            held: None,
            global: Vec::new(),
        }
    }
}

impl Bindings {
    /// Marks the commands whose chord runs whatever element holds the keyboard, as the old
    /// interface's configured shortcuts did (`Ctrl+K` opens the Operation palette from a field).
    pub fn set_global(&mut self, commands: &[u32]) {
        self.global = commands.to_vec();
        self.global.sort_unstable();
        self.global.dedup();
    }

    /// Whether a key with `mods` runs its bound command while an element holds the keyboard: the
    /// command is marked ([`Bindings::set_global`]) and the chord has Ctrl or Alt — a chord
    /// without them stays with the element, as the old kept such a shortcut out of text; one with
    /// the logo key keeps [`desktop_chord`]'s rule (DS-56).
    pub fn global(&self, mods: Mods, keysym: Keysym) -> bool {
        mods.0 & Mods::SUPER == 0
            && mods.0 & (Mods::CTRL | Mods::ALT) != 0
            && !self.global.is_empty()
            && self
                .command(mods, keysym)
                .is_some_and(|c| self.global.binary_search(&c).is_ok())
    }

    /// Marks the commands a held chord sends again, at the keyboard's repeat delay and rate
    /// (DS-118): the Program's brightness and volume keys. Only commands the Stage does not run
    /// itself repeat (they go to Content as `UiEvent::Command`).
    pub fn set_repeating(&mut self, commands: &[u32]) {
        self.repeating = commands.to_vec();
        if self
            .held
            .is_some_and(|(cmd, _)| !self.repeating.contains(&cmd))
        {
            self.held = None;
        }
    }

    /// A press sent `cmd` to Content at `now`: if it is marked and keys repeat (`rate_hz` not 0),
    /// it is sent again after `delay_ms` while nothing else is pressed or released.
    pub fn held_pressed(&mut self, cmd: u32, now: crate::time::Ns, delay_ms: u32, rate_hz: u32) {
        self.held = (rate_hz > 0 && self.repeating.contains(&cmd))
            .then(|| (cmd, now + u64::from(delay_ms) * 1_000_000));
    }

    /// Any other key event ends the held chord's repeat.
    pub fn held_cancel(&mut self) {
        self.held = None;
    }

    /// When the held chord's command is sent next.
    pub fn held_due(&self) -> Option<crate::time::Ns> {
        self.held.map(|(_, due)| due)
    }

    /// The held chord's command when it is due at `now`; the next is one period later, and never
    /// sooner than half a period from now (a Stage that fell behind does not burst).
    pub fn take_held(&mut self, now: crate::time::Ns, rate_hz: u32) -> Option<u32> {
        let (cmd, due) = self.held?;
        if now < due {
            return None;
        }
        if rate_hz == 0 {
            self.held = None;
            return None;
        }
        let period = 1_000_000_000 / u64::from(rate_hz);
        self.held = Some((cmd, (due + period).max(now + period / 2)));
        Some(cmd)
    }

    /// The command a key with `mods` runs, if one is bound.
    pub fn command(&self, mods: Mods, keysym: Keysym) -> Option<u32> {
        self.map.get(&Chord::new(mods, keysym)).copied()
    }

    /// What a press of mouse button `btn` with `mods` drags (DS-110): the element or window under
    /// the pointer moved or resized, when that pointer chord is bound to `POINTER_MOVE` or
    /// `POINTER_RESIZE`.
    pub fn drag(&self, mods: Mods, btn: u32) -> Option<crate::input::gesture::Drag> {
        match self.command(mods, command::pointer_key(btn))? {
            command::POINTER_MOVE => Some(crate::input::gesture::Drag::Move),
            command::POINTER_RESIZE => Some(crate::input::gesture::Drag::Resize),
            _ => None,
        }
    }

    /// Binds `chord` to `command`, or unbinds it.
    pub fn bind(&mut self, chord: Chord, command: Option<u32>) {
        let chord = Chord {
            mods: chord.mods & CHORD_MODS,
            keysym: fold_letter(chord.keysym),
        };
        match command {
            Some(c) => self.map.insert(chord, c),
            None => self.map.remove(&chord),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_deletes_the_selection_and_locks_do_not_count() {
        let b = Bindings::default();
        assert_eq!(
            b.command(Mods(0), keysym::DELETE),
            Some(command::DELETE_SELECTION)
        );
        assert_eq!(
            b.command(Mods(Mods::NUM_LOCK | Mods::CAPS_LOCK), keysym::KP_DELETE),
            Some(command::DELETE_SELECTION)
        );
        assert_eq!(
            b.command(Mods(Mods::CTRL), keysym::DELETE),
            None,
            "another chord"
        );
    }

    #[test]
    fn chords_with_the_logo_key_are_the_desktops_except_those_text_editing_keeps() {
        let sup = Mods(Mods::SUPER);
        assert!(desktop_chord(sup, 0x32), "Mod+2");
        assert!(
            desktop_chord(Mods(Mods::SUPER | Mods::SHIFT), 0x20),
            "Mod+Shift+Space"
        );
        assert!(
            !desktop_chord(Mods(Mods::CTRL), 0x6b),
            "Ctrl+K stays with the focus"
        );
        assert!(!desktop_chord(Mods(0), keysym::DELETE));
        for k in [
            0x61,
            0x43,
            0x76,
            keysym::BACKSPACE,
            keysym::DELETE,
            keysym::HOME,
            keysym::END,
            keysym::LEFT,
            keysym::DOWN,
        ] {
            assert!(!desktop_chord(sup, k), "{k:#x} is text editing's");
        }
        assert!(
            desktop_chord(Mods(Mods::SUPER | Mods::ALT), keysym::LEFT),
            "with Alt it is not"
        );
    }

    #[test]
    fn ctrl_z_undoes_and_ctrl_shift_z_or_ctrl_y_redoes_whatever_the_case_of_the_letter() {
        let b = Bindings::default();
        let (ctrl, shift) = (Mods::CTRL, Mods::SHIFT);
        assert_eq!(b.command(Mods(ctrl), 0x7a), Some(command::UNDO));
        assert_eq!(
            b.command(Mods(ctrl | Mods::CAPS_LOCK), 0x5a),
            Some(command::UNDO),
            "Caps Lock gives Z"
        );
        assert_eq!(
            b.command(Mods(ctrl | shift), 0x5a),
            Some(command::REDO),
            "Shift gives Z"
        );
        assert_eq!(b.command(Mods(ctrl | shift), 0x7a), Some(command::REDO));
        assert_eq!(b.command(Mods(ctrl), 0x79), Some(command::REDO));
        assert_eq!(b.command(Mods(0), 0x7a), None, "z alone types");
        assert_eq!(fold_letter(0x41), 0x61);
        assert_eq!(fold_letter(0x31), 0x31);
        assert_eq!(fold_letter(keysym::DELETE), keysym::DELETE);
    }

    #[test]
    fn a_marked_commands_chord_with_ctrl_or_alt_is_global() {
        let mut b = Bindings::default();
        b.bind(
            Chord::new(Mods(Mods::CTRL), 0x6b),
            Some(command::OPEN_OPERATION),
        );
        b.bind(Chord::new(Mods(0), 0xffbe), Some(command::OPEN_OPERATION));
        assert!(!b.global(Mods(Mods::CTRL), 0x6b), "nothing marked");
        b.set_global(&[command::OPEN_OPERATION, command::OPEN_OVERVIEW]);
        assert!(
            b.global(Mods(Mods::CTRL), 0x6b) && b.global(Mods(Mods::CTRL | Mods::CAPS_LOCK), 0x4b)
        );
        assert!(
            !b.global(Mods(0), 0xffbe),
            "F1 alone stays with the element"
        );
        b.bind(
            Chord::new(Mods(Mods::SUPER), 0x61),
            Some(command::OPEN_OPERATION),
        );
        assert!(
            !b.global(Mods(Mods::SUPER), 0x61),
            "a chord with the logo key keeps the desktop's rule"
        );
        assert!(!b.global(Mods(Mods::CTRL), keysym::Z), "undo is not marked");
        assert!(!b.global(Mods(Mods::CTRL), 0x6a), "unbound");
    }

    #[test]
    fn a_chord_is_rebound_or_unbound() {
        let mut b = Bindings::default();
        b.bind(
            Chord::new(Mods(Mods::CTRL), 0x78),
            Some(command::DELETE_SELECTION),
        );
        b.bind(Chord::new(Mods(0), keysym::DELETE), None);
        assert_eq!(
            b.command(Mods(Mods::CTRL | Mods::NUM_LOCK), 0x78),
            Some(command::DELETE_SELECTION)
        );
        assert_eq!(b.command(Mods(0), keysym::DELETE), None);
    }
}
