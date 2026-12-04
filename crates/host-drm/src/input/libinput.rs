//! The real input source: libinput over udev on the session's seat, devices opened through the
//! session, every event turned into [`RawInput`] (plain data the seat's rules are tested on), and
//! the configured acceleration, natural scrolling and tapping applied to each device as it
//! appears.

use super::{DeviceCaps, GestureKind, GesturePhase, RawInput, ScrollSource, SwitchKind};
use crate::config::{AccelProfile, InputConfig};
use crate::session::DeviceAccess;
use input::event::gesture::{
    GestureEndEvent, GestureEvent, GestureEventCoordinates, GestureEventTrait, GestureHoldEvent,
    GesturePinchEvent, GesturePinchEventTrait, GestureSwipeEvent,
};
use input::event::keyboard::{KeyState, KeyboardEvent, KeyboardEventTrait};
use input::event::pointer::{
    Axis, ButtonState, PointerEvent, PointerEventTrait, PointerScrollEvent,
};
use input::event::switch::{Switch, SwitchEvent, SwitchEventTrait, SwitchState};
use input::event::tablet_tool::{ProximityState, TabletToolEvent, TabletToolEventTrait, TipState};
use input::event::touch::{TouchEvent, TouchEventPosition, TouchEventSlot, TouchEventTrait};
use input::event::{DeviceEvent, EventTrait};
use input::{DeviceCapability, LibinputInterface};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::rc::Rc;

/// Where input comes from: libinput, or a scripted source in tests.
pub trait InputSource {
    /// The fd that becomes readable when events wait.
    fn fd(&self) -> Option<BorrowedFd<'_>>;
    /// Reads every waiting event, without blocking.
    fn dispatch(&mut self, out: &mut Vec<RawInput>) -> io::Result<()>;
    /// Closes every device (the session is paused).
    fn suspend(&mut self);
    /// Reopens the devices (the session is back).
    fn resume(&mut self) -> io::Result<()>;
    /// The keyboard LEDs (P-8), on every keyboard and on keyboards that appear later.
    fn set_leds(&mut self, _caps: bool, _num: bool, _scroll: bool) {}
}

/// Positions are read on this grid and divided back: libinput maps a device's range onto a
/// given size; 0…1 lets the seat pick the output.
const GRID: u32 = 1 << 16;

struct Interface(Rc<dyn DeviceAccess>);

impl LibinputInterface for Interface {
    fn open_restricted(&mut self, path: &Path, _flags: i32) -> Result<OwnedFd, i32> {
        self.0.open(path).map_err(|e| e.raw_os_error().unwrap_or(5))
    }

    fn close_restricted(&mut self, fd: OwnedFd) {
        self.0.close(fd);
    }
}

/// libinput on the seat.
pub struct Libinput {
    li: input::Libinput,
    cfg: InputConfig,
    suspended: bool,
    /// The keyboards, for their LEDs.
    keyboards: Vec<input::Device>,
    leds: input::Led,
}

impl std::fmt::Debug for Libinput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Libinput")
            .field("suspended", &self.suspended)
            .finish()
    }
}

impl Libinput {
    /// A udev context assigned to `seat` (devices open through `access` when they appear).
    pub fn new(access: Rc<dyn DeviceAccess>, seat: &str, cfg: InputConfig) -> io::Result<Libinput> {
        let mut li = input::Libinput::new_with_udev(Interface(access));
        li.udev_assign_seat(seat)
            .map_err(|()| io::Error::other(format!("libinput could not take seat {seat}")))?;
        Ok(Libinput {
            li,
            cfg,
            suspended: false,
            keyboards: Vec::new(),
            leds: input::Led::empty(),
        })
    }
}

/// Applies the configuration to a device that just appeared. Settings a device lacks are
/// skipped.
fn configure(dev: &mut input::Device, cfg: &InputConfig) {
    if dev.config_accel_is_available() {
        if let Some(p) = cfg.accel_profile {
            let _ = dev.config_accel_set_profile(match p {
                AccelProfile::Flat => input::AccelProfile::Flat,
                AccelProfile::Adaptive => input::AccelProfile::Adaptive,
            });
        }
        if let Some(s) = cfg.accel_speed {
            let _ = dev.config_accel_set_speed(s);
        }
    }
    let touchpad = dev.config_tap_finger_count() > 0;
    if dev.config_scroll_has_natural_scroll() {
        let want = if touchpad {
            cfg.natural_scroll
        } else {
            cfg.natural_scroll_mouse
        };
        if let Some(w) = want {
            let _ = dev.config_scroll_set_natural_scroll_enabled(w);
        }
    }
    if touchpad {
        if let Some(t) = cfg.tap {
            let _ = dev.config_tap_set_enabled(t);
        }
        if let Some(t) = cfg.tap_drag {
            let _ = dev.config_tap_set_drag_enabled(t);
        }
    }
    if let (true, Some(l)) = (dev.config_left_handed_is_available(), cfg.left_handed) {
        let _ = dev.config_left_handed_set(l);
    }
    if let (true, Some(d)) = (dev.config_dwt_is_available(), cfg.dwt) {
        let _ = dev.config_dwt_set_enabled(d);
    }
    if let (true, Some(m)) = (
        dev.config_middle_emulation_is_available(),
        cfg.middle_emulation,
    ) {
        let _ = dev.config_middle_emulation_set_enabled(m);
    }
}

fn caps_of(dev: &input::Device) -> DeviceCaps {
    DeviceCaps {
        keyboard: dev.has_capability(DeviceCapability::Keyboard),
        pointer: dev.has_capability(DeviceCapability::Pointer),
        touch: dev.has_capability(DeviceCapability::Touch),
        tablet_tool: dev.has_capability(DeviceCapability::TabletTool),
        tablet_pad: dev.has_capability(DeviceCapability::TabletPad),
        gesture: dev.has_capability(DeviceCapability::Gesture),
        switch: dev.has_capability(DeviceCapability::Switch),
    }
}

fn us(t: u64) -> u64 {
    t.saturating_mul(1000)
}

fn axes<E: PointerScrollEvent>(e: &E) -> [Option<f64>; 2] {
    let h = e
        .has_axis(Axis::Horizontal)
        .then(|| e.scroll_value(Axis::Horizontal));
    let v = e
        .has_axis(Axis::Vertical)
        .then(|| e.scroll_value(Axis::Vertical));
    [h, v]
}

/// The key of an event's device, for its preferences (`device_key_of`).
fn key(dev: &input::Device) -> u64 {
    super::device_key_of(dev.name(), dev.id_vendor(), dev.id_product())
}

/// A device's identity, as its preference is saved under (`device_identity`).
fn identity(dev: &input::Device) -> String {
    super::device_identity(dev.name(), dev.id_vendor(), dev.id_product())
}

fn norm(x: f64, y: f64) -> [f64; 2] {
    [x / f64::from(GRID), y / f64::from(GRID)]
}

/// One libinput event as plain data; `None` for events the host does not use (the deprecated
/// axis event that duplicates the scroll events, tablet pads).
pub fn convert(event: input::Event, cfg: &InputConfig) -> Option<RawInput> {
    use input::Event as E;
    Some(match event {
        E::Device(DeviceEvent::Added(e)) => {
            let mut dev = e.device();
            configure(&mut dev, cfg);
            RawInput::DeviceAdded {
                name: dev.name().to_string(),
                identity: identity(&dev),
                caps: caps_of(&dev),
            }
        }
        E::Device(DeviceEvent::Removed(e)) => {
            let dev = e.device();
            RawInput::DeviceRemoved {
                name: dev.name().to_string(),
                identity: identity(&dev),
            }
        }
        E::Keyboard(KeyboardEvent::Key(k)) => RawInput::Key {
            code: k.key(),
            pressed: k.key_state() == KeyState::Pressed,
            seat_count: k.seat_key_count(),
            t: us(k.time_usec()),
        },
        E::Pointer(PointerEvent::Motion(m)) => RawInput::Motion {
            delta: [m.dx(), m.dy()],
            unaccel: [m.dx_unaccelerated(), m.dy_unaccelerated()],
            t: us(m.time_usec()),
        },
        E::Pointer(PointerEvent::MotionAbsolute(m)) => RawInput::MotionAbsolute {
            norm: norm(
                m.absolute_x_transformed(GRID),
                m.absolute_y_transformed(GRID),
            ),
            t: us(m.time_usec()),
        },
        E::Pointer(PointerEvent::Button(b)) => RawInput::Button {
            button: b.button(),
            pressed: b.button_state() == ButtonState::Pressed,
            seat_count: b.seat_button_count(),
            t: us(b.time_usec()),
        },
        E::Pointer(PointerEvent::ScrollWheel(s)) => {
            let v120 = [
                s.scroll_value_v120(Axis::Horizontal),
                s.scroll_value_v120(Axis::Vertical),
            ];
            let natural = s.device().config_scroll_natural_scroll_enabled();
            RawInput::Scroll {
                source: ScrollSource::Wheel,
                value: axes(&s),
                v120,
                natural,
                t: us(s.time_usec()),
            }
        }
        E::Pointer(PointerEvent::ScrollFinger(s)) => {
            let natural = s.device().config_scroll_natural_scroll_enabled();
            RawInput::Scroll {
                source: ScrollSource::Finger,
                value: axes(&s),
                v120: [0.0; 2],
                natural,
                t: us(s.time_usec()),
            }
        }
        E::Pointer(PointerEvent::ScrollContinuous(s)) => {
            let natural = s.device().config_scroll_natural_scroll_enabled();
            RawInput::Scroll {
                source: ScrollSource::Continuous,
                value: axes(&s),
                v120: [0.0; 2],
                natural,
                t: us(s.time_usec()),
            }
        }
        E::Touch(TouchEvent::Down(d)) => RawInput::TouchDown {
            device: key(&d.device()),
            slot: d.seat_slot(),
            norm: norm(d.x_transformed(GRID), d.y_transformed(GRID)),
            t: us(d.time_usec()),
        },
        E::Touch(TouchEvent::Motion(m)) => RawInput::TouchMotion {
            device: key(&m.device()),
            slot: m.seat_slot(),
            norm: norm(m.x_transformed(GRID), m.y_transformed(GRID)),
            t: us(m.time_usec()),
        },
        E::Touch(TouchEvent::Up(u)) => RawInput::TouchUp {
            slot: u.seat_slot(),
            t: us(u.time_usec()),
        },
        E::Touch(TouchEvent::Cancel(c)) => RawInput::TouchCancel {
            t: us(c.time_usec()),
        },
        E::Touch(TouchEvent::Frame(f)) => RawInput::TouchFrame {
            t: us(f.time_usec()),
        },
        E::Gesture(g) => gesture(g)?,
        E::Tablet(t) => tablet(t)?,
        E::Switch(SwitchEvent::Toggle(s)) => {
            let kind = match s.switch()? {
                Switch::Lid => SwitchKind::Lid,
                Switch::TabletMode => SwitchKind::TabletMode,
                _ => return None,
            };
            RawInput::Switch {
                kind,
                on: s.switch_state() == SwitchState::On,
                t: us(s.time_usec()),
            }
        }
        _ => return None,
    })
}

fn gesture(g: GestureEvent) -> Option<RawInput> {
    let fingers = |n: i32| n.max(0) as u32;
    Some(match g {
        GestureEvent::Swipe(GestureSwipeEvent::Begin(e)) => RawInput::Gesture {
            kind: GestureKind::Swipe,
            phase: GesturePhase::Begin,
            fingers: fingers(e.finger_count()),
            delta: [0.0; 2],
            scale: 1.0,
            rotation: 0.0,
            t: us(e.time_usec()),
        },
        GestureEvent::Swipe(GestureSwipeEvent::Update(e)) => RawInput::Gesture {
            kind: GestureKind::Swipe,
            phase: GesturePhase::Update,
            fingers: fingers(e.finger_count()),
            delta: [e.dx(), e.dy()],
            scale: 1.0,
            rotation: 0.0,
            t: us(e.time_usec()),
        },
        GestureEvent::Swipe(GestureSwipeEvent::End(e)) => RawInput::Gesture {
            kind: GestureKind::Swipe,
            phase: GesturePhase::End {
                cancelled: e.cancelled(),
            },
            fingers: fingers(e.finger_count()),
            delta: [0.0; 2],
            scale: 1.0,
            rotation: 0.0,
            t: us(e.time_usec()),
        },
        GestureEvent::Pinch(GesturePinchEvent::Begin(e)) => RawInput::Gesture {
            kind: GestureKind::Pinch,
            phase: GesturePhase::Begin,
            fingers: fingers(e.finger_count()),
            delta: [0.0; 2],
            scale: e.scale(),
            rotation: 0.0,
            t: us(e.time_usec()),
        },
        GestureEvent::Pinch(GesturePinchEvent::Update(e)) => RawInput::Gesture {
            kind: GestureKind::Pinch,
            phase: GesturePhase::Update,
            fingers: fingers(e.finger_count()),
            delta: [e.dx(), e.dy()],
            scale: e.scale(),
            rotation: e.angle_delta(),
            t: us(e.time_usec()),
        },
        GestureEvent::Pinch(GesturePinchEvent::End(e)) => RawInput::Gesture {
            kind: GestureKind::Pinch,
            phase: GesturePhase::End {
                cancelled: e.cancelled(),
            },
            fingers: fingers(e.finger_count()),
            delta: [0.0; 2],
            scale: e.scale(),
            rotation: 0.0,
            t: us(e.time_usec()),
        },
        GestureEvent::Hold(GestureHoldEvent::Begin(e)) => RawInput::Gesture {
            kind: GestureKind::Hold,
            phase: GesturePhase::Begin,
            fingers: fingers(e.finger_count()),
            delta: [0.0; 2],
            scale: 1.0,
            rotation: 0.0,
            t: us(e.time_usec()),
        },
        GestureEvent::Hold(GestureHoldEvent::End(e)) => RawInput::Gesture {
            kind: GestureKind::Hold,
            phase: GesturePhase::End {
                cancelled: e.cancelled(),
            },
            fingers: fingers(e.finger_count()),
            delta: [0.0; 2],
            scale: 1.0,
            rotation: 0.0,
            t: us(e.time_usec()),
        },
        _ => return None,
    })
}

fn tablet(t: TabletToolEvent) -> Option<RawInput> {
    Some(match t {
        TabletToolEvent::Axis(e) => RawInput::Tablet {
            device: key(&e.device()),
            tool: e.tool().serial(),
            norm: norm(e.x_transformed(GRID), e.y_transformed(GRID)),
            proximity: None,
            tip: None,
            pressure: e.pressure(),
            tilt: [e.tilt_x(), e.tilt_y()],
            rotation: e.rotation(),
            t: us(e.time_usec()),
        },
        TabletToolEvent::Proximity(e) => RawInput::Tablet {
            device: key(&e.device()),
            tool: e.tool().serial(),
            norm: norm(e.x_transformed(GRID), e.y_transformed(GRID)),
            proximity: Some(e.proximity_state() == ProximityState::In),
            tip: None,
            pressure: e.pressure(),
            tilt: [e.tilt_x(), e.tilt_y()],
            rotation: e.rotation(),
            t: us(e.time_usec()),
        },
        TabletToolEvent::Tip(e) => RawInput::Tablet {
            device: key(&e.device()),
            tool: e.tool().serial(),
            norm: norm(e.x_transformed(GRID), e.y_transformed(GRID)),
            proximity: None,
            tip: Some(e.tip_state() == TipState::Down),
            pressure: e.pressure(),
            tilt: [e.tilt_x(), e.tilt_y()],
            rotation: e.rotation(),
            t: us(e.time_usec()),
        },
        TabletToolEvent::Button(e) => RawInput::TabletButton {
            device: key(&e.device()),
            tool: e.tool().serial(),
            button: e.button(),
            pressed: e.button_state() == ButtonState::Pressed,
            t: us(e.time_usec()),
        },
        _ => return None,
    })
}

impl InputSource for Libinput {
    fn fd(&self) -> Option<BorrowedFd<'_>> {
        Some(self.li.as_fd())
    }

    fn dispatch(&mut self, out: &mut Vec<RawInput>) -> io::Result<()> {
        self.li.dispatch()?;
        for event in &mut self.li {
            match &event {
                input::Event::Device(DeviceEvent::Added(e)) => {
                    let mut dev = e.device();
                    if dev.has_capability(DeviceCapability::Keyboard) {
                        dev.led_update(self.leds);
                        self.keyboards.push(dev);
                    }
                }
                input::Event::Device(DeviceEvent::Removed(e)) => {
                    let dev = e.device();
                    self.keyboards.retain(|k| *k != dev);
                }
                _ => {}
            }
            if let Some(raw) = convert(event, &self.cfg) {
                out.push(raw);
            }
        }
        Ok(())
    }

    fn set_leds(&mut self, caps: bool, num: bool, scroll: bool) {
        let mut leds = input::Led::empty();
        leds.set(input::Led::CAPSLOCK, caps);
        leds.set(input::Led::NUMLOCK, num);
        leds.set(input::Led::SCROLLLOCK, scroll);
        if leds == self.leds {
            return;
        }
        self.leds = leds;
        for k in &mut self.keyboards {
            k.led_update(leds);
        }
    }

    fn suspend(&mut self) {
        if !self.suspended {
            self.li.suspend();
            self.suspended = true;
            self.keyboards.clear();
        }
    }

    fn resume(&mut self) -> io::Result<()> {
        if self.suspended {
            self.li
                .resume()
                .map_err(|()| io::Error::other("libinput could not resume"))?;
            self.suspended = false;
        }
        Ok(())
    }
}
