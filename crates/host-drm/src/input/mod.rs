pub mod layout;
pub mod libinput;

use layout::Layout;
#[cfg(test)]
use layout::Placed;
use lince_stage::host::{HostEvent, OutputId};
use lince_stage::stage::{AxisFrame, AxisSource, PadGesture, PointerCtl, TouchPhase};
use lince_stage::time::Ns;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollSource {
    Wheel,
    Finger,
    Continuous,
}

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

#[derive(Clone, Debug, PartialEq)]
pub enum RawInput {
    DeviceAdded {
        name: String,
        identity: String,
        caps: DeviceCaps,
    },
    DeviceRemoved {
        name: String,
        identity: String,
    },
    Key {
        code: u32,
        pressed: bool,
        seat_count: u32,
        t: Ns,
    },
    Motion {
        delta: [f64; 2],
        unaccel: [f64; 2],
        t: Ns,
    },
    MotionAbsolute {
        norm: [f64; 2],
        t: Ns,
    },
    Button {
        button: u32,
        pressed: bool,
        seat_count: u32,
        t: Ns,
    },
    Scroll {
        source: ScrollSource,
        value: [Option<f64>; 2],
        v120: [f64; 2],
        natural: bool,
        t: Ns,
    },
    TouchDown {
        device: u64,
        slot: u32,
        norm: [f64; 2],
        t: Ns,
    },
    TouchMotion {
        device: u64,
        slot: u32,
        norm: [f64; 2],
        t: Ns,
    },
    TouchUp {
        slot: u32,
        t: Ns,
    },
    TouchCancel {
        t: Ns,
    },
    TouchFrame {
        t: Ns,
    },
    Gesture {
        kind: GestureKind,
        phase: GesturePhase,
        fingers: u32,
        delta: [f64; 2],
        scale: f64,
        rotation: f64,
        t: Ns,
    },
    Tablet {
        device: u64,
        tool: u64,
        norm: [f64; 2],
        proximity: Option<bool>,
        tip: Option<bool>,
        pressure: f64,
        tilt: [f64; 2],
        rotation: f64,
        t: Ns,
    },
    TabletButton {
        device: u64,
        tool: u64,
        button: u32,
        pressed: bool,
        t: Ns,
    },
    Switch {
        kind: SwitchKind,
        on: bool,
        t: Ns,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeatAction {
    SwitchVt(u32),
    Exit,
}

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
    pub dropped: u64,
    pub vt_switches: u64,
}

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

pub fn vt_of(code: u32) -> Option<u32> {
    match code {
        keys::F1..=keys::F10 => Some(code - keys::F1 + 1),
        keys::F11 => Some(11),
        keys::F12 => Some(12),
        _ => None,
    }
}

#[derive(Debug)]
pub struct SeatInput {
    vt_keys: bool,
    emergency_exit: bool,
    held: Vec<u32>,
    kept: Vec<u32>,
    pub pointer: [f64; 2],
    buttons: Vec<u32>,
    touches: Vec<(u32, OutputId, [f64; 2])>,
    pub absolute_output: Option<OutputId>,
    absolute: Vec<AbsoluteMap>,
    tools: Vec<(u64, OutputId, [f64; 2])>,
    devices: Vec<(String, DeviceCaps)>,
    pub counts: InputCounts,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AbsoluteMap {
    pub device: u64,
    pub output: Option<OutputId>,
    pub preference: lince_stage::host::AbsolutePreference,
}

pub fn device_identity(name: &str, vendor: u32, product: u32) -> String {
    format!("{name} {:04x}:{:04x}", vendor & 0xffff, product & 0xffff)
}

fn fnv(h: u64, b: u8) -> u64 {
    (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
}

pub fn device_key(identity: &str) -> u64 {
    identity.bytes().fold(0xcbf2_9ce4_8422_2325, fnv)
}

pub fn device_key_of(name: &str, vendor: u32, product: u32) -> u64 {
    let hex = |v: u32| [12u32, 8, 4, 0].map(|s| b"0123456789abcdef"[((v >> s) & 0xf) as usize]);
    let h = name.bytes().fold(0xcbf2_9ce4_8422_2325, fnv);
    let h = hex(vendor).into_iter().fold(fnv(h, b' '), fnv);
    hex(product).into_iter().fold(fnv(h, b':'), fnv)
}

pub fn tool_pointer_button(button: u32) -> Option<u32> {
    match button {
        0x14b => Some(0x111),
        0x14c => Some(0x112),
        0x149 => Some(0x113),
        0x110..=0x117 => Some(button),
        _ => None,
    }
}

impl SeatInput {
    pub fn new(vt_keys: bool, emergency_exit: bool) -> SeatInput {
        SeatInput {
            vt_keys,
            emergency_exit,
            held: Vec::new(),
            kept: Vec::new(),
            pointer: [0.0, 0.0],
            buttons: Vec::new(),
            touches: Vec::new(),
            absolute_output: None,
            absolute: Vec::new(),
            tools: Vec::new(),
            devices: Vec::new(),
            counts: InputCounts::default(),
        }
    }

    fn ctrl_alt(&self) -> bool {
        let ctrl = self.held.contains(&keys::LEFTCTRL) || self.held.contains(&keys::RIGHTCTRL);
        let alt = self.held.contains(&keys::LEFTALT) || self.held.contains(&keys::RIGHTALT);
        ctrl && alt
    }

    pub fn located(&self, layout: &Layout) -> Option<(OutputId, [f64; 2])> {
        layout.locate(self.pointer)
    }

    fn pointer_event(&self, layout: &Layout, kind: PointerCtl, t: Ns, out: &mut Vec<HostEvent>) {
        if let Some((output, pos)) = layout.locate(self.pointer) {
            out.push(HostEvent::Pointer {
                output,
                pos,
                kind,
                t_dev: t,
            });
        }
    }

    fn absolute_to(&mut self, layout: &Layout, norm: [f64; 2]) -> bool {
        let target = self
            .absolute_output
            .and_then(|id| layout.output(id))
            .or_else(|| layout.outputs.first());
        match target {
            Some(o) => {
                self.pointer = o.at_normalized(norm);
                true
            }
            None => false,
        }
    }

    fn absolute_point(&self, layout: &Layout, norm: [f64; 2]) -> Option<(OutputId, [f64; 2])> {
        let o = self
            .absolute_output
            .and_then(|id| layout.output(id))
            .or_else(|| layout.outputs.first())?;
        Some((o.id, o.to_device(o.at_normalized(norm))))
    }

    pub fn set_absolute(&mut self, maps: Vec<AbsoluteMap>) {
        self.absolute = maps;
    }

    pub fn absolute_devices(&self) -> Vec<lince_stage::host::AbsoluteDevice> {
        self.devices
            .iter()
            .filter(|(_, caps)| caps.touch || caps.tablet_tool || caps.tablet_pad)
            .map(|(identity, caps)| lince_stage::host::AbsoluteDevice {
                identity: identity.clone(),
                touch: caps.touch,
                tablet: caps.tablet_tool || caps.tablet_pad,
            })
            .collect()
    }

    fn device_point(
        &self,
        layout: &Layout,
        device: u64,
        norm: [f64; 2],
    ) -> Option<(OutputId, [f64; 2])> {
        let Some(map) = self.absolute.iter().find(|m| m.device == device) else {
            return self.absolute_point(layout, norm);
        };
        let norm = map.preference.calibrated(norm);
        match map.output.and_then(|id| layout.output(id)) {
            Some(o) => Some((o.id, o.to_device(o.at_normalized(norm)))),
            None => self.absolute_point(layout, norm),
        }
    }

    fn button(
        &mut self,
        layout: &Layout,
        button: u32,
        pressed: bool,
        t: Ns,
        out: &mut Vec<HostEvent>,
    ) {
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

    pub fn handle(
        &mut self,
        ev: &RawInput,
        layout: &Layout,
        out: &mut Vec<HostEvent>,
        actions: &mut Vec<SeatAction>,
    ) {
        match *ev {
            RawInput::Key {
                code,
                pressed,
                seat_count,
                t,
            } => {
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
                    if !self.held.contains(&code) {
                        self.counts.duplicate_keys += 1;
                        return;
                    }
                    self.held.retain(|&k| k != code);
                }
                self.counts.keys += 1;
                out.push(HostEvent::Key {
                    code,
                    pressed,
                    t_dev: t,
                });
            }
            RawInput::Motion { delta, unaccel, t } => {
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
            RawInput::Button {
                button,
                pressed,
                seat_count,
                t,
            } => {
                if (pressed && seat_count != 1) || (!pressed && seat_count != 0) {
                    return;
                }
                self.counts.buttons += 1;
                self.button(layout, button, pressed, t, out);
            }
            RawInput::Scroll {
                source,
                value,
                v120,
                natural,
                t,
            } => {
                let mut frame = AxisFrame {
                    source: AxisSource::Wheel,
                    delta: [0.0; 2],
                    steps: [0.0; 2],
                    stop: [false; 2],
                    inverted: natural,
                };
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
                        ScrollSource::Finger | ScrollSource::Continuous => {
                            frame.stop[axis] = v == 0.0
                        }
                    }
                }
                self.counts.scrolls += 1;
                self.pointer_event(layout, PointerCtl::Axis(frame), t, out);
            }
            RawInput::TouchDown {
                device,
                slot,
                norm,
                t,
            } => {
                self.counts.touch += 1;
                if let Some((output, pos)) = self.device_point(layout, device, norm) {
                    self.touches.retain(|(id, ..)| *id != slot);
                    self.touches.push((slot, output, pos));
                    out.push(HostEvent::Touch {
                        output,
                        id: slot,
                        phase: TouchPhase::Down,
                        pos,
                        t_dev: t,
                    });
                }
            }
            RawInput::TouchMotion {
                device,
                slot,
                norm,
                t,
            } => {
                self.counts.touch += 1;
                let point = self.device_point(layout, device, norm);
                if let (Some(entry), Some((output, pos))) =
                    (self.touches.iter_mut().find(|(id, ..)| *id == slot), point)
                {
                    *entry = (slot, output, pos);
                    out.push(HostEvent::Touch {
                        output,
                        id: slot,
                        phase: TouchPhase::Motion,
                        pos,
                        t_dev: t,
                    });
                }
            }
            RawInput::TouchUp { slot, t } => {
                self.counts.touch += 1;
                if let Some(i) = self.touches.iter().position(|(id, ..)| *id == slot) {
                    let (_, output, pos) = self.touches.swap_remove(i);
                    out.push(HostEvent::Touch {
                        output,
                        id: slot,
                        phase: TouchPhase::Up,
                        pos,
                        t_dev: t,
                    });
                }
            }
            RawInput::TouchCancel { t } => {
                self.counts.touch += 1;
                if let Some(&(id, output, pos)) = self.touches.first() {
                    out.push(HostEvent::Touch {
                        output,
                        id,
                        phase: TouchPhase::Cancel,
                        pos,
                        t_dev: t,
                    });
                }
                self.touches.clear();
            }
            RawInput::TouchFrame { .. } => out.push(HostEvent::TouchFrame),
            RawInput::Tablet {
                device,
                tool,
                norm,
                proximity,
                tip,
                pressure,
                tilt,
                rotation,
                t,
            } => {
                self.counts.tablet += 1;
                if let Some((output, pos)) = self.device_point(layout, device, norm) {
                    self.tools.retain(|(id, ..)| *id != tool);
                    if proximity != Some(false) {
                        self.tools.push((tool, output, pos));
                    }
                    out.push(HostEvent::Tablet {
                        output,
                        tool,
                        proximity,
                        tip,
                        pos,
                        pressure: pressure as f32,
                        tilt: [tilt[0] as f32, tilt[1] as f32],
                        rotation: rotation as f32,
                        t_dev: t,
                    });
                }
            }
            RawInput::TabletButton {
                device,
                tool,
                button,
                pressed,
                t,
            } => {
                self.counts.tablet += 1;
                let sent = self
                    .absolute
                    .iter()
                    .find(|m| m.device == device)
                    .map_or(button, |m| m.preference.button(button));
                match (
                    tool_pointer_button(sent),
                    self.tools.iter().find(|(id, ..)| *id == tool),
                ) {
                    (Some(button), Some(&(_, output, pos))) => {
                        let kind = if pressed {
                            PointerCtl::Press { button }
                        } else {
                            PointerCtl::Release { button }
                        };
                        out.push(HostEvent::Pointer {
                            output,
                            pos,
                            kind,
                            t_dev: t,
                        });
                    }
                    _ => self.counts.dropped += 1,
                }
            }
            RawInput::Gesture {
                kind,
                phase,
                fingers,
                delta,
                scale,
                rotation,
                t,
            } => {
                let d = [delta[0] as f32, delta[1] as f32];
                let g = match (kind, phase) {
                    (GestureKind::Swipe, GesturePhase::Begin) => PadGesture::SwipeBegin { fingers },
                    (GestureKind::Swipe, GesturePhase::Update) => {
                        PadGesture::SwipeUpdate { delta: d }
                    }
                    (GestureKind::Swipe, GesturePhase::End { cancelled }) => {
                        PadGesture::SwipeEnd { cancelled }
                    }
                    (GestureKind::Pinch, GesturePhase::Begin) => PadGesture::PinchBegin { fingers },
                    (GestureKind::Pinch, GesturePhase::Update) => PadGesture::PinchUpdate {
                        delta: d,
                        scale: scale as f32,
                        rotation: rotation as f32,
                    },
                    (GestureKind::Pinch, GesturePhase::End { cancelled }) => {
                        PadGesture::PinchEnd { cancelled }
                    }
                    (GestureKind::Hold, GesturePhase::Begin) => PadGesture::HoldBegin { fingers },
                    (GestureKind::Hold, GesturePhase::End { cancelled }) => {
                        PadGesture::HoldEnd { cancelled }
                    }
                    (GestureKind::Hold, GesturePhase::Update) => return,
                };
                self.counts.gestures += 1;
                self.pointer_event(layout, PointerCtl::Gesture(g), t, out);
            }
            RawInput::Switch {
                kind: SwitchKind::Lid,
                on,
                ..
            } => out.push(HostEvent::Lid { closed: on }),
            RawInput::Switch { .. } => self.counts.dropped += 1,
            RawInput::DeviceAdded {
                ref identity, caps, ..
            } => self.devices.push((identity.clone(), caps)),
            RawInput::DeviceRemoved { ref identity, .. } => {
                if let Some(at) = self.devices.iter().position(|(known, _)| known == identity) {
                    self.devices.remove(at);
                }
            }
        }
    }

    pub fn release_all(&mut self, layout: &Layout, t: Ns, out: &mut Vec<HostEvent>) {
        if !self.held.is_empty() || !self.kept.is_empty() {
            out.push(HostEvent::KeyboardLeft);
        }
        self.held.clear();
        self.kept.clear();
        for b in std::mem::take(&mut self.buttons) {
            self.pointer_event(layout, PointerCtl::Release { button: b }, t, out);
        }
        self.touches.clear();
    }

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
        Layout::arrange(&[
            Placed {
                id: 0,
                size: (1366, 768),
                scale: 1.0,
                position: None,
            },
            Placed {
                id: 1,
                size: (1920, 1080),
                scale: 1.0,
                position: None,
            },
        ])
    }

    fn seat() -> SeatInput {
        SeatInput::new(true, true)
    }

    fn key(code: u32, pressed: bool) -> RawInput {
        RawInput::Key {
            code,
            pressed,
            seat_count: u32::from(pressed),
            t: 1_000,
        }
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
        assert_eq!(
            out,
            vec![
                HostEvent::Key {
                    code: 30,
                    pressed: true,
                    t_dev: 1_000
                },
                HostEvent::Key {
                    code: 30,
                    pressed: false,
                    t_dev: 1_000
                }
            ]
        );
        assert!(act.is_empty());
    }

    #[test]
    fn a_key_held_on_two_keyboards_is_pressed_and_released_once() {
        let mut s = seat();
        let evs = [
            RawInput::Key {
                code: 42,
                pressed: true,
                seat_count: 1,
                t: 1,
            },
            RawInput::Key {
                code: 42,
                pressed: true,
                seat_count: 2,
                t: 2,
            },
            RawInput::Key {
                code: 42,
                pressed: false,
                seat_count: 1,
                t: 3,
            },
            RawInput::Key {
                code: 42,
                pressed: false,
                seat_count: 0,
                t: 4,
            },
        ];
        let (out, _) = run(&mut s, &evs);
        assert_eq!(
            out,
            vec![
                HostEvent::Key {
                    code: 42,
                    pressed: true,
                    t_dev: 1
                },
                HostEvent::Key {
                    code: 42,
                    pressed: false,
                    t_dev: 4
                }
            ]
        );
        assert_eq!(s.counts.duplicate_keys, 2);
    }

    #[test]
    fn ctrl_alt_f_keys_switch_terminals_and_the_stage_never_sees_the_f_key() {
        let mut s = seat();
        let evs = [
            key(keys::LEFTCTRL, true),
            key(keys::LEFTALT, true),
            key(keys::F1 + 1, true),
            key(keys::F1 + 1, false),
            key(keys::LEFTALT, false),
            key(keys::LEFTCTRL, false),
        ];
        let (out, act) = run(&mut s, &evs);
        assert_eq!(act, vec![SeatAction::SwitchVt(2)]);
        let codes: Vec<(u32, bool)> = out
            .iter()
            .filter_map(|e| {
                if let HostEvent::Key { code, pressed, .. } = e {
                    Some((*code, *pressed))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            codes,
            vec![
                (keys::LEFTCTRL, true),
                (keys::LEFTALT, true),
                (keys::LEFTALT, false),
                (keys::LEFTCTRL, false)
            ]
        );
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
        let mut s = SeatInput::new(false, true);
        let (_, act) = run(
            &mut s,
            &[
                key(keys::LEFTCTRL, true),
                key(keys::RIGHTALT, true),
                key(keys::F1, true),
            ],
        );
        assert!(act.is_empty());
    }

    #[test]
    fn ctrl_alt_backspace_asks_to_end() {
        let mut s = seat();
        let (out, act) = run(
            &mut s,
            &[
                key(keys::LEFTCTRL, true),
                key(keys::LEFTALT, true),
                key(keys::BACKSPACE, true),
            ],
        );
        assert_eq!(act, vec![SeatAction::Exit]);
        assert_eq!(out.last(), Some(&HostEvent::Close));
    }

    #[test]
    fn relative_motion_moves_across_outputs_in_device_px_with_its_deltas() {
        let mut s = seat();
        s.pointer = [1360.0, 10.0];
        let (out, _) = run(
            &mut s,
            &[RawInput::Motion {
                delta: [10.0, 2.0],
                unaccel: [8.0, 1.5],
                t: 7,
            }],
        );
        assert_eq!(
            out,
            vec![HostEvent::Pointer {
                output: 1,
                pos: [4.0, 12.0],
                kind: PointerCtl::Relative {
                    delta: [10.0, 2.0],
                    unaccel: [8.0, 1.5]
                },
                t_dev: 7
            }]
        );
    }

    #[test]
    fn buttons_are_paired_and_deduplicated() {
        let mut s = seat();
        s.pointer = [10.0, 10.0];
        let evs = [
            RawInput::Button {
                button: 0x110,
                pressed: true,
                seat_count: 1,
                t: 1,
            },
            RawInput::Button {
                button: 0x110,
                pressed: true,
                seat_count: 2,
                t: 2,
            },
            RawInput::Button {
                button: 0x110,
                pressed: false,
                seat_count: 1,
                t: 3,
            },
            RawInput::Button {
                button: 0x110,
                pressed: false,
                seat_count: 0,
                t: 4,
            },
        ];
        let (out, _) = run(&mut s, &evs);
        assert_eq!(
            out,
            vec![
                HostEvent::Pointer {
                    output: 0,
                    pos: [10.0, 10.0],
                    kind: PointerCtl::Press { button: 0x110 },
                    t_dev: 1
                },
                HostEvent::Pointer {
                    output: 0,
                    pos: [10.0, 10.0],
                    kind: PointerCtl::Release { button: 0x110 },
                    t_dev: 4
                },
            ]
        );
    }

    #[test]
    fn scroll_frames_keep_source_steps_stops_and_direction() {
        let mut s = seat();
        s.pointer = [5.0, 5.0];
        let wheel = RawInput::Scroll {
            source: ScrollSource::Wheel,
            value: [None, Some(15.0)],
            v120: [0.0, 120.0],
            natural: false,
            t: 1,
        };
        let hires = RawInput::Scroll {
            source: ScrollSource::Wheel,
            value: [None, Some(-3.75)],
            v120: [0.0, -30.0],
            natural: false,
            t: 2,
        };
        let finger = RawInput::Scroll {
            source: ScrollSource::Finger,
            value: [Some(2.5), Some(0.0)],
            v120: [0.0; 2],
            natural: true,
            t: 3,
        };
        let (out, _) = run(&mut s, &[wheel, hires, finger]);
        let frames: Vec<AxisFrame> = out
            .iter()
            .filter_map(|e| {
                if let HostEvent::Pointer {
                    kind: PointerCtl::Axis(f),
                    ..
                } = e
                {
                    Some(*f)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            frames[0],
            AxisFrame {
                source: AxisSource::Wheel,
                delta: [0.0, 15.0],
                steps: [0.0, 1.0],
                stop: [false; 2],
                inverted: false
            }
        );
        assert_eq!(
            frames[1].steps,
            [0.0, -0.25],
            "a high-resolution wheel gives fractional steps"
        );
        assert_eq!(
            frames[2],
            AxisFrame {
                source: AxisSource::Finger,
                delta: [2.5, 0.0],
                steps: [0.0; 2],
                stop: [false, true],
                inverted: true
            }
        );
    }

    #[test]
    fn touch_points_reach_the_stage_on_the_absolute_output_with_their_slots() {
        let mut s = seat();
        s.absolute_output = Some(0);
        let evs = [
            RawInput::TouchDown {
                device: 0,
                slot: 0,
                norm: [0.5, 0.5],
                t: 1,
            },
            RawInput::TouchDown {
                device: 0,
                slot: 1,
                norm: [0.25, 0.25],
                t: 2,
            },
            RawInput::TouchFrame { t: 2 },
            RawInput::TouchMotion {
                device: 0,
                slot: 1,
                norm: [0.5, 0.75],
                t: 3,
            },
            RawInput::TouchUp { slot: 0, t: 4 },
            RawInput::TouchCancel { t: 5 },
        ];
        let (out, _) = run(&mut s, &evs);
        assert_eq!(
            out,
            vec![
                HostEvent::Touch {
                    output: 0,
                    id: 0,
                    phase: TouchPhase::Down,
                    pos: [683.0, 384.0],
                    t_dev: 1
                },
                HostEvent::Touch {
                    output: 0,
                    id: 1,
                    phase: TouchPhase::Down,
                    pos: [341.5, 192.0],
                    t_dev: 2
                },
                HostEvent::TouchFrame,
                HostEvent::Touch {
                    output: 0,
                    id: 1,
                    phase: TouchPhase::Motion,
                    pos: [683.0, 576.0],
                    t_dev: 3
                },
                HostEvent::Touch {
                    output: 0,
                    id: 0,
                    phase: TouchPhase::Up,
                    pos: [683.0, 384.0],
                    t_dev: 4
                },
                HostEvent::Touch {
                    output: 0,
                    id: 1,
                    phase: TouchPhase::Cancel,
                    pos: [683.0, 576.0],
                    t_dev: 5
                },
            ]
        );
        assert_eq!(s.pointer, [0.0, 0.0]);
        let (out, _) = run(
            &mut s,
            &[RawInput::TouchMotion {
                device: 0,
                slot: 7,
                norm: [0.5, 0.5],
                t: 6,
            }],
        );
        assert!(out.is_empty());
    }

    #[test]
    fn tablet_tools_reach_the_stage_with_pressure_tilt_and_rotation() {
        let mut s = seat();
        s.absolute_output = Some(1);
        let evs = [
            RawInput::Tablet {
                device: 0,
                tool: 9,
                norm: [0.5, 0.5],
                proximity: Some(true),
                tip: None,
                pressure: 0.0,
                tilt: [0.0, 0.0],
                rotation: 0.0,
                t: 1,
            },
            RawInput::Tablet {
                device: 0,
                tool: 9,
                norm: [0.5, 0.5],
                proximity: None,
                tip: Some(true),
                pressure: 0.25,
                tilt: [10.0, -5.0],
                rotation: 90.0,
                t: 2,
            },
            RawInput::TabletButton {
                device: 0,
                tool: 9,
                button: 0x14b,
                pressed: true,
                t: 3,
            },
            RawInput::TabletButton {
                device: 0,
                tool: 9,
                button: 0x150,
                pressed: true,
                t: 4,
            },
        ];
        let (out, _) = run(&mut s, &evs);
        assert_eq!(out.len(), 3);
        assert_eq!(
            out[2],
            HostEvent::Pointer {
                output: 1,
                pos: [960.0, 540.0],
                kind: PointerCtl::Press { button: 0x111 },
                t_dev: 3
            }
        );
        assert_eq!(
            out[0],
            HostEvent::Tablet {
                output: 1,
                tool: 9,
                proximity: Some(true),
                tip: None,
                pos: [960.0, 540.0],
                pressure: 0.0,
                tilt: [0.0, 0.0],
                rotation: 0.0,
                t_dev: 1
            }
        );
        assert_eq!(
            out[1],
            HostEvent::Tablet {
                output: 1,
                tool: 9,
                proximity: None,
                tip: Some(true),
                pos: [960.0, 540.0],
                pressure: 0.25,
                tilt: [10.0, -5.0],
                rotation: 90.0,
                t_dev: 2
            }
        );
        assert_eq!(s.counts.dropped, 1);
    }

    #[test]
    fn a_devices_preference_chooses_its_output_its_calibration_and_its_buttons() {
        use lince_stage::host::AbsolutePreference;
        let mut s = seat();
        s.absolute_output = Some(0);
        let pen = device_key(&device_identity("Wacom One Pen", 0x056a, 0x037a));
        let preference = AbsolutePreference {
            output: Some("DP-1".into()),
            calibration: Some([-1.0, 0.0, 1.0, 0.0, -1.0, 1.0]),
            buttons: [(0x14b, 0x112)].into_iter().collect(),
        };
        s.set_absolute(vec![AbsoluteMap {
            device: pen,
            output: Some(1),
            preference,
        }]);
        let evs = [
            RawInput::Tablet {
                device: pen,
                tool: 3,
                norm: [0.25, 0.25],
                proximity: Some(true),
                tip: None,
                pressure: 0.0,
                tilt: [0.0, 0.0],
                rotation: 0.0,
                t: 1,
            },
            RawInput::TabletButton {
                device: pen,
                tool: 3,
                button: 0x14b,
                pressed: true,
                t: 2,
            },
            RawInput::TouchDown {
                device: 77,
                slot: 0,
                norm: [0.5, 0.5],
                t: 3,
            },
            RawInput::Tablet {
                device: pen,
                tool: 3,
                norm: [0.25, 0.25],
                proximity: Some(false),
                tip: None,
                pressure: 0.0,
                tilt: [0.0, 0.0],
                rotation: 0.0,
                t: 4,
            },
            RawInput::TabletButton {
                device: pen,
                tool: 3,
                button: 0x14b,
                pressed: false,
                t: 5,
            },
        ];
        let (out, _) = run(&mut s, &evs);
        assert_eq!(
            out[0],
            HostEvent::Tablet {
                output: 1,
                tool: 3,
                proximity: Some(true),
                tip: None,
                pos: [1440.0, 810.0],
                pressure: 0.0,
                tilt: [0.0, 0.0],
                rotation: 0.0,
                t_dev: 1
            }
        );
        assert_eq!(
            out[1],
            HostEvent::Pointer {
                output: 1,
                pos: [1440.0, 810.0],
                kind: PointerCtl::Press { button: 0x112 },
                t_dev: 2
            }
        );
        assert_eq!(
            out[2],
            HostEvent::Touch {
                output: 0,
                id: 0,
                phase: TouchPhase::Down,
                pos: [683.0, 384.0],
                t_dev: 3
            },
            "no preference: the absolute output"
        );
        assert_eq!(out.len(), 4, "a button of a tool out of reach is dropped");
        assert_eq!(s.counts.dropped, 1);
        assert_ne!(device_key("a 0001:0002"), device_key("a 0001:0003"));
        assert_eq!(
            device_key_of("Wacom One Pen", 0x056a, 0x037a),
            pen,
            "the key of the parts is the key of the identity"
        );
        assert_eq!(
            (
                tool_pointer_button(0x14c),
                tool_pointer_button(0x110),
                tool_pointer_button(0x150)
            ),
            (Some(0x112), Some(0x110), None)
        );
    }

    #[test]
    fn losing_the_session_releases_held_keys_and_buttons() {
        let mut s = seat();
        s.pointer = [5.0, 5.0];
        run(
            &mut s,
            &[
                key(30, true),
                RawInput::Button {
                    button: 0x111,
                    pressed: true,
                    seat_count: 1,
                    t: 1,
                },
            ],
        );
        let mut out = Vec::new();
        s.release_all(&layout(), 9, &mut out);
        assert_eq!(
            out,
            vec![
                HostEvent::KeyboardLeft,
                HostEvent::Pointer {
                    output: 0,
                    pos: [5.0, 5.0],
                    kind: PointerCtl::Release { button: 0x111 },
                    t_dev: 9
                }
            ]
        );
        let (out, _) = run(&mut s, &[key(30, false)]);
        assert!(out.is_empty());
    }

    #[test]
    fn touchpad_gestures_reach_the_stage_at_the_pointer() {
        let mut s = seat();
        s.pointer = [100.0, 50.0];
        let g = |kind, phase, fingers, delta, scale, rotation, t| RawInput::Gesture {
            kind,
            phase,
            fingers,
            delta,
            scale,
            rotation,
            t,
        };
        let evs = [
            g(
                GestureKind::Pinch,
                GesturePhase::Begin,
                2,
                [0.0; 2],
                1.0,
                0.0,
                1,
            ),
            g(
                GestureKind::Pinch,
                GesturePhase::Update,
                2,
                [1.5, -2.0],
                1.25,
                3.0,
                2,
            ),
            g(
                GestureKind::Pinch,
                GesturePhase::End { cancelled: false },
                2,
                [0.0; 2],
                1.25,
                0.0,
                3,
            ),
            g(
                GestureKind::Swipe,
                GesturePhase::Begin,
                3,
                [0.0; 2],
                1.0,
                0.0,
                4,
            ),
            g(
                GestureKind::Hold,
                GesturePhase::End { cancelled: true },
                2,
                [0.0; 2],
                1.0,
                0.0,
                5,
            ),
        ];
        let (out, _) = run(&mut s, &evs);
        let gs: Vec<PadGesture> = out
            .iter()
            .filter_map(|e| {
                if let HostEvent::Pointer {
                    kind: PointerCtl::Gesture(g),
                    output: 0,
                    pos: [100.0, 50.0],
                    ..
                } = e
                {
                    Some(*g)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            gs,
            vec![
                PadGesture::PinchBegin { fingers: 2 },
                PadGesture::PinchUpdate {
                    delta: [1.5, -2.0],
                    scale: 1.25,
                    rotation: 3.0
                },
                PadGesture::PinchEnd { cancelled: false },
                PadGesture::SwipeBegin { fingers: 3 },
                PadGesture::HoldEnd { cancelled: true },
            ]
        );
    }

    #[test]
    fn the_lid_reaches_the_stage_and_tablet_mode_is_counted() {
        let mut s = seat();
        let (out, _) = run(
            &mut s,
            &[
                RawInput::Switch {
                    kind: SwitchKind::Lid,
                    on: true,
                    t: 2,
                },
                RawInput::Switch {
                    kind: SwitchKind::Lid,
                    on: false,
                    t: 3,
                },
                RawInput::Switch {
                    kind: SwitchKind::TabletMode,
                    on: true,
                    t: 4,
                },
            ],
        );
        assert_eq!(
            out,
            vec![
                HostEvent::Lid { closed: true },
                HostEvent::Lid { closed: false }
            ]
        );
        assert_eq!(s.counts.dropped, 1);
    }
}
