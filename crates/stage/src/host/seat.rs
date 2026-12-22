//! The nested host's seat: a `wl_seat` of its own on an event queue of the toolkit's connection
//! (design: `02e` §10.1–10.2; the ordinary-window host of `02` §4).
//!
//! The parent compositor sends this client's keyboard what a compositor's own keyboard would
//! give the Stage on the displays: the keymap as XKB text, keys by evdev code, the modifier state
//! after each key and at enter, the repeat settings. The Stage interprets keys with its own xkb
//! state (`input::keyboard`), so native content, programs and bindings read one keymap: the
//! parent's. The pointer gives exact scroll frames (source, logical delta, `value120` steps,
//! stops, the relative direction), which the toolkit would reduce to lines or pixels.
//!
//! The Stage's thread is the one reader of the connection (render's DR-59, under main's one-off;
//! before, the seat's queue had a reader thread of its own, D-24): the nested host reads the
//! socket while the Stage is blocked, and dispatches this queue with [`SeatReader::dispatch`];
//! `NestedHost::poll` turns what it gives into `HostEvent`s.

mod clipboard;

use crate::stage::input::{AxisFrame, AxisSource, PointerCtl, TouchPhase};
use crate::time::{Ns, now_ns};
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::Mutex;
use wayland_client::backend::ObjectId;
use wayland_client::protocol::{
    wl_callback, wl_compositor, wl_keyboard, wl_pointer, wl_region, wl_registry, wl_seat,
    wl_surface, wl_touch,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::pointer_constraints::zv1::client::{
    zwp_confined_pointer_v1, zwp_locked_pointer_v1, zwp_pointer_constraints_v1,
};
use wayland_protocols::wp::relative_pointer::zv1::client::{
    zwp_relative_pointer_manager_v1, zwp_relative_pointer_v1,
};

/// Highest `wl_seat` version the reader understands (9: `axis_relative_direction`).
const SEAT_VERSION: u32 = 9;

/// What the seat reported, in the order the parent compositor sent it.
#[derive(Debug)]
pub enum SeatEvent {
    /// The keymap as XKB text (v1).
    Keymap(String),
    Key {
        code: u32,
        pressed: bool,
        t: Ns,
    },
    /// `[depressed, latched, locked, group]`.
    Modifiers {
        masks: [u32; 4],
    },
    /// Repeats per second (0: off) and delay in ms.
    Repeat {
        rate_hz: u32,
        delay_ms: u32,
    },
    /// The keyboard left this client's windows: held keys count as released.
    KeyboardLeft,
    /// The pointer on output `output` at a surface-local point (logical px).
    Pointer {
        output: usize,
        pos: [f64; 2],
        kind: PointerCtl,
        t: Ns,
    },
    /// A touch point on output `output` at a surface-local point (logical px; an `Up` at where the
    /// point was last; a `Cancel` takes every point).
    Touch {
        output: usize,
        id: u32,
        phase: TouchPhase,
        pos: [f64; 2],
        t: Ns,
    },
    /// The end of one set of touch events (`wl_touch.frame`).
    TouchFrame,
}

/// A scroll frame being gathered until `wl_pointer.frame`.
#[derive(Clone, Copy, Debug, Default)]
struct AxisAcc {
    frame: AxisFrame,
    t: Ns,
    any: bool,
}

/// What the Stage's thread needs to constrain the parent's pointer: the seat's pointer, the
/// constraints global and the compositor (for a confinement's region), as the reader thread last
/// saw them.
#[derive(Debug, Default)]
struct LockParts {
    pointer: Option<wl_pointer::WlPointer>,
    constraints: Option<zwp_pointer_constraints_v1::ZwpPointerConstraintsV1>,
    compositor: Option<wl_compositor::WlCompositor>,
}

/// What this host asks of its parent's pointer while a program inside constrains its own
/// (DS-39, DS-40).
#[derive(Clone, Debug, PartialEq)]
pub enum ParentConstraint {
    Lock,
    /// Rectangles x, y, w, h in the window's surface-local logical px.
    Confine(Vec<[i32; 4]>),
}

/// The constraint this host holds on its parent's pointer.
#[derive(Debug)]
enum Held {
    Locked(zwp_locked_pointer_v1::ZwpLockedPointerV1),
    /// On the surface with this id.
    Confined(zwp_confined_pointer_v1::ZwpConfinedPointerV1, ObjectId),
}

struct SeatState {
    clipboard: clipboard::Clipboard,
    seat: Option<wl_seat::WlSeat>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    /// The parent's touch, when it has one (DS-53).
    touch: Option<wl_touch::WlTouch>,
    /// Touch points down: id, the output they went down on and where they were last.
    touches: Vec<(i32, usize, [f64; 2])>,
    /// The parent's relative pointer (`zwp_relative_pointer_v1`, DS-39), when it offers one.
    relative_manager: Option<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1>,
    relative: Option<zwp_relative_pointer_v1::ZwpRelativePointerV1>,
    lock_parts: Arc<Mutex<LockParts>>,
    /// The `wl_surface` of each output's window (its libwayland proxy address), by output.
    surfaces: Vec<usize>,
    /// The output under the pointer, and the pointer's last surface-local position.
    pointer_at: Option<(usize, [f64; 2])>,
    axis: AxisAcc,
    out: Vec<SeatEvent>,
}

impl SeatState {
    fn output_of(
        &self,
        surface: &wayland_client::protocol::wl_surface::WlSurface,
    ) -> Option<usize> {
        let ptr = surface.id().as_ptr() as usize;
        self.surfaces.iter().position(|&s| s == ptr)
    }

    /// The gathered scroll frame, if any axis event arrived since the last one.
    fn flush_axis(&mut self) {
        if !self.axis.any {
            return;
        }
        let acc = std::mem::take(&mut self.axis);
        if let Some((output, pos)) = self.pointer_at {
            self.out.push(SeatEvent::Pointer {
                output,
                pos,
                kind: PointerCtl::Axis(acc.frame),
                t: acc.t,
            });
        }
    }
}

/// The parent compositor's time of an event (ms on its clock, `CLOCK_MONOTONIC` in practice) on
/// the Stage's clock: the same instant when the clocks agree, else now.
pub fn wl_time_ns(ms: u32) -> Ns {
    let now = now_ns();
    let age = ((now / 1_000_000) as u32).wrapping_sub(ms);
    if age < 10_000 {
        now.saturating_sub(u64::from(age) * 1_000_000)
    } else {
        now
    }
}

/// Reads the keymap the parent compositor shared (a memory file of `size` bytes).
fn read_keymap(fd: OwnedFd, size: u32) -> Option<String> {
    use std::os::unix::fs::FileExt;
    let file = std::fs::File::from(fd);
    let mut buf = vec![0u8; size as usize];
    let mut at = 0;
    while at < buf.len() {
        match file.read_at(&mut buf[at..], at as u64) {
            Ok(0) => break,
            Ok(n) => at += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    buf.truncate(at);
    while buf.last() == Some(&0) {
        buf.pop();
    }
    String::from_utf8(buf).ok()
}

impl Dispatch<wl_registry::WlRegistry, ()> for SeatState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        match interface.as_str() {
            "wl_seat" if state.seat.is_none() => {
                state.seat = Some(registry.bind::<wl_seat::WlSeat, _, _>(
                    name,
                    version.min(SEAT_VERSION),
                    qh,
                    (),
                ))
            }
            "wl_data_device_manager" if state.clipboard.manager.is_none() => {
                state.clipboard.manager = Some(registry.bind(name, version.min(3), qh, ()))
            }
            "zwp_relative_pointer_manager_v1" if state.relative_manager.is_none() => {
                state.relative_manager = Some(registry.bind(name, 1, qh, ()))
            }
            "zwp_pointer_constraints_v1" => {
                if let Ok(mut p) = state.lock_parts.lock()
                    && p.constraints.is_none()
                {
                    p.constraints = Some(registry.bind(name, 1, qh, ()));
                }
            }
            "wl_compositor" => {
                if let Ok(mut p) = state.lock_parts.lock()
                    && p.compositor.is_none()
                {
                    p.compositor = Some(registry.bind(name, 1, qh, ()));
                }
            }
            _ => {}
        }
        if let Some(seat) = &state.seat {
            state.clipboard.bind(seat, qh);
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for SeatState {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        else {
            return;
        };
        let release = seat.version() >= 3;
        if caps.contains(wl_seat::Capability::Keyboard) {
            if state.keyboard.is_none() {
                state.keyboard = Some(seat.get_keyboard(qh, ()));
            }
        } else if let Some(k) = state.keyboard.take() {
            if release {
                k.release();
            }
            state.out.push(SeatEvent::KeyboardLeft);
        }
        if caps.contains(wl_seat::Capability::Pointer) {
            if state.pointer.is_none() {
                let pointer = seat.get_pointer(qh, ());
                if let Some(m) = &state.relative_manager {
                    state.relative = Some(m.get_relative_pointer(&pointer, qh, ()));
                }
                if let Ok(mut p) = state.lock_parts.lock() {
                    p.pointer = Some(pointer.clone());
                }
                state.pointer = Some(pointer);
            }
        } else if let Some(p) = state.pointer.take() {
            if let Some(r) = state.relative.take() {
                r.destroy();
            }
            if let Ok(mut parts) = state.lock_parts.lock() {
                parts.pointer = None;
            }
            if release {
                p.release();
            }
            state.pointer_at = None;
        }
        if caps.contains(wl_seat::Capability::Touch) {
            if state.touch.is_none() {
                state.touch = Some(seat.get_touch(qh, ()));
            }
        } else if let Some(t) = state.touch.take() {
            if release {
                t.release();
            }
            if let Some(&(_, output, pos)) = state.touches.first() {
                state.out.push(SeatEvent::Touch {
                    output,
                    id: 0,
                    phase: TouchPhase::Cancel,
                    pos,
                    t: now_ns(),
                });
            }
            state.touches.clear();
        }
    }
}

impl Dispatch<wl_touch::WlTouch, ()> for SeatState {
    fn event(
        state: &mut Self,
        _: &wl_touch::WlTouch,
        event: wl_touch::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_touch::Event::Down {
                serial,
                time,
                surface,
                id,
                x,
                y,
            } => {
                state.clipboard.serial = Some(serial);
                if let Some(output) = state.output_of(&surface) {
                    state.touches.retain(|t| t.0 != id);
                    state.touches.push((id, output, [x, y]));
                    state.out.push(SeatEvent::Touch {
                        output,
                        id: id as u32,
                        phase: TouchPhase::Down,
                        pos: [x, y],
                        t: wl_time_ns(time),
                    });
                }
            }
            wl_touch::Event::Motion { time, id, x, y } => {
                if let Some(t) = state.touches.iter_mut().find(|t| t.0 == id) {
                    t.2 = [x, y];
                    let (output, pos) = (t.1, t.2);
                    state.out.push(SeatEvent::Touch {
                        output,
                        id: id as u32,
                        phase: TouchPhase::Motion,
                        pos,
                        t: wl_time_ns(time),
                    });
                }
            }
            wl_touch::Event::Up { time, id, .. } => {
                if let Some(k) = state.touches.iter().position(|t| t.0 == id) {
                    let (_, output, pos) = state.touches.remove(k);
                    state.out.push(SeatEvent::Touch {
                        output,
                        id: id as u32,
                        phase: TouchPhase::Up,
                        pos,
                        t: wl_time_ns(time),
                    });
                }
            }
            wl_touch::Event::Frame => state.out.push(SeatEvent::TouchFrame),
            wl_touch::Event::Cancel => {
                if let Some(&(_, output, pos)) = state.touches.first() {
                    state.out.push(SeatEvent::Touch {
                        output,
                        id: 0,
                        phase: TouchPhase::Cancel,
                        pos,
                        t: now_ns(),
                    });
                }
                state.touches.clear();
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for SeatState {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap {
                format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
                fd,
                size,
            } => {
                if let Some(text) = read_keymap(fd, size) {
                    state.out.push(SeatEvent::Keymap(text));
                }
            }
            wl_keyboard::Event::Key {
                serial,
                time,
                key,
                state: WEnum::Value(s),
            } => {
                state.clipboard.serial = Some(serial);
                state.out.push(SeatEvent::Key {
                    code: key,
                    pressed: s == wl_keyboard::KeyState::Pressed,
                    t: wl_time_ns(time),
                });
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                state.out.push(SeatEvent::Modifiers {
                    masks: [mods_depressed, mods_latched, mods_locked, group],
                });
            }
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                state.out.push(SeatEvent::Repeat {
                    rate_hz: rate.max(0) as u32,
                    delay_ms: delay.max(0) as u32,
                });
            }
            wl_keyboard::Event::Leave { .. } => state.out.push(SeatEvent::KeyboardLeft),
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for SeatState {
    fn event(
        state: &mut Self,
        pointer: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let now = now_ns();
        match event {
            wl_pointer::Event::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                state.pointer_at = state
                    .output_of(&surface)
                    .map(|o| (o, [surface_x, surface_y]));
                if let Some((output, pos)) = state.pointer_at {
                    state.out.push(SeatEvent::Pointer {
                        output,
                        pos,
                        kind: PointerCtl::Motion,
                        t: now,
                    });
                }
            }
            wl_pointer::Event::Leave { .. } => {
                state.flush_axis();
                if let Some((output, pos)) = state.pointer_at.take() {
                    state.out.push(SeatEvent::Pointer {
                        output,
                        pos,
                        kind: PointerCtl::Leave,
                        t: now,
                    });
                }
            }
            wl_pointer::Event::Motion {
                time,
                surface_x,
                surface_y,
            } => {
                if let Some((output, pos)) = state.pointer_at.as_mut() {
                    *pos = [surface_x, surface_y];
                    let (output, pos) = (*output, *pos);
                    state.out.push(SeatEvent::Pointer {
                        output,
                        pos,
                        kind: PointerCtl::Motion,
                        t: wl_time_ns(time),
                    });
                }
            }
            wl_pointer::Event::Button {
                serial,
                time,
                button,
                state: WEnum::Value(s),
            } => {
                state.clipboard.serial = Some(serial);
                if let Some((output, pos)) = state.pointer_at {
                    let kind = if s == wl_pointer::ButtonState::Pressed {
                        PointerCtl::Press { button }
                    } else {
                        PointerCtl::Release { button }
                    };
                    state.out.push(SeatEvent::Pointer {
                        output,
                        pos,
                        kind,
                        t: wl_time_ns(time),
                    });
                }
            }
            wl_pointer::Event::Axis {
                time,
                axis: WEnum::Value(axis),
                value,
            } => {
                let k = usize::from(axis == wl_pointer::Axis::VerticalScroll);
                state.axis.frame.delta[k] += value as f32;
                state.axis.t = wl_time_ns(time);
                state.axis.any = true;
            }
            wl_pointer::Event::AxisSource {
                axis_source: WEnum::Value(source),
            } => {
                state.axis.frame.source = match source {
                    wl_pointer::AxisSource::Finger => AxisSource::Finger,
                    wl_pointer::AxisSource::Continuous => AxisSource::Continuous,
                    wl_pointer::AxisSource::WheelTilt => AxisSource::WheelTilt,
                    _ => AxisSource::Wheel,
                };
                state.axis.any = true;
            }
            wl_pointer::Event::AxisStop {
                time,
                axis: WEnum::Value(axis),
            } => {
                state.axis.frame.stop[usize::from(axis == wl_pointer::Axis::VerticalScroll)] = true;
                state.axis.t = wl_time_ns(time);
                state.axis.any = true;
            }
            wl_pointer::Event::AxisDiscrete {
                axis: WEnum::Value(axis),
                discrete,
            } => {
                state.axis.frame.steps[usize::from(axis == wl_pointer::Axis::VerticalScroll)] +=
                    discrete as f32;
                state.axis.any = true;
            }
            wl_pointer::Event::AxisValue120 {
                axis: WEnum::Value(axis),
                value120,
            } => {
                state.axis.frame.steps[usize::from(axis == wl_pointer::Axis::VerticalScroll)] +=
                    value120 as f32 / 120.0;
                state.axis.any = true;
            }
            wl_pointer::Event::AxisRelativeDirection {
                direction: WEnum::Value(d),
                ..
            } => {
                state.axis.frame.inverted = d == wl_pointer::AxisRelativeDirection::Inverted;
            }
            wl_pointer::Event::Frame => state.flush_axis(),
            _ => {}
        }
        if pointer.version() < 5 {
            state.flush_axis();
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for SeatState {
    fn event(
        _: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, ()> for SeatState {
    fn event(
        _: &mut Self,
        _: &zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        _: zwp_relative_pointer_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwp_relative_pointer_v1::ZwpRelativePointerV1, ()> for SeatState {
    /// Relative motion, accelerated and not, in the parent's logical px, with its µs time: what a
    /// game's mouse look reads (DS-39). The absolute motion comes on its own (`wl_pointer.motion`),
    /// unless the parent's pointer is locked, when only this comes.
    fn event(
        state: &mut Self,
        _: &zwp_relative_pointer_v1::ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let zwp_relative_pointer_v1::Event::RelativeMotion {
            utime_hi,
            utime_lo,
            dx,
            dy,
            dx_unaccel,
            dy_unaccel,
        } = event
        else {
            return;
        };
        if let Some((output, pos)) = state.pointer_at {
            let us = (u64::from(utime_hi) << 32) | u64::from(utime_lo);
            state.out.push(SeatEvent::Pointer {
                output,
                pos,
                kind: PointerCtl::Relative {
                    delta: [dx, dy],
                    unaccel: [dx_unaccel, dy_unaccel],
                },
                t: wl_time_us_ns(us),
            });
        }
    }
}

impl Dispatch<zwp_pointer_constraints_v1::ZwpPointerConstraintsV1, ()> for SeatState {
    fn event(
        _: &mut Self,
        _: &zwp_pointer_constraints_v1::ZwpPointerConstraintsV1,
        _: zwp_pointer_constraints_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwp_locked_pointer_v1::ZwpLockedPointerV1, ()> for SeatState {
    fn event(
        _: &mut Self,
        _: &zwp_locked_pointer_v1::ZwpLockedPointerV1,
        _: zwp_locked_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwp_confined_pointer_v1::ZwpConfinedPointerV1, ()> for SeatState {
    fn event(
        _: &mut Self,
        _: &zwp_confined_pointer_v1::ZwpConfinedPointerV1,
        _: zwp_confined_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for SeatState {
    fn event(
        _: &mut Self,
        _: &wl_compositor::WlCompositor,
        _: wl_compositor::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_region::WlRegion, ()> for SeatState {
    fn event(
        _: &mut Self,
        _: &wl_region::WlRegion,
        _: wl_region::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// The parent compositor's µs time of a relative motion on the Stage's clock: the same instant
/// when the clocks agree (within 10 s), else now.
pub fn wl_time_us_ns(us: u64) -> Ns {
    let now = now_ns();
    let t = us.saturating_mul(1_000);
    if now.abs_diff(t) < 10_000_000_000 {
        t.min(now)
    } else {
        now
    }
}

/// The seat reader: its queue and state, on the Stage's thread.
pub struct SeatReader {
    conn: Connection,
    qh: QueueHandle<SeatState>,
    queue: EventQueue<SeatState>,
    state: SeatState,
    lock_parts: Arc<Mutex<LockParts>>,
    /// The constraint this host holds on the parent's pointer, while a program inside holds one.
    held: Mutex<Option<Held>>,
}

impl std::fmt::Debug for SeatReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SeatReader")
            .field("seat", &self.state.seat.is_some())
            .finish()
    }
}

impl SeatReader {
    /// Binds the seat on a queue of `conn`. `surfaces` are the windows' `wl_surface` proxy
    /// addresses, by output. The first keymap and repeat settings are read before this returns
    /// (round trips, start-up only), into `out`.
    pub fn start(
        conn: Connection,
        surfaces: Vec<usize>,
        out: &mut Vec<SeatEvent>,
    ) -> Result<SeatReader, String> {
        let mut queue: EventQueue<SeatState> = conn.new_event_queue();
        let qh = queue.handle();
        let _registry = conn.display().get_registry(&qh, ());
        let lock_parts = Arc::new(Mutex::new(LockParts::default()));
        let mut state = SeatState {
            clipboard: clipboard::Clipboard::new().map_err(|e| e.to_string())?,
            seat: None,
            keyboard: None,
            pointer: None,
            touch: None,
            touches: Vec::new(),
            relative_manager: None,
            relative: None,
            lock_parts: lock_parts.clone(),
            surfaces,
            pointer_at: None,
            axis: AxisAcc::default(),
            out: Vec::new(),
        };
        for _ in 0..3 {
            queue
                .roundtrip(&mut state)
                .map_err(|e| format!("wayland roundtrip: {e}"))?;
        }
        if state.seat.is_none() {
            return Err("the host compositor has no seat".into());
        }
        out.append(&mut state.out);
        Ok(SeatReader {
            conn,
            qh,
            queue,
            state,
            lock_parts,
            held: Mutex::new(None),
        })
    }

    /// Dispatches what was read for the seat's queue (by the Stage's read, or any other reader of
    /// the connection) into `out`, in order. Never reads the socket. Returns how many events.
    pub fn dispatch(&mut self, out: &mut Vec<SeatEvent>) -> usize {
        let _ = self.queue.dispatch_pending(&mut self.state);
        let n = self.state.out.len() + self.state.clipboard.queued();
        out.append(&mut self.state.out);
        n
    }

    /// Constrains the parent compositor's pointer on `surface` as a program inside constrains its
    /// own — locked, so only relative motion comes and the parent's cursor stays, or confined to
    /// rectangles of the window — or lets it go (`None`). A confinement on the same surface takes
    /// its new rectangles in place (`set_region`, applied with the window's next commit, which
    /// shows the frame that moved them). Nothing without the parent's
    /// `zwp_pointer_constraints_v1`.
    pub fn constrain(&self, constraint: Option<(&wl_surface::WlSurface, ParentConstraint)>) {
        let (Ok(mut held), Ok(parts)) = (self.held.lock(), self.lock_parts.lock()) else {
            return;
        };
        let region = |rects: &[[i32; 4]]| {
            let region = parts.compositor.as_ref()?.create_region(&self.qh, ());
            for r in rects {
                region.add(r[0], r[1], r[2], r[3]);
            }
            Some(region)
        };
        if let (
            Some((surface, ParentConstraint::Confine(rects))),
            Some(Held::Confined(confined, on)),
        ) = (&constraint, held.as_ref())
            && *on == surface.id()
        {
            if let Some(r) = region(rects) {
                confined.set_region(Some(&r));
                r.destroy();
            }
            let _ = self.conn.flush();
            return;
        }
        match held.take() {
            Some(Held::Locked(l)) => l.destroy(),
            Some(Held::Confined(c, _)) => c.destroy(),
            None => {}
        }
        if let Some((surface, c)) = constraint
            && let (Some(p), Some(k)) = (parts.pointer.as_ref(), parts.constraints.as_ref())
        {
            let lifetime = zwp_pointer_constraints_v1::Lifetime::Persistent;
            *held = Some(match c {
                ParentConstraint::Lock => {
                    Held::Locked(k.lock_pointer(surface, p, None, lifetime, &self.qh, ()))
                }
                ParentConstraint::Confine(rects) => {
                    let r = region(&rects);
                    let confined =
                        k.confine_pointer(surface, p, r.as_ref(), lifetime, &self.qh, ());
                    if let Some(r) = r {
                        r.destroy();
                    }
                    Held::Confined(confined, surface.id())
                }
            });
        }
        let _ = self.conn.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parents_millisecond_times_land_on_the_stages_clock() {
        let now = now_ns();
        let ms = (now / 1_000_000) as u32;
        let t = wl_time_ns(ms.wrapping_sub(5));
        assert!(
            now.saturating_sub(t) >= 4_000_000 && now.saturating_sub(t) < 7_000_000,
            "5 ms ago: {}",
            now.saturating_sub(t)
        );
        let t = wl_time_ns(ms.wrapping_add(1_000_000));
        assert!(t >= now);
    }

    #[test]
    fn a_shared_keymap_is_read_whole_without_its_terminating_nul() {
        let fd: OwnedFd = tempfile_with(b"xkb_keymap { };\0").expect("file").into();
        assert_eq!(read_keymap(fd, 16).as_deref(), Some("xkb_keymap { };"));
    }

    /// Against the running compositor, when there is one: the seat binds, and the keymap and
    /// repeat settings it gives every client compile in the Stage's keyboard. (A separate client
    /// never has keyboard focus, so no key arrives here; the nested host's reader shares the
    /// window's connection for that.)
    #[test]
    fn the_running_compositors_keymap_arrives_and_compiles() {
        let Ok(conn) = Connection::connect_to_env() else {
            return;
        };
        let mut first = Vec::new();
        let t0 = std::time::Instant::now();
        let Ok(reader) = SeatReader::start(conn, Vec::new(), &mut first) else {
            return;
        };
        let started = t0.elapsed();
        let (mut keymap, mut repeat) = (None, None);
        for ev in first {
            match ev {
                SeatEvent::Keymap(text) => keymap = Some(text),
                SeatEvent::Repeat { rate_hz, delay_ms } => repeat = Some((rate_hz, delay_ms)),
                _ => {}
            }
        }
        let Some(text) = keymap else {
            return;
        };
        let mut kb = crate::input::keyboard::Keyboard::new();
        let t1 = std::time::Instant::now();
        kb.set_keymap(&text)
            .expect("the compositor's keymap compiles");
        eprintln!(
            "seat bound and read in {started:?}; keymap of {} bytes compiled in {:?}; repeat {repeat:?}",
            text.len(),
            t1.elapsed()
        );
        drop(reader);
    }

    fn tempfile_with(bytes: &[u8]) -> Option<std::fs::File> {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!("lince-stage-keymap-{}", std::process::id()));
        let mut f = std::fs::File::create(&path).ok()?;
        f.write_all(bytes).ok()?;
        let f = std::fs::File::open(&path).ok();
        let _ = std::fs::remove_file(&path);
        f
    }
}
