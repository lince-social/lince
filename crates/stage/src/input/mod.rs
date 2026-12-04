//! Input routing (design: `04c` C12, `02e` Part 10, `05d`): which target an input acts on.
//!
//! The pure parts live here and are tested alone: the ordering of keys, buttons and scrolls
//! against focus changes ([`route`]), the hit-map versions a press is tested against
//! ([`hits`]), what a press starts by mode ([`gesture`]), the camera motions input causes
//! ([`camera`]), the keyboard's xkb state, keymap, compose and repeat ([`keyboard`]), and the
//! chords the Stage runs itself ([`bindings`]). The Stage drives them from `stage::input`.

pub mod bindings;
pub mod camera;
pub mod camera3d;
pub mod gesture;
pub mod held;
pub mod hits;
pub mod keyboard;
#[cfg(feature = "measure")]
pub mod latency;
pub mod programs;
pub mod route;

/// Class of an input: what a host reports (`HostEvent::Input`) and how the Stage routes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum InputClass {
    Key,
    Button,
    Motion,
    Wheel,
    Command,
}
