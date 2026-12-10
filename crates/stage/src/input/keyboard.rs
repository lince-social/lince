//! The keyboard: the Stage's xkb state, the only one that interprets keys (design: `02e` §10.1
//! `KeyboardState`, N3; `04c` C12.2; R8; the Compositor's I-09).
//!
//! Every key goes through [`Keyboard::key`] before anything decides where it goes (N3): the
//! keysym and the text come from the state *before* the key (the conventional reading), then the
//! state takes the key, and the masks `[depressed, latched, locked, group]` *after* it travel with
//! the event, so a program receives exactly the modifiers the Stage computed. A host that is
//! itself a client of another compositor (the nested host) also reports that compositor's
//! modifier events; [`Keyboard::set_masks`] applies them over the state, so the parent stays
//! authoritative (a lock toggled elsewhere, a layout switched by the parent's own binding).
//!
//! - **Keymap.** Compiled from XKB text (the parent compositor's when nested, the configured one
//!   on the displays) or, until a host gives one, from the default names (`XKB_DEFAULT_*` or the
//!   system default). Programs receive the same text through the Compositor; a serial tells the
//!   glue when it changed.
//! - **Compose and dead keys** (R8) complete here for keys bound to native content, with the
//!   locale's compose table; a sequence never straddles a change of focus (the Stage resets it).
//! - **Repeat** for native content: after the delay, at the rate (`02e` §10.2: programs repeat
//!   for themselves). The Stage's loop asks [`Keyboard::repeat_due`] for its timeout.

use crate::time::Ns;
use lince_wire::{Keysym, Mods};
use std::sync::Arc;
use xkbcommon::xkb;

/// Keysym of `Escape`.
pub const KEY_ESCAPE: Keysym = 0xff1b;

/// Delay and rate of key repeat (`02e` §10.1: rate 0–100 Hz; 0 turns repeat off).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RepeatInfo {
    pub rate_hz: u32,
    pub delay_ms: u32,
}

impl Default for RepeatInfo {
    /// The usual desktop values: 600 ms, then 25 per second.
    fn default() -> Self {
        RepeatInfo {
            rate_hz: 25,
            delay_ms: 600,
        }
    }
}

/// A keymap that failed to compile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeymapError;

impl std::fmt::Display for KeymapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the keymap does not compile")
    }
}

impl std::error::Error for KeymapError {}

/// A key as the keymap and the compose state resolved it.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub keysym: Keysym,
    /// Linux evdev code.
    pub code: u32,
    pub pressed: bool,
    /// The modifiers after the key.
    pub mods: Mods,
    /// What the key types: the keymap's text, or the composed text when a compose sequence
    /// completes; `None` for keys that type nothing (modifiers, control combinations, a dead key
    /// that starts a sequence).
    pub text: Option<Box<str>>,
    /// `[depressed, latched, locked, group]` after the key.
    pub masks: [u32; 4],
}

/// Indices of the modifiers `Mods` names.
#[derive(Clone, Copy, Debug)]
struct ModIdx {
    shift: xkb::ModIndex,
    ctrl: xkb::ModIndex,
    alt: xkb::ModIndex,
    logo: xkb::ModIndex,
    caps: xkb::ModIndex,
    num: xkb::ModIndex,
}

struct Compiled {
    keymap: xkb::Keymap,
    state: xkb::State,
    /// The keymap as XKB text, as programs receive it.
    text: Arc<str>,
    idx: ModIdx,
}

/// The Stage's keyboard state.
pub struct Keyboard {
    ctx: xkb::Context,
    compiled: Option<Compiled>,
    /// Changes with every keymap: the glue polls it.
    serial: u64,
    /// The locale's compose table, loaded when a native key first needs it (`None` inside: the
    /// locale has none).
    compose_table: Option<Option<xkb::compose::Table>>,
    compose: Option<xkb::compose::State>,
    /// Keys held down, by evdev code.
    held: Vec<u32>,
    pub repeat: RepeatInfo,
    /// The key that repeats and when it repeats next.
    repeating: Option<(u32, Ns)>,
}

impl std::fmt::Debug for Keyboard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keyboard")
            .field("serial", &self.serial)
            .field("masks", &self.masks())
            .field("held", &self.held)
            .field("repeat", &self.repeat)
            .finish_non_exhaustive()
    }
}

impl Default for Keyboard {
    fn default() -> Self {
        Keyboard::new()
    }
}

fn mod_idx(keymap: &xkb::Keymap) -> ModIdx {
    ModIdx {
        shift: keymap.mod_get_index(xkb::MOD_NAME_SHIFT),
        ctrl: keymap.mod_get_index(xkb::MOD_NAME_CTRL),
        alt: keymap.mod_get_index(xkb::MOD_NAME_ALT),
        logo: keymap.mod_get_index(xkb::MOD_NAME_LOGO),
        caps: keymap.mod_get_index(xkb::MOD_NAME_CAPS),
        num: keymap.mod_get_index(xkb::MOD_NAME_NUM),
    }
}

/// Text a keysym sequence types, without control characters (Ctrl+A types nothing).
fn printable(s: String) -> Option<Box<str>> {
    (!s.is_empty() && !s.chars().any(char::is_control)).then(|| s.into_boxed_str())
}

/// The locale whose compose table applies (`LC_ALL`, `LC_CTYPE`, `LANG`, else `C`).
fn locale() -> std::ffi::OsString {
    for var in ["LC_ALL", "LC_CTYPE", "LANG"] {
        if let Some(v) = std::env::var_os(var).filter(|v| !v.is_empty()) {
            return v;
        }
    }
    "C".into()
}

impl Keyboard {
    /// A keyboard with the default keymap (`XKB_DEFAULT_*` names or the system default). Without
    /// keymap data on the system it has no keymap: keys then have keysym 0 and type nothing until
    /// a host gives a keymap.
    pub fn new() -> Keyboard {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let mut k = Keyboard {
            ctx,
            compiled: None,
            serial: 0,
            compose_table: None,
            compose: None,
            held: Vec::new(),
            repeat: RepeatInfo::default(),
            repeating: None,
        };
        if let Some(keymap) =
            xkb::Keymap::new_from_names(&k.ctx, "", "", "", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS)
        {
            let text: Arc<str> = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1).into();
            k.install(keymap, text);
        }
        k
    }

    fn install(&mut self, keymap: xkb::Keymap, text: Arc<str>) {
        let state = xkb::State::new(&keymap);
        let idx = mod_idx(&keymap);
        self.compiled = Some(Compiled {
            keymap,
            state,
            text,
            idx,
        });
        self.serial += 1;
        self.held.clear();
        self.repeating = None;
        if let Some(c) = self.compose.as_mut() {
            c.reset();
        }
    }

    /// Replaces the keymap with XKB text (v1). The state starts afresh (no modifiers); a host
    /// that reports modifiers sends them after a new keymap.
    pub fn set_keymap(&mut self, text: &str) -> Result<(), KeymapError> {
        let text = text.trim_end_matches('\0');
        let keymap = xkb::Keymap::new_from_string(
            &self.ctx,
            text.to_string(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .ok_or(KeymapError)?;
        self.install(keymap, text.into());
        Ok(())
    }

    /// Replaces the keymap with the one of these XKB names (layouts, variants and options, comma
    /// separated; empty: the system's default for that name), as `set_keymap` does. Fails when
    /// the system has no such layout.
    pub fn set_names(
        &mut self,
        layout: &str,
        variant: &str,
        options: &str,
    ) -> Result<(), KeymapError> {
        let options = (!options.is_empty()).then(|| options.to_string());
        let keymap = xkb::Keymap::new_from_names(
            &self.ctx,
            "",
            "",
            layout,
            variant,
            options,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .ok_or(KeymapError)?;
        let text: Arc<str> = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1).into();
        self.install(keymap, text);
        Ok(())
    }

    /// The keymap as XKB text, with its serial (changes with every keymap). `None` without one.
    pub fn keymap(&self) -> Option<(u64, Arc<str>)> {
        self.compiled
            .as_ref()
            .map(|c| (self.serial, c.text.clone()))
    }

    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// `[depressed, latched, locked, group]` now.
    pub fn masks(&self) -> [u32; 4] {
        match &self.compiled {
            Some(c) => [
                c.state.serialize_mods(xkb::STATE_MODS_DEPRESSED),
                c.state.serialize_mods(xkb::STATE_MODS_LATCHED),
                c.state.serialize_mods(xkb::STATE_MODS_LOCKED),
                c.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE),
            ],
            None => [0; 4],
        }
    }

    /// A remote call guest's key (stage 026, R0284), which never passes through this state: the
    /// evdev code of the first key whose first or second level types `keysym` in the effective
    /// layout, and the masks a program gets with it — the guest's `mods` (Shift, Ctrl, Alt, logo;
    /// Shift also when only the second level types it) as depressed, nothing latched, this
    /// keyboard's locks and layout. `None` without a keymap or when no key types `keysym`. The
    /// host's own modifiers are not mixed in and the state does not change.
    pub fn guest_key(&self, keysym: Keysym, mods: Mods) -> Option<(u32, [u32; 4])> {
        let c = self.compiled.as_ref()?;
        let layout = c.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE);
        let (min, max) = (c.keymap.min_keycode().raw(), c.keymap.max_keycode().raw());
        let (code, shifted) = (min.max(8)..=max).find_map(|raw| {
            (0..2).find_map(|level| {
                c.keymap
                    .key_get_syms_by_level(xkb::Keycode::new(raw), layout, level)
                    .iter()
                    .any(|s| s.raw() == keysym)
                    .then_some((raw - 8, level == 1))
            })
        })?;
        let bit = |i: xkb::ModIndex| if i < 32 { 1u32 << i } else { 0 };
        let mut depressed = 0;
        if shifted || mods.has(Mods::SHIFT) {
            depressed |= bit(c.idx.shift);
        }
        if mods.has(Mods::CTRL) {
            depressed |= bit(c.idx.ctrl);
        }
        if mods.has(Mods::ALT) {
            depressed |= bit(c.idx.alt);
        }
        if mods.has(Mods::SUPER) {
            depressed |= bit(c.idx.logo);
        }
        let locked = c.state.serialize_mods(xkb::STATE_MODS_LOCKED);
        Some((code, [depressed, 0, locked, layout]))
    }

    /// The lock LEDs the state lights, `[caps, num, scroll]` (a host's keyboard, P-8).
    pub fn leds(&self) -> [bool; 3] {
        let Some(c) = &self.compiled else {
            return [false; 3];
        };
        [
            c.state.led_name_is_active(xkb::LED_NAME_CAPS),
            c.state.led_name_is_active(xkb::LED_NAME_NUM),
            c.state.led_name_is_active(xkb::LED_NAME_SCROLL),
        ]
    }

    /// The effective modifiers as `Mods`.
    pub fn mods(&self) -> Mods {
        let Some(c) = &self.compiled else {
            return Mods::default();
        };
        let on = |i: xkb::ModIndex| {
            i != xkb::MOD_INVALID && c.state.mod_index_is_active(i, xkb::STATE_MODS_EFFECTIVE)
        };
        let mut m = 0;
        for (i, bit) in [
            (c.idx.shift, Mods::SHIFT),
            (c.idx.ctrl, Mods::CTRL),
            (c.idx.alt, Mods::ALT),
            (c.idx.logo, Mods::SUPER),
            (c.idx.caps, Mods::CAPS_LOCK),
            (c.idx.num, Mods::NUM_LOCK),
        ] {
            if on(i) {
                m |= bit;
            }
        }
        Mods(m)
    }

    /// Applies a host's modifier event over the state (the parent compositor is authoritative).
    /// Returns whether the masks changed.
    pub fn set_masks(&mut self, masks: [u32; 4]) -> bool {
        let before = self.masks();
        if let Some(c) = self.compiled.as_mut() {
            c.state
                .update_mask(masks[0], masks[1], masks[2], 0, 0, masks[3]);
        }
        self.masks() != before
    }

    /// A key: resolved with the state before it, then taken by the state (N3). `compose`: the
    /// key is bound to native content, so a press feeds the compose state.
    pub fn key(&mut self, code: u32, pressed: bool, compose: bool) -> Resolved {
        if pressed {
            if !self.held.contains(&code) {
                self.held.push(code);
            }
        } else {
            self.held.retain(|&c| c != code);
            if self.repeating.is_some_and(|(c, _)| c == code) {
                self.repeating = None;
            }
        }
        let Some(c) = self.compiled.as_mut() else {
            return Resolved {
                keysym: 0,
                code,
                pressed,
                mods: Mods::default(),
                text: None,
                masks: [0; 4],
            };
        };
        let kc = xkb::Keycode::new(code + 8);
        let mut keysym = c.state.key_get_one_sym(kc).raw();
        let mut text = if pressed {
            printable(c.state.key_get_utf8(kc))
        } else {
            None
        };
        c.state.update_key(
            kc,
            if pressed {
                xkb::KeyDirection::Down
            } else {
                xkb::KeyDirection::Up
            },
        );
        if pressed && compose {
            let (sym, typed) = self.compose_feed(keysym, text);
            keysym = sym;
            text = typed;
        }
        Resolved {
            keysym,
            code,
            pressed,
            mods: self.mods(),
            text,
            masks: self.masks(),
        }
    }

    /// Feeds a pressed keysym to the compose state: what the key types afterwards.
    fn compose_feed(
        &mut self,
        keysym: Keysym,
        text: Option<Box<str>>,
    ) -> (Keysym, Option<Box<str>>) {
        if self.compose.is_none() {
            let table = self.compose_table.get_or_insert_with(|| {
                xkb::compose::Table::new_from_locale(
                    &self.ctx,
                    &locale(),
                    xkb::compose::COMPILE_NO_FLAGS,
                )
                .ok()
            });
            if let Some(t) = table.as_ref() {
                self.compose = Some(xkb::compose::State::new(t, xkb::compose::STATE_NO_FLAGS));
            }
        }
        let Some(cs) = self.compose.as_mut() else {
            return (keysym, text);
        };
        if cs.feed(xkb::Keysym::new(keysym)) == xkb::compose::FeedResult::Ignored {
            return (keysym, text);
        }
        match cs.status() {
            xkb::compose::Status::Composing => (keysym, None),
            xkb::compose::Status::Composed => {
                let typed = cs.utf8().and_then(printable);
                let sym = cs.keysym().map_or(keysym, |s| s.raw());
                cs.reset();
                (sym, typed)
            }
            xkb::compose::Status::Cancelled => {
                cs.reset();
                (keysym, None)
            }
            xkb::compose::Status::Nothing => (keysym, text),
        }
    }

    /// Forgets a sequence in progress: focus moved (a sequence never straddles two fields).
    pub fn reset_compose(&mut self) {
        if let Some(c) = self.compose.as_mut() {
            c.reset();
        }
    }

    /// Whether any key is held down.
    pub fn any_held(&self) -> bool {
        !self.held.is_empty()
    }

    /// Whether `code` is held down.
    pub fn is_held(&self, code: u32) -> bool {
        self.held.contains(&code)
    }

    /// The host lost the keyboard: every held key is released (the state takes the releases).
    /// Returns them, so whoever got the presses gets the releases.
    pub fn release_all(&mut self) -> Vec<Resolved> {
        let held = std::mem::take(&mut self.held);
        self.repeating = None;
        held.into_iter()
            .map(|code| self.key(code, false, false))
            .collect()
    }

    /// A press at `t` of a key that goes to native content: it repeats after the delay if the
    /// keymap says it repeats and repeat is on, in place of the key that repeated before. A key
    /// that does not repeat (a modifier) leaves the repeat as it was: holding `a` and pressing
    /// Shift keeps repeating, now `A`.
    pub fn arm_repeat(&mut self, code: u32, t: Ns) {
        let repeats = self
            .compiled
            .as_ref()
            .is_some_and(|c| c.keymap.key_repeats(xkb::Keycode::new(code + 8)));
        if repeats && self.repeat.rate_hz > 0 {
            self.repeating = Some((code, t + u64::from(self.repeat.delay_ms) * 1_000_000));
        }
    }

    /// Stops repeating (focus left native content).
    pub fn cancel_repeat(&mut self) {
        self.repeating = None;
    }

    /// When the next repeat is due.
    pub fn repeat_due(&self) -> Option<Ns> {
        self.repeating.map(|(_, t)| t)
    }

    /// The repeat due at or before `now`, resolved with the current state (the state does not
    /// change: a repeat is not a new press), and the time it was due. The next one is scheduled
    /// one period later.
    pub fn take_repeat(&mut self, now: Ns) -> Option<(Resolved, Ns)> {
        let (code, due) = self.repeating?;
        if now < due {
            return None;
        }
        let period = 1_000_000_000 / u64::from(self.repeat.rate_hz.max(1));
        self.repeating = Some((code, (due + period).max(now + period / 2)));
        let c = self.compiled.as_ref()?;
        let kc = xkb::Keycode::new(code + 8);
        let keysym = c.state.key_get_one_sym(kc).raw();
        let text = printable(c.state.key_get_utf8(kc));
        Some((
            Resolved {
                keysym,
                code,
                pressed: true,
                mods: self.mods(),
                text,
                masks: self.masks(),
            },
            due,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_A: u32 = 30;
    const KEY_LEFTSHIFT: u32 = 42;
    const KEY_CAPSLOCK: u32 = 58;
    const KEY_LEFTCTRL: u32 = 29;

    fn us() -> Keyboard {
        let mut k = Keyboard::new();
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let km = xkb::Keymap::new_from_names(
            &ctx,
            "evdev",
            "pc105",
            "us",
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .expect("the us keymap compiles");
        k.set_keymap(&km.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1))
            .expect("from text");
        k
    }

    #[test]
    fn caps_lock_lights_its_led() {
        let mut k = us();
        assert_eq!(k.leds(), [false; 3]);
        k.key(KEY_CAPSLOCK, true, false);
        k.key(KEY_CAPSLOCK, false, false);
        assert_eq!(k.leds(), [true, false, false]);
        k.key(KEY_CAPSLOCK, true, false);
        k.key(KEY_CAPSLOCK, false, false);
        assert_eq!(k.leds(), [false; 3]);
    }

    #[test]
    fn a_key_is_resolved_with_the_state_before_it_and_carries_the_masks_after_it() {
        let mut k = us();
        let a = k.key(KEY_A, true, false);
        assert_eq!((a.keysym, a.text.as_deref()), (0x61, Some("a")));
        k.key(KEY_A, false, false);
        let shift = k.key(KEY_LEFTSHIFT, true, false);
        assert_eq!(shift.keysym, 0xffe1, "Shift_L");
        assert_eq!(shift.text, None);
        assert_ne!(shift.masks[0], 0, "Shift is depressed after its own press");
        assert!(shift.mods.has(Mods::SHIFT));
        let big = k.key(KEY_A, true, false);
        assert_eq!((big.keysym, big.text.as_deref()), (0x41, Some("A")));
        k.key(KEY_A, false, false);
        let up = k.key(KEY_LEFTSHIFT, false, false);
        assert_eq!(up.masks, [0, 0, 0, 0]);
        k.key(KEY_CAPSLOCK, true, false);
        let caps = k.key(KEY_CAPSLOCK, false, false);
        assert_ne!(caps.masks[2], 0, "locked after the release");
        assert!(caps.mods.has(Mods::CAPS_LOCK));
        assert_eq!(k.key(KEY_A, true, false).text.as_deref(), Some("A"));
    }

    #[test]
    fn control_combinations_type_nothing() {
        let mut k = us();
        k.key(KEY_LEFTCTRL, true, false);
        let a = k.key(KEY_A, true, false);
        assert_eq!(a.keysym, 0x61);
        assert_eq!(a.text, None);
        assert!(a.mods.has(Mods::CTRL));
    }

    #[test]
    fn the_hosts_masks_override_the_state_and_report_a_change() {
        let mut k = us();
        let locked_caps = k
            .compiled
            .as_ref()
            .map(|c| 1u32 << c.idx.caps)
            .expect("keymap");
        assert!(
            k.set_masks([0, 0, locked_caps, 0]),
            "Caps Lock was turned on elsewhere"
        );
        assert!(
            !k.set_masks([0, 0, locked_caps, 0]),
            "the same masks change nothing"
        );
        assert_eq!(k.key(KEY_A, true, false).text.as_deref(), Some("A"));
    }

    #[test]
    fn a_new_keymap_bumps_the_serial_and_bad_text_is_refused() {
        let mut k = us();
        let (s1, text) = k.keymap().expect("keymap");
        assert!(text.contains("xkb_keymap"));
        k.set_keymap(&text).expect("compiles again");
        assert_eq!(k.serial(), s1 + 1);
        assert_eq!(k.set_keymap("not a keymap"), Err(KeymapError));
        assert_eq!(k.serial(), s1 + 1, "a refused keymap changes nothing");
    }

    #[test]
    fn a_dead_key_and_a_letter_compose_for_native_content() {
        let mut k = Keyboard::new();
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let Some(km) = xkb::Keymap::new_from_names(
            &ctx,
            "evdev",
            "pc105",
            "us",
            "intl",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        ) else {
            return;
        };
        k.set_keymap(&km.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1))
            .expect("from text");
        k.compose_table = Some(
            xkb::compose::Table::new_from_locale(
                &k.ctx,
                std::ffi::OsStr::new("en_US.UTF-8"),
                xkb::compose::COMPILE_NO_FLAGS,
            )
            .ok(),
        );
        if k.compose_table.as_ref().is_some_and(Option::is_none) {
            return;
        }
        const KEY_APOSTROPHE: u32 = 40;
        const KEY_E: u32 = 18;
        let dead = k.key(KEY_APOSTROPHE, true, true);
        assert_eq!(
            dead.text, None,
            "a dead key starts a sequence and types nothing"
        );
        k.key(KEY_APOSTROPHE, false, true);
        let e = k.key(KEY_E, true, true);
        assert_eq!(e.text.as_deref(), Some("é"));
        k.reset_compose();
        assert_eq!(k.key(KEY_E, true, false).text.as_deref(), Some("e"));
    }

    #[test]
    fn repeat_waits_the_delay_then_keeps_the_rate_and_stops_at_the_release() {
        let mut k = us();
        k.repeat = RepeatInfo {
            rate_hz: 50,
            delay_ms: 400,
        };
        let t0 = 1_000_000_000;
        k.key(KEY_A, true, true);
        k.arm_repeat(KEY_A, t0);
        assert_eq!(k.repeat_due(), Some(t0 + 400_000_000));
        assert!(k.take_repeat(t0 + 399_000_000).is_none());
        let (r, due) = k.take_repeat(t0 + 400_000_000).expect("first repeat");
        assert_eq!((r.text.as_deref(), due), (Some("a"), t0 + 400_000_000));
        assert_eq!(
            k.repeat_due(),
            Some(t0 + 420_000_000),
            "20 ms later at 50 Hz"
        );
        k.key(KEY_A, false, true);
        assert_eq!(k.repeat_due(), None);
        k.key(KEY_LEFTSHIFT, true, true);
        k.arm_repeat(KEY_LEFTSHIFT, t0);
        assert_eq!(k.repeat_due(), None);
    }

    #[test]
    fn losing_the_keyboard_releases_every_held_key() {
        let mut k = us();
        k.key(KEY_LEFTSHIFT, true, false);
        k.key(KEY_A, true, false);
        let released = k.release_all();
        assert_eq!(
            released
                .iter()
                .map(|r| (r.code, r.pressed))
                .collect::<Vec<_>>(),
            vec![(KEY_LEFTSHIFT, false), (KEY_A, false)]
        );
        assert_eq!(k.masks(), [0, 0, 0, 0]);
        assert!(!k.is_held(KEY_A));
    }
}
