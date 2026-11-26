//! The Stage's key bindings: step 4 of the key order (design: `02e` §10.2 "Key routing",
//! `05d` §6), a chord — the modifiers that count and a keysym — to a command of
//! [`lince_wire::screen::command`].
//!
//! The table holds what the shell runs itself; by default `Delete` (and the keypad's) deletes the
//! selection (`05ac` §6). The Program can rebind (`Stage::set_binding`), as the shortcut editor's
//! saved table will. The Stage consults it only while no capture, no modal and no keyboard focus
//! would take the key (DS-35): a field types its own `Delete`.

use lince_wire::screen::command;
use lince_wire::{Keysym, Mods};
use std::collections::HashMap;

/// XKB keysyms the default table names.
pub mod keysym {
    pub const DELETE: u32 = 0xffff;
    pub const KP_DELETE: u32 = 0xff9f;
}

/// The modifiers a chord compares: Shift, Ctrl, Alt and the logo key; locks do not count.
pub const CHORD_MODS: u32 = Mods::SHIFT | Mods::CTRL | Mods::ALT | Mods::SUPER;

/// Modifiers and a keysym.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    pub mods: u32,
    pub keysym: Keysym,
}

impl Chord {
    /// The chord of a key with these modifiers (locks dropped).
    pub fn new(mods: Mods, keysym: Keysym) -> Chord {
        Chord { mods: mods.0 & CHORD_MODS, keysym }
    }
}

/// Chords to commands.
#[derive(Clone, Debug)]
pub struct Bindings {
    map: HashMap<Chord, u32>,
}

impl Default for Bindings {
    /// The shell's defaults: `Delete` and the keypad's `Delete` delete the selection.
    fn default() -> Self {
        let mut map = HashMap::new();
        for k in [keysym::DELETE, keysym::KP_DELETE] {
            map.insert(Chord { mods: 0, keysym: k }, command::DELETE_SELECTION);
        }
        Bindings { map }
    }
}

impl Bindings {
    /// The command a key with `mods` runs, if one is bound.
    pub fn command(&self, mods: Mods, keysym: Keysym) -> Option<u32> {
        self.map.get(&Chord::new(mods, keysym)).copied()
    }

    /// Binds `chord` to `command`, or unbinds it.
    pub fn bind(&mut self, chord: Chord, command: Option<u32>) {
        match command {
            Some(c) => self.map.insert(Chord { mods: chord.mods & CHORD_MODS, ..chord }, c),
            None => self.map.remove(&Chord { mods: chord.mods & CHORD_MODS, ..chord }),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_deletes_the_selection_and_locks_do_not_count() {
        let b = Bindings::default();
        assert_eq!(b.command(Mods(0), keysym::DELETE), Some(command::DELETE_SELECTION));
        assert_eq!(b.command(Mods(Mods::NUM_LOCK | Mods::CAPS_LOCK), keysym::KP_DELETE), Some(command::DELETE_SELECTION));
        assert_eq!(b.command(Mods(Mods::CTRL), keysym::DELETE), None, "another chord");
    }

    #[test]
    fn a_chord_is_rebound_or_unbound() {
        let mut b = Bindings::default();
        b.bind(Chord::new(Mods(Mods::CTRL), 0x78), Some(command::DELETE_SELECTION));
        b.bind(Chord::new(Mods(0), keysym::DELETE), None);
        assert_eq!(b.command(Mods(Mods::CTRL | Mods::NUM_LOCK), 0x78), Some(command::DELETE_SELECTION));
        assert_eq!(b.command(Mods(0), keysym::DELETE), None);
    }
}
