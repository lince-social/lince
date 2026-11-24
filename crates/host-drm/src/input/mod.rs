//! Input on the displays: libinput's events as plain data ([`RawInput`]), and the seat's rules
//! that turn them into the Stage's host events (design: `04` §2 "evdev → libinput → Stage";
//! `04c` C12.4; `05d`).
//!
//! - Keys go to the Stage by evdev code (`HostEvent::Key`): the Stage's xkb state is the only one
//!   that interprets them. A key held on two keyboards is pressed once and released once (the
//!   seat-wide count).
//! - The host keeps three keys for itself, because a session on the displays is unusable without
//!   them and they must work whatever the Stage's bindings are (DECISIONS.md H-10): Ctrl+Alt+F1…F12
//!   switch virtual terminals; Ctrl+Alt+Backspace asks the Program to end.
//! - The pointer moves in the plane of [`layout::Layout`]; motion (with its relative deltas, for
//!   pointer constraints and programs), buttons, full scroll frames (source, continuous delta,
//!   `v120` steps, stops, natural direction) and touchpad gestures reach the Stage as
//!   `HostEvent::Pointer` on the output under it, in device px.
//! - Touch points and tablet tools have no host event yet (they are first-class pointer sources
//!   in the design, R15; the Stage has `touch` but no host route to it): until then the first
//!   touch point and the tablet tool act as the mouse when configured (H-11). Switches (the lid)
//!   are counted.

pub mod layout;
pub mod libinput;

use crate::config::InputConfig;
use layout::Layout;
#[cfg(test)]
use layout::Placed;
use lince_stage::host::{HostEvent, OutputId};
use lince_stage::stage::{AxisFrame, AxisSource, PadGesture, PointerCtl};
use lince_stage::time::Ns;

/// Where a scroll comes from (libinput's three scroll events).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollSource {
    Wheel,
    Finger,
    Continuous,
}

/// The phase of a touchpad gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GesturePhase {
    Begin,
    Update,
    End { cancelled: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GestureKind {
    Swipe,
    Pinch,
    Hold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchKind {
    Lid,
    TabletMode,
}

/// What a device can do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeviceCaps {
    pub keyboard: bool,
    pub pointer: bool,
    pub touch: bool,
    pub tablet_tool: bool,
    pub tablet_pad: bool,
    pub gesture: bool,
    pub switch: bool,
}

/// One libinput event as plain data. Times are `CLOCK_MONOTONIC` ns (libinput's microseconds);
/// absolute positions are normalised to 0…1 of the device's area.
#[derive(Clone, Debug, PartialEq)]
pub enum RawInput {
    DeviceAdded { name: String, caps: DeviceCaps },
    DeviceRemoved { name: String },
    /// `seat_count`: keys of this code held on the whole seat after the event.
    Key { code: u32, pressed: bool, seat_count: u32, t: Ns },
    Motion { delta: [f64; 2], unaccel: [f64; 2], t: Ns },
    MotionAbsolute { norm: [f64; 2], t: Ns },
    Button { button: u32, pressed: bool, seat_count: u32, t: Ns },
    /// Per axis (x, y): the value when the event has the axis; `v120` for wheels.
    Scroll { source: ScrollSource, value: [Option<f64>; 2], v120: [f64; 2], natural: bool, t: Ns },
    TouchDown { slot: u32, norm: [f64; 2], t: Ns },
    TouchMotion { slot: u32, norm: [f64; 2], t: Ns },
    TouchUp { slot: u32, t: Ns },
    TouchCancel { t: Ns },
    TouchFrame { t: Ns },
    Gesture { kind: GestureKind, phase: GesturePhase, fingers: u32, delta: [f64; 2], scale: f64, rotation: f64, t: Ns },
    /// Position updates of a tablet tool (proximity, axes); `tip` is set on tip events.
    Tablet { tool: u64, norm: [f64; 2], proximity: Option<bool>, tip: Option<bool>, pressure: f64, t: Ns },
    TabletButton { tool: u64, button: u32, pressed: bool, t: Ns },
    Switch { kind: SwitchKind, on: bool, t: Ns },
}

/// Something the host itself must do because of a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeatAction {
    /// Switch to this virtual terminal.
    SwitchVt(u32),
    /// The Program is asked to end.
    Exit,
}

/// Counters of input the host handled or dropped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct InputCounts {
    pub keys: u64,
    pub motions: u64,
    pub buttons: u64,
    pub scrolls: u64,
    pub duplicate_keys: u64,
    pub touch: u64,
    pub tablet: u64,
    pub gestures: u64,
    /// Switches, which reach nothing yet.
    pub dropped: u64,
    pub vt_switches: u64,
}

/// evdev codes the seat reads itself.
pub mod keys {
    pub const LEFTCTRL: u32 = 29;
    pub const RIGHTCTRL: u32 = 97;
    pub const LEFTALT: u32 = 56;
    pub const RIGHTALT: u32 = 100;
    pub const BACKSPACE: u32 = 14;
    pub const F1: u32 = 59;
    pub const F10: u32 = 68;
    pub const F11: u32 = 87;
    pub const F12: u32 = 88;
    pub const BTN_LEFT: u32 = 0x110;
}

/// The virtual terminal an F key selects with Ctrl+Alt.
pub fn vt_of(code: u32) -> Option<u32> {
    match code {
        keys::F1..=keys::F10 => Some(code - keys::F1 + 1),
        keys::F11 => Some(11),
        keys::F12 => Some(12),
        _ => None,
    }
}

/// The seat's state on the host side.
#[derive(Debug)]
pub struct SeatInput {
    cfg: InputConfig,
    vt_keys: bool,
    emergency_exit: bool,
    /// Keys held (seat-wide, deduplicated), by evdev code.
    held: Vec<u32>,
    /// Keys whose press the host kept: their release is kept too.
    kept: Vec<u32>,
    /// The pointer in the layout's plane (logical px).
    pub pointer: [f64; 2],
    buttons: Vec<u32>,
    /// The touch slot that acts as the mouse (H-11).
    mouse_touch: Option<u32>,
    /// The tablet tool's tip is down (H-11).
    tablet_tip: bool,
    /// The output absolute devices map to.
    pub absolute_output: Option<OutputId>,
    pub counts: InputCounts,
}

impl SeatInput {
    pub fn new(cfg: InputConfig, vt_keys: bool, emergency_exit: bool) -> SeatInput {
        SeatInput { cfg, vt_keys, emergency_exit, held: Vec::new(), kept: Vec::new(), pointer: [0.0, 0.0], buttons: Vec::new(), mouse_touch: None, tablet_tip: false, absolute_output: None, counts: InputCounts::default() }
    }

    fn ctrl_alt(&self) -> bool {
        let ctrl = self.held.contains(&keys::LEFTCTRL) || self.held.contains(&keys::RIGHTCTRL);
        let alt = self.held.contains(&keys::LEFTALT) || self.held.contains(&keys::RIGHTALT);
        ctrl && alt
    }

    /// The output under the pointer and the pointer there, in device px.
    pub fn located(&self, layout: &Layout) -> Option<(OutputId, [f64; 2])> {
        layout.locate(self.pointer)
    }

    fn pointer_event(&self, layout: &Layout, kind: PointerCtl, t: Ns, out: &mut Vec<HostEvent>) {
        if let Some((output, pos)) = layout.locate(self.pointer) {
            out.push(HostEvent::Pointer { output, pos, kind, t_dev: t });
        }
    }

    /// Moves the pointer to the point at `norm` of the absolute output.
    fn absolute_to(&mut self, layout: &Layout, norm: [f64; 2]) -> bool {
        let target = self.absolute_output.and_then(|id| layout.output(id)).or_else(|| layout.outputs.first());
        match target {
            Some(o) => {
                self.pointer = o.at_normalized(norm);
                true
            }
            None => false,
        }
    }

    fn button(&mut self, layout: &Layout, button: u32, pressed: bool, t: Ns, out: &mut Vec<HostEvent>) {
        if pressed {
            if self.buttons.contains(&button) {
                return;
            }
            self.buttons.push(button);
            self.pointer_event(layout, PointerCtl::Press { button }, t, out);
        } else {
            if !self.buttons.contains(&button) {
                return;
            }
            self.buttons.retain(|&b| b != button);
            self.pointer_event(layout, PointerCtl::Release { button }, t, out);
        }
    }

    /// Handles one event: host events for the Stage, and actions for the host.
    pub fn handle(&mut self, ev: &RawInput, layout: &Layout, out: &mut Vec<HostEvent>, actions: &mut Vec<SeatAction>) {
        match *ev {
            RawInput::Key { code, pressed, seat_count, t } => {
                // libinput's rule for several devices: a press counts when it is the first of
                // its code on the seat, a release when it is the last.
                if (pressed && seat_count != 1) || (!pressed && seat_count != 0) {
                    self.counts.duplicate_keys += 1;
                    return;
                }
                if pressed {
                    if !self.held.contains(&code) {
                        self.held.push(code);
                    }
                    if self.ctrl_alt() {
                        if let (true, Some(vt)) = (self.vt_keys, vt_of(code)) {
                            self.kept.push(code);
                            self.counts.vt_switches += 1;
                            actions.push(SeatAction::SwitchVt(vt));
                            return;
                        }
                        if self.emergency_exit && code == keys::BACKSPACE {
                            self.kept.push(code);
                            actions.push(SeatAction::Exit);
                            out.push(HostEvent::Close);
                            return;
                        }
                    }
                } else {
                    if let Some(i) = self.kept.iter().position(|&k| k == code) {
                        self.kept.swap_remove(i);
                        self.held.retain(|&k| k != code);
                        return;
                    }
                    // A release whose press the Stage never got (held across a session switch)
                    // would unbalance its xkb state.
                    if !self.held.contains(&code) {
                        self.counts.duplicate_keys += 1;
                        return;
                    }
                    self.held.retain(|&k| k != code);
                }
                self.counts.keys += 1;
                out.push(HostEvent::Key { code, pressed, t_dev: t });
            }
            RawInput::Motion { delta, unaccel, t } => {
                // The Stage applies a program's lock or confinement and sends the deltas on.
                self.pointer = layout.moved(self.pointer, delta);
                self.counts.motions += 1;
                self.pointer_event(layout, PointerCtl::Relative { delta, unaccel }, t, out);
            }
            RawInput::MotionAbsolute { norm, t } => {
                if self.absolute_to(layout, norm) {
                    self.counts.motions += 1;
                    self.pointer_event(layout, PointerCtl::Motion, t, out);
                }
            }
            RawInput::Button { button, pressed, seat_count, t } => {
                if (pressed && seat_count != 1) || (!pressed && seat_count != 0) {
                    return;
                }
                self.counts.buttons += 1;
                self.button(layout, button, pressed, t, out);
            }
            RawInput::Scroll { source, value, v120, natural, t } => {
                let mut frame = AxisFrame { source: AxisSource::Wheel, delta: [0.0; 2], steps: [0.0; 2], stop: [false; 2], inverted: natural };
                frame.source = match source {
                    ScrollSource::Wheel => AxisSource::Wheel,
                    ScrollSource::Finger => AxisSource::Finger,
                    ScrollSource::Continuous => AxisSource::Continuous,
                };
                for axis in 0..2 {
                    let Some(v) = value[axis] else {
                        continue;
                    };
                    frame.delta[axis] = v as f32;
                    match source {
                        ScrollSource::Wheel => frame.steps[axis] = (v120[axis] / 120.0) as f32,
                        // Fingers lifted (or the scroll button released): a zero value ends the
                        // scroll on that axis, and kinetic scrolling may start.
                        ScrollSource::Finger | ScrollSource::Continuous => frame.stop[axis] = v == 0.0,
                    }
                }
                self.counts.scrolls += 1;
                self.pointer_event(layout, PointerCtl::Axis(frame), t, out);
            }
            RawInput::TouchDown { slot, norm, t } => {
                self.counts.touch += 1;
                if self.cfg.touch_as_pointer && self.mouse_touch.is_none() && self.absolute_to(layout, norm) {
                    self.mouse_touch = Some(slot);
                    self.pointer_event(layout, PointerCtl::Motion, t, out);
                    self.button(layout, keys::BTN_LEFT, true, t, out);
                }
            }
            RawInput::TouchMotion { slot, norm, t } => {
                self.counts.touch += 1;
                if self.mouse_touch == Some(slot) && self.absolute_to(layout, norm) {
                    self.pointer_event(layout, PointerCtl::Motion, t, out);
                }
            }
            RawInput::TouchUp { slot, t } => {
                self.counts.touch += 1;
                if self.mouse_touch == Some(slot) {
                    self.mouse_touch = None;
                    self.button(layout, keys::BTN_LEFT, false, t, out);
                }
            }
            RawInput::TouchCancel { t } => {
                self.counts.touch += 1;
                if self.mouse_touch.take().is_some() {
                    self.button(layout, keys::BTN_LEFT, false, t, out);
                }
            }
            RawInput::TouchFrame { .. } => {}
            RawInput::Tablet { norm, proximity, tip, t, .. } => {
                self.counts.tablet += 1;
                if !self.cfg.tablet_as_pointer {
                    return;
                }
                if proximity == Some(false) {
                    if self.tablet_tip {
                        self.tablet_tip = false;
                        self.button(layout, keys::BTN_LEFT, false, t, out);
                    }
                    return;
                }
                if self.absolute_to(layout, norm) {
                    self.pointer_event(layout, PointerCtl::Motion, t, out);
                }
                match tip {
                    Some(true) if !self.tablet_tip => {
                        self.tablet_tip = true;
                        self.button(layout, keys::BTN_LEFT, true, t, out);
                    }
                    Some(false) if self.tablet_tip => {
                        self.tablet_tip = false;
                        self.button(layout, keys::BTN_LEFT, false, t, out);
                    }
                    _ => {}
                }
            }
            RawInput::TabletButton { button, pressed, t, .. } => {
                self.counts.tablet += 1;
                if self.cfg.tablet_as_pointer {
                    self.button(layout, button, pressed, t, out);
                }
            }
            RawInput::Gesture { kind, phase, fingers, delta, scale, rotation, t } => {
                let d = [delta[0] as f32, delta[1] as f32];
                let g = match (kind, phase) {
                    (GestureKind::Swipe, GesturePhase::Begin) => PadGesture::SwipeBegin { fingers },
                    (GestureKind::Swipe, GesturePhase::Update) => PadGesture::SwipeUpdate { delta: d },
                    (GestureKind::Swipe, GesturePhase::End { cancelled }) => PadGesture::SwipeEnd { cancelled },
                    (GestureKind::Pinch, GesturePhase::Begin) => PadGesture::PinchBegin { fingers },
                    (GestureKind::Pinch, GesturePhase::Update) => PadGesture::PinchUpdate { delta: d, scale: scale as f32, rotation: rotation as f32 },
                    (GestureKind::Pinch, GesturePhase::End { cancelled }) => PadGesture::PinchEnd { cancelled },
                    (GestureKind::Hold, GesturePhase::Begin) => PadGesture::HoldBegin { fingers },
                    (GestureKind::Hold, GesturePhase::End { cancelled }) => PadGesture::HoldEnd { cancelled },
                    (GestureKind::Hold, GesturePhase::Update) => return,
                };
                self.counts.gestures += 1;
                self.pointer_event(layout, PointerCtl::Gesture(g), t, out);
            }
            RawInput::Switch { .. } => self.counts.dropped += 1,
            RawInput::DeviceAdded { .. } | RawInput::DeviceRemoved { .. } => {}
        }
    }

    /// The session lost its devices (VT switch away): every held key and button is released to
    /// whoever has it, and touch and tablet state ends. Keys go as `KeyboardLeft` (the Stage
    /// releases what its xkb state holds); buttons as releases at the pointer.
    pub fn release_all(&mut self, layout: &Layout, t: Ns, out: &mut Vec<HostEvent>) {
        if !self.held.is_empty() || !self.kept.is_empty() {
            out.push(HostEvent::KeyboardLeft);
        }
        self.held.clear();
        self.kept.clear();
        for b in std::mem::take(&mut self.buttons) {
            self.pointer_event(layout, PointerCtl::Release { button: b }, t, out);
        }
        self.mouse_touch = None;
        self.tablet_tip = false;
    }

    /// Puts the pointer back on an output after the layout changed (hot-plug).
    pub fn relayout(&mut self, layout: &Layout) {
        if layout.locate(self.pointer).is_none() {
            self.pointer = layout.home(self.pointer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> Layout {
        Layout::arrange(&[Placed { id: 0, size: (1366, 768), scale: 1.0, position: None }, Placed { id: 1, size: (1920, 1080), scale: 1.0, position: None }])
    }

    fn seat() -> SeatInput {
        SeatInput::new(InputConfig::default(), true, true)
    }

    fn key(code: u32, pressed: bool) -> RawInput {
        RawInput::Key { code, pressed, seat_count: u32::from(pressed), t: 1_000 }
    }

    fn run(s: &mut SeatInput, evs: &[RawInput]) -> (Vec<HostEvent>, Vec<SeatAction>) {
        let l = layout();
        let (mut out, mut act) = (Vec::new(), Vec::new());
        for e in evs {
            s.handle(e, &l, &mut out, &mut act);
        }
        (out, act)
    }

    #[test]
    fn keys_reach_the_stage_by_evdev_code_with_device_time() {
        let mut s = seat();
        let (out, act) = run(&mut s, &[key(30, true), key(30, false)]);
        assert_eq!(out, vec![HostEvent::Key { code: 30, pressed: true, t_dev: 1_000 }, HostEvent::Key { code: 30, pressed: false, t_dev: 1_000 }]);
        assert!(act.is_empty());
    }

    #[test]
    fn a_key_held_on_two_keyboards_is_pressed_and_released_once() {
        let mut s = seat();
        let evs = [
            RawInput::Key { code: 42, pressed: true, seat_count: 1, t: 1 },
            RawInput::Key { code: 42, pressed: true, seat_count: 2, t: 2 },
            RawInput::Key { code: 42, pressed: false, seat_count: 1, t: 3 },
            RawInput::Key { code: 42, pressed: false, seat_count: 0, t: 4 },
        ];
        let (out, _) = run(&mut s, &evs);
        assert_eq!(out, vec![HostEvent::Key { code: 42, pressed: true, t_dev: 1 }, HostEvent::Key { code: 42, pressed: false, t_dev: 4 }]);
        assert_eq!(s.counts.duplicate_keys, 2);
    }

    #[test]
    fn ctrl_alt_f_keys_switch_terminals_and_the_stage_never_sees_the_f_key() {
        let mut s = seat();
        let evs = [key(keys::LEFTCTRL, true), key(keys::LEFTALT, true), key(keys::F1 + 1, true), key(keys::F1 + 1, false), key(keys::LEFTALT, false), key(keys::LEFTCTRL, false)];
        let (out, act) = run(&mut s, &evs);
        assert_eq!(act, vec![SeatAction::SwitchVt(2)]);
        let codes: Vec<(u32, bool)> = out.iter().filter_map(|e| if let HostEvent::Key { code, pressed, .. } = e { Some((*code, *pressed)) } else { None }).collect();
        assert_eq!(codes, vec![(keys::LEFTCTRL, true), (keys::LEFTALT, true), (keys::LEFTALT, false), (keys::LEFTCTRL, false)]);
        assert_eq!(vt_of(keys::F11), Some(11));
        assert_eq!(vt_of(keys::F12), Some(12));
        assert_eq!(vt_of(30), None);
    }

    #[test]
    fn f_keys_without_both_modifiers_and_with_the_keys_turned_off_go_to_the_stage() {
        let mut s = seat();
        let (out, act) = run(&mut s, &[key(keys::RIGHTCTRL, true), key(keys::F1, true)]);
        assert!(act.is_empty());
        assert_eq!(out.len(), 2);
        let mut s = SeatInput::new(InputConfig::default(), false, true);
        let (_, act) = run(&mut s, &[key(keys::LEFTCTRL, true), key(keys::RIGHTALT, true), key(keys::F1, true)]);
        assert!(act.is_empty());
    }

    #[test]
    fn ctrl_alt_backspace_asks_to_end() {
        let mut s = seat();
        let (out, act) = run(&mut s, &[key(keys::LEFTCTRL, true), key(keys::LEFTALT, true), key(keys::BACKSPACE, true)]);
        assert_eq!(act, vec![SeatAction::Exit]);
        assert_eq!(out.last(), Some(&HostEvent::Close));
    }

    #[test]
    fn relative_motion_moves_across_outputs_in_device_px_with_its_deltas() {
        let mut s = seat();
        s.pointer = [1360.0, 10.0];
        let (out, _) = run(&mut s, &[RawInput::Motion { delta: [10.0, 2.0], unaccel: [8.0, 1.5], t: 7 }]);
        assert_eq!(out, vec![HostEvent::Pointer { output: 1, pos: [4.0, 12.0], kind: PointerCtl::Relative { delta: [10.0, 2.0], unaccel: [8.0, 1.5] }, t_dev: 7 }]);
    }

    #[test]
    fn buttons_are_paired_and_deduplicated() {
        let mut s = seat();
        s.pointer = [10.0, 10.0];
        let evs = [
            RawInput::Button { button: 0x110, pressed: true, seat_count: 1, t: 1 },
            RawInput::Button { button: 0x110, pressed: true, seat_count: 2, t: 2 },
            RawInput::Button { button: 0x110, pressed: false, seat_count: 1, t: 3 },
            RawInput::Button { button: 0x110, pressed: false, seat_count: 0, t: 4 },
        ];
        let (out, _) = run(&mut s, &evs);
        assert_eq!(out, vec![HostEvent::Pointer { output: 0, pos: [10.0, 10.0], kind: PointerCtl::Press { button: 0x110 }, t_dev: 1 }, HostEvent::Pointer { output: 0, pos: [10.0, 10.0], kind: PointerCtl::Release { button: 0x110 }, t_dev: 4 },]);
    }

    #[test]
    fn scroll_frames_keep_source_steps_stops_and_direction() {
        let mut s = seat();
        s.pointer = [5.0, 5.0];
        let wheel = RawInput::Scroll { source: ScrollSource::Wheel, value: [None, Some(15.0)], v120: [0.0, 120.0], natural: false, t: 1 };
        let hires = RawInput::Scroll { source: ScrollSource::Wheel, value: [None, Some(-3.75)], v120: [0.0, -30.0], natural: false, t: 2 };
        let finger = RawInput::Scroll { source: ScrollSource::Finger, value: [Some(2.5), Some(0.0)], v120: [0.0; 2], natural: true, t: 3 };
        let (out, _) = run(&mut s, &[wheel, hires, finger]);
        let frames: Vec<AxisFrame> = out.iter().filter_map(|e| if let HostEvent::Pointer { kind: PointerCtl::Axis(f), .. } = e { Some(*f) } else { None }).collect();
        assert_eq!(frames[0], AxisFrame { source: AxisSource::Wheel, delta: [0.0, 15.0], steps: [0.0, 1.0], stop: [false; 2], inverted: false });
        assert_eq!(frames[1].steps, [0.0, -0.25], "a high-resolution wheel gives fractional steps");
        assert_eq!(frames[2], AxisFrame { source: AxisSource::Finger, delta: [2.5, 0.0], steps: [0.0; 2], stop: [false, true], inverted: true });
    }

    #[test]
    fn the_first_touch_point_acts_as_the_mouse_on_the_absolute_output() {
        let mut s = seat();
        s.absolute_output = Some(0);
        let evs = [
            RawInput::TouchDown { slot: 0, norm: [0.5, 0.5], t: 1 },
            RawInput::TouchDown { slot: 1, norm: [0.1, 0.1], t: 2 },
            RawInput::TouchMotion { slot: 1, norm: [0.2, 0.2], t: 3 },
            RawInput::TouchMotion { slot: 0, norm: [0.25, 0.5], t: 4 },
            RawInput::TouchUp { slot: 0, t: 5 },
        ];
        let (out, _) = run(&mut s, &evs);
        let kinds: Vec<PointerCtl> = out.iter().filter_map(|e| if let HostEvent::Pointer { kind, .. } = e { Some(*kind) } else { None }).collect();
        assert_eq!(kinds, vec![PointerCtl::Motion, PointerCtl::Press { button: 0x110 }, PointerCtl::Motion, PointerCtl::Release { button: 0x110 }]);
        assert_eq!(out[0], HostEvent::Pointer { output: 0, pos: [683.0, 384.0], kind: PointerCtl::Motion, t_dev: 1 });
        // Turned off: touch reaches nothing.
        let mut s = SeatInput::new(InputConfig { touch_as_pointer: false, ..InputConfig::default() }, true, true);
        let (out, _) = run(&mut s, &[RawInput::TouchDown { slot: 0, norm: [0.5, 0.5], t: 1 }]);
        assert!(out.is_empty());
    }

    #[test]
    fn a_tablet_tip_is_the_left_button_and_leaving_proximity_releases_it() {
        let mut s = seat();
        let evs = [
            RawInput::Tablet { tool: 9, norm: [0.1, 0.1], proximity: Some(true), tip: None, pressure: 0.0, t: 1 },
            RawInput::Tablet { tool: 9, norm: [0.1, 0.1], proximity: None, tip: Some(true), pressure: 0.4, t: 2 },
            RawInput::Tablet { tool: 9, norm: [0.2, 0.1], proximity: Some(false), tip: None, pressure: 0.0, t: 3 },
        ];
        let (out, _) = run(&mut s, &evs);
        let kinds: Vec<PointerCtl> = out.iter().filter_map(|e| if let HostEvent::Pointer { kind, .. } = e { Some(*kind) } else { None }).collect();
        assert_eq!(kinds, vec![PointerCtl::Motion, PointerCtl::Motion, PointerCtl::Press { button: 0x110 }, PointerCtl::Release { button: 0x110 }]);
    }

    #[test]
    fn losing_the_session_releases_held_keys_and_buttons() {
        let mut s = seat();
        s.pointer = [5.0, 5.0];
        run(&mut s, &[key(30, true), RawInput::Button { button: 0x111, pressed: true, seat_count: 1, t: 1 }]);
        let mut out = Vec::new();
        s.release_all(&layout(), 9, &mut out);
        assert_eq!(out, vec![HostEvent::KeyboardLeft, HostEvent::Pointer { output: 0, pos: [5.0, 5.0], kind: PointerCtl::Release { button: 0x111 }, t_dev: 9 }]);
        // Nothing is held any more: the key's release after the switch back reaches nobody.
        let (out, _) = run(&mut s, &[key(30, false)]);
        assert!(out.is_empty());
    }

    #[test]
    fn touchpad_gestures_reach_the_stage_at_the_pointer() {
        let mut s = seat();
        s.pointer = [100.0, 50.0];
        let g = |kind, phase, fingers, delta, scale, rotation, t| RawInput::Gesture { kind, phase, fingers, delta, scale, rotation, t };
        let evs = [
            g(GestureKind::Pinch, GesturePhase::Begin, 2, [0.0; 2], 1.0, 0.0, 1),
            g(GestureKind::Pinch, GesturePhase::Update, 2, [1.5, -2.0], 1.25, 3.0, 2),
            g(GestureKind::Pinch, GesturePhase::End { cancelled: false }, 2, [0.0; 2], 1.25, 0.0, 3),
            g(GestureKind::Swipe, GesturePhase::Begin, 3, [0.0; 2], 1.0, 0.0, 4),
            g(GestureKind::Hold, GesturePhase::End { cancelled: true }, 2, [0.0; 2], 1.0, 0.0, 5),
        ];
        let (out, _) = run(&mut s, &evs);
        let gs: Vec<PadGesture> = out.iter().filter_map(|e| if let HostEvent::Pointer { kind: PointerCtl::Gesture(g), output: 0, pos: [100.0, 50.0], .. } = e { Some(*g) } else { None }).collect();
        assert_eq!(
            gs,
            vec![
                PadGesture::PinchBegin { fingers: 2 },
                PadGesture::PinchUpdate { delta: [1.5, -2.0], scale: 1.25, rotation: 3.0 },
                PadGesture::PinchEnd { cancelled: false },
                PadGesture::SwipeBegin { fingers: 3 },
                PadGesture::HoldEnd { cancelled: true },
            ]
        );
    }

    #[test]
    fn switches_are_counted_and_dropped() {
        let mut s = seat();
        let (out, _) = run(&mut s, &[RawInput::Switch { kind: SwitchKind::Lid, on: true, t: 2 }]);
        assert!(out.is_empty());
        assert_eq!(s.counts.dropped, 1);
    }
}
