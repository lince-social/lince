//! The seat: keyboard (xkbcommon), pointer and touch, as the Stage routes them.
//!
//! The Stage hit-tests and decides every target (`02e` §10.2, `04c` C12); these calls only
//! deliver. Coordinates are always surface-local: the Stage maps the device position through
//! the window's placement, zoom, rotation or 3D mounting into the surface itself. Smithay's
//! pointer is therefore given each target with origin (0, 0), and the Stage keeps the implicit
//! grab — the same target from a press to its release — as its own routing does.
//!
//! The compositor still enforces two rules of its own: while the session is locked only lock
//! surfaces receive input (`02e` N4), and while a program holds an explicit popup grab no other
//! program receives pointer events and a press outside dismisses the popups.

use std::collections::VecDeque;

use smithay::backend::input::{
    Axis, AxisRelativeDirection, AxisSource as SAxisSource, ButtonState, KeyState, TouchSlot,
};
use smithay::input::keyboard::{Keycode, ModifiersState, xkb};
use smithay::input::pointer::{
    AxisFrame, ButtonEvent, CursorImageStatus, MotionEvent, RelativeMotionEvent,
};
use smithay::input::touch::{DownEvent, MotionEvent as TouchMotionEvent, UpEvent};
use smithay::input::{Seat, SeatHandler, SeatState};
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, SERIAL_COUNTER, Serial};
use smithay::wayland::idle_inhibit::IdleInhibitHandler;
use smithay::wayland::keyboard_shortcuts_inhibit::{
    KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState, KeyboardShortcutsInhibitor,
};
use smithay::wayland::pointer_constraints::{
    PointerConstraint, PointerConstraintsHandler, with_pointer_constraint,
};
use smithay::wayland::selection::primary_selection::set_primary_focus;

use crate::event::Event;
use crate::state::State;
use crate::surface::region_from;
use crate::types::*;

/// How many recent input serials are remembered for validating requests that must answer an
/// input event (popup grabs, activation tokens).
const RECENT_SERIALS: usize = 32;

/// Whether two surface-local points reach a program as the same coordinates: `wl_fixed` holds
/// 1/256 px, converted by truncation as wayland-scanner does.
fn same_fixed(a: Point<f64, Logical>, b: Point<f64, Logical>) -> bool {
    let fixed = |v: f64| (v * 256.0) as i32;
    fixed(a.x) == fixed(b.x) && fixed(a.y) == fixed(b.y)
}

/// The point of `rects` nearest to `p`, half a unit inside their far edges, as the Stage clamps a
/// confined pointer (`lince_stage::input::programs::confine`, its DS-40): `p` itself when inside.
fn confine(p: [f64; 2], rects: &[Rect]) -> [f64; 2] {
    let mut best = p;
    let mut best_d = f64::INFINITY;
    for r in rects {
        let (x, y) = (f64::from(r.x), f64::from(r.y));
        let q = [
            p[0].clamp(x, (x + f64::from(r.w) - 0.5).max(x)),
            p[1].clamp(y, (y + f64::from(r.h) - 0.5).max(y)),
        ];
        let d = (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2);
        if d < best_d {
            best_d = d;
            best = q;
        }
        if d == 0.0 {
            break;
        }
    }
    best
}

/// The rectangles a confined pointer is clamped into, for the active confinement of `surface`
/// with this region at this surface size.
pub(crate) struct ConfineRects {
    surface: SurfaceId,
    size: [i32; 2],
    region: Option<Region>,
    rects: Vec<Rect>,
}

fn mods_from(m: &ModifiersState) -> Mods {
    Mods {
        ctrl: m.ctrl,
        alt: m.alt,
        shift: m.shift,
        logo: m.logo,
        caps_lock: m.caps_lock,
        num_lock: m.num_lock,
        iso_level3_shift: m.iso_level3_shift,
        iso_level5_shift: m.iso_level5_shift,
        layout: m.serialized.layout_effective,
    }
}

impl State {
    pub(crate) fn remember_serial(&mut self, serial: Serial, client: Option<ClientId>) {
        let Some(client) = client else { return };
        if self.recent_serials.len() == RECENT_SERIALS {
            self.recent_serials.pop_front();
        }
        self.recent_serials.push_back((serial, client));
    }

    /// Whether `serial` belongs to an input event delivered to `client` recently.
    pub(crate) fn serial_was_sent_to(&self, serial: Serial, client: Option<ClientId>) -> bool {
        let Some(client) = client else { return false };
        self.recent_serials
            .iter()
            .any(|(s, c)| *s == serial && *c == client)
    }

    /// May input go to this surface now?
    pub(crate) fn input_allowed(&self, id: SurfaceId) -> bool {
        if self.is_locked() {
            return self.lock_surfaces.contains_key(&id);
        }
        true
    }

    /// The surface that gets keys: the caller's choice, or the newest popup of a grab, or only a
    /// lock surface while locked.
    pub(crate) fn effective_keyboard_focus(&self) -> Option<SurfaceId> {
        if self.is_locked() {
            return self
                .keyboard_target
                .filter(|t| self.lock_surfaces.contains_key(t));
        }
        if let Some(top) = self.popup_grab.as_ref().and_then(|g| g.stack.last()) {
            return Some(*top);
        }
        self.keyboard_target
    }

    pub(crate) fn apply_keyboard_focus(&mut self) {
        let target = self
            .effective_keyboard_focus()
            .and_then(|id| self.kb_focus_for(id));
        let Some(kb) = self.seat.get_keyboard() else {
            return;
        };
        if kb.current_focus() != target {
            kb.set_focus(self, target.clone(), SERIAL_COUNTER.next_serial());
        }
        use smithay::wayland::seat::WaylandFocus;
        self.ime_focus_changed(target.and_then(|t| t.wl_surface().map(|s| s.into_owned())));
    }

    pub(crate) fn set_keyboard_focus(&mut self, target: Option<SurfaceId>) {
        let target = target.filter(|t| self.surfaces.contains_key(t));
        if let Some(g) = &self.popup_grab {
            let other_client = target.and_then(|t| self.client_of_surface(t)) != Some(g.client);
            if other_client {
                self.dismiss_popup_grab();
            }
        }
        self.keyboard_target = target;
        self.apply_keyboard_focus();
        self.refresh_constraints();
        if let Some(id) = self.pointer_target
            && !self.active_constraints.contains_key(&id)
        {
            let location = self
                .seat
                .get_pointer()
                .map(|p| p.current_location())
                .unwrap_or_default();
            self.maybe_activate_constraint(id, location);
        }
    }

    /// Updates the keymap state with a key and interprets it. Every key goes through here
    /// first, whoever receives it (`02e` N3).
    pub(crate) fn key(&mut self, code: u32, pressed: bool) -> KeyEvent {
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        let Some(kb) = self.seat.get_keyboard() else {
            return KeyEvent {
                code,
                pressed,
                keysym: 0,
                raw_keysym: 0,
                utf8: None,
                mods: Mods::default(),
                mods_changed: false,
            };
        };
        let ((keysym, raw_keysym, utf8, mods), mods_changed) =
            kb.input_intercept(self, Keycode::new(code + 8), state, |_, mods, handle| {
                let sym = handle.modified_sym();
                let raw = handle.raw_syms().first().copied().unwrap_or(sym);
                let text = xkb::keysym_to_utf8(sym);
                let utf8 =
                    (!text.is_empty() && !text.chars().any(|c| c.is_control())).then_some(text);
                (sym.raw(), raw.raw(), utf8, mods_from(mods))
            });
        KeyEvent {
            code,
            pressed,
            keysym,
            raw_keysym,
            utf8,
            mods,
            mods_changed,
        }
    }

    pub(crate) fn set_keyboard_config(&mut self, config: KeyboardConfig) -> Result<(), Error> {
        let Some(kb) = self.seat.get_keyboard() else {
            return Ok(());
        };
        let xkb = smithay::input::keyboard::XkbConfig {
            rules: &config.rules,
            model: &config.model,
            layout: &config.layout,
            variant: &config.variant,
            options: config.options.clone(),
        };
        kb.set_xkb_config(self, xkb)
            .map_err(|e| Error::Keymap(format!("{e:?}")))?;
        kb.change_repeat_info(config.repeat_rate, config.repeat_delay_ms);
        self.config.keyboard = config;
        Ok(())
    }

    /// Replaces the keymap with one given as XKB text (the Stage's host keymap).
    pub(crate) fn set_keymap_string(&mut self, keymap: String) -> Result<(), Error> {
        let Some(kb) = self.seat.get_keyboard() else {
            return Ok(());
        };
        kb.set_keymap_from_string(self, keymap.clone())
            .map_err(|e| Error::Keymap(format!("{e:?}")))?;
        self.mask_keymap = MaskKeymap::from_string(&keymap);
        self.keymap_string = Some(keymap);
        if let Some(grab) = self.ime.grab.clone() {
            self.send_grab_keymap(&grab);
        }
        Ok(())
    }

    /// Takes the modifier state from the Stage's xkb masks (depressed, latched, locked, layout).
    /// Returns whether it changed.
    /// From then on every modifiers event programs receive carries exactly these masks
    /// (`KbFocus::modifiers` substitutes them), including the layout group and latched ones.
    pub(crate) fn set_modifier_masks(&mut self, masks: [u32; 4]) -> bool {
        let mods = match self.mask_keymap.as_mut() {
            Some(k) => k.mods(masks),
            None => {
                let mut m = ModifiersState::default();
                m.serialized.depressed = masks[0];
                m.serialized.latched = masks[1];
                m.serialized.locked = masks[2];
                m.serialized.layout_effective = masks[3];
                m
            }
        };
        let changed = self.stage_mods.map(|m| m.serialized) != Some(mods.serialized);
        self.stage_mods = Some(mods);
        if let Some(kb) = self.seat.get_keyboard() {
            kb.set_forwarded_modifier_state(mods);
        }
        changed
    }

    /// Sends the current modifiers to the focused program (and the input method's grab).
    pub(crate) fn send_modifiers_now(&mut self) {
        let Some(kb) = self.seat.get_keyboard() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        if self.ime_grabs_keys()
            && let Some(grab) = self.ime.grab.clone()
        {
            let m = self.current_serialized_mods();
            grab.modifiers(
                serial.into(),
                m.depressed,
                m.latched,
                m.locked,
                m.layout_effective,
            );
            return;
        }
        if let Some(focus) = kb.current_focus() {
            let mods = self.stage_mods.unwrap_or_else(|| kb.modifier_state());
            let seat = self.seat.clone();
            smithay::input::keyboard::KeyboardTarget::modifiers(&focus, &seat, self, mods, serial);
        }
    }

    /// The modifier masks programs see: the Stage's when it gives them, else the seat's own.
    pub(crate) fn current_serialized_mods(&self) -> smithay::input::keyboard::SerializedMods {
        match (self.stage_mods, self.seat.get_keyboard()) {
            (Some(m), _) => m.serialized,
            (None, Some(kb)) => kb.modifier_state().serialized,
            (None, None) => Default::default(),
        }
    }

    /// A key routed to a program by the Stage, with the modifier masks after it.
    pub(crate) fn forward_key_masks(
        &mut self,
        code: u32,
        pressed: bool,
        time_ms: u32,
        masks: [u32; 4],
    ) {
        let changed = self.set_modifier_masks(masks);
        let ev = KeyEvent {
            code,
            pressed,
            keysym: 0,
            raw_keysym: 0,
            utf8: None,
            mods: Mods::default(),
            mods_changed: changed,
        };
        if self.ime_take_key(&ev, time_ms) {
            return;
        }
        let Some(kb) = self.seat.get_keyboard() else {
            return;
        };
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        let serial = SERIAL_COUNTER.next_serial();
        let client = self
            .effective_keyboard_focus()
            .and_then(|id| self.client_of_surface(id));
        self.remember_serial(serial, client);
        kb.input_forward(
            self,
            Keycode::new(code + 8),
            state,
            serial,
            time_ms,
            changed,
        );
    }

    /// Sends a key to the program with keyboard focus (through the input method's grab when one
    /// is active).
    pub(crate) fn forward_key(&mut self, ev: &KeyEvent, time_ms: u32) {
        if self.ime_take_key(ev, time_ms) {
            return;
        }
        let Some(kb) = self.seat.get_keyboard() else {
            return;
        };
        let state = if ev.pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        let serial = SERIAL_COUNTER.next_serial();
        let client = self
            .effective_keyboard_focus()
            .and_then(|id| self.client_of_surface(id));
        self.remember_serial(serial, client);
        kb.input_forward(
            self,
            Keycode::new(ev.code + 8),
            state,
            serial,
            time_ms,
            ev.mods_changed,
        );
    }

    fn pointer_focus_for(
        &self,
        target: Option<(SurfaceId, [f64; 2])>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let (id, _) = target?;
        if !self.input_allowed(id) {
            return None;
        }
        if let Some(g) = &self.popup_grab
            && self.client_of_surface(id) != Some(g.client)
        {
            return None;
        }
        Some((self.wl(id)?, Point::from((0.0, 0.0))))
    }

    pub(crate) fn pointer_motion(&mut self, target: Option<(SurfaceId, [f64; 2])>, time_ms: u32) {
        self.move_pointer(target, time_ms, false);
    }

    /// The pointer put where a button or a scroll frame is routed: nothing is sent when it is
    /// there already (I-11).
    pub(crate) fn pointer_to(&mut self, target: Option<(SurfaceId, [f64; 2])>, time_ms: u32) {
        self.move_pointer(target, time_ms, true);
    }

    fn move_pointer(
        &mut self,
        target: Option<(SurfaceId, [f64; 2])>,
        time_ms: u32,
        only_if_moved: bool,
    ) {
        if self.drag_by_pointer() {
            self.drag_motion(target, time_ms);
            return;
        }
        let Some(target) = self.held_target(target) else {
            return;
        };
        let Some(ptr) = self.seat.get_pointer() else {
            return;
        };
        let focus = self.pointer_focus_for(target);
        let location: Point<f64, Logical> = match (&focus, target) {
            (Some(_), Some((_, p))) => Point::from((p[0], p[1])),
            _ => ptr.current_location(),
        };
        let new_target = focus.as_ref().and_then(|(s, _)| State::id_of(s));
        if only_if_moved
            && let Some(id) = new_target
            && self.pointer_target == Some(id)
            && same_fixed(location, ptr.current_location())
        {
            self.maybe_activate_constraint(id, location);
            return;
        }
        ptr.motion(
            self,
            focus,
            &MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time: time_ms,
            },
        );
        ptr.frame(self);
        if self.pointer_target != new_target {
            if let Some(old) = self.pointer_target {
                self.constraint_focus_lost(old);
            }
            self.pointer_target = new_target;
        }
        if let Some(id) = new_target {
            self.maybe_activate_constraint(id, location);
        }
    }

    pub(crate) fn pointer_relative_motion(
        &mut self,
        delta: [f64; 2],
        unaccelerated: [f64; 2],
        time_us: u64,
    ) {
        if self.drag_by_pointer() {
            return;
        }
        let Some(ptr) = self.seat.get_pointer() else {
            return;
        };
        let focus = self
            .pointer_target
            .and_then(|id| self.wl(id))
            .map(|s| (s, Point::from((0.0, 0.0))));
        ptr.relative_motion(
            self,
            focus,
            &RelativeMotionEvent {
                delta: (delta[0], delta[1]).into(),
                delta_unaccel: (unaccelerated[0], unaccelerated[1]).into(),
                utime: time_us,
            },
        );
        ptr.frame(self);
    }

    pub(crate) fn pointer_button(&mut self, button: u32, pressed: bool, time_ms: u32) {
        let Some(ptr) = self.seat.get_pointer() else {
            return;
        };
        if self.drag_by_pointer() {
            if !pressed {
                self.pointer_buttons.retain(|b| *b != button);
                ptr.button(
                    self,
                    &ButtonEvent {
                        serial: SERIAL_COUNTER.next_serial(),
                        time: time_ms,
                        button,
                        state: ButtonState::Released,
                    },
                );
                ptr.frame(self);
                self.drag_drop();
            }
            return;
        }
        if pressed
            && let Some(g) = &self.popup_grab
            && self.pointer_target.and_then(|t| self.client_of_surface(t)) != Some(g.client)
        {
            self.dismiss_popup_grab();
        }
        let serial = SERIAL_COUNTER.next_serial();
        let client = self.pointer_target.and_then(|t| self.client_of_surface(t));
        self.remember_serial(serial, client);
        self.pointer_buttons.retain(|b| *b != button);
        if pressed {
            self.pointer_buttons.push(button);
        }
        let state = if pressed {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        };
        ptr.button(
            self,
            &ButtonEvent {
                serial,
                time: time_ms,
                button,
                state,
            },
        );
        ptr.frame(self);
    }

    /// The caller took the pointer from the programs for a gesture of its own — an interactive
    /// move or resize a program asked for (W-10). The press's implicit grab ends, the program with
    /// the pointer hears `leave` (a surface holding the active lock keeps it, I-11), and the
    /// buttons held are released on the seat's record only: no program hears a release, as under
    /// any compositor, and the next press starts a new implicit grab.
    pub(crate) fn pointer_taken(&mut self, time_ms: u32) {
        if self.drag_by_pointer() {
            return;
        }
        let Some(ptr) = self.seat.get_pointer() else {
            return;
        };
        ptr.unset_grab(self, SERIAL_COUNTER.next_serial(), time_ms);
        self.move_pointer(None, time_ms, false);
        if self.pointer_target.is_some() {
            return;
        }
        for button in std::mem::take(&mut self.pointer_buttons) {
            ptr.button(
                self,
                &ButtonEvent {
                    serial: SERIAL_COUNTER.next_serial(),
                    time: time_ms,
                    button,
                    state: ButtonState::Released,
                },
            );
        }
        ptr.frame(self);
    }

    pub(crate) fn pointer_axis(&mut self, ev: &AxisEvent, time_ms: u32) {
        let Some(ptr) = self.seat.get_pointer() else {
            return;
        };
        let mut frame = AxisFrame::new(time_ms).source(match ev.source {
            AxisSource::Wheel => SAxisSource::Wheel,
            AxisSource::Finger => SAxisSource::Finger,
            AxisSource::Continuous => SAxisSource::Continuous,
            AxisSource::WheelTilt => SAxisSource::WheelTilt,
        });
        for (axis, value) in [
            (Axis::Vertical, ev.vertical),
            (Axis::Horizontal, ev.horizontal),
        ] {
            let Some(v) = value else { continue };
            frame = frame.value(axis, v.value);
            if let Some(steps) = v.v120 {
                frame = frame.v120(axis, steps);
            }
            if v.stop {
                frame = frame.stop(axis);
            }
            frame = frame.relative_direction(
                axis,
                if v.inverted {
                    AxisRelativeDirection::Inverted
                } else {
                    AxisRelativeDirection::Identical
                },
            );
        }
        ptr.axis(self, frame);
        ptr.frame(self);
    }

    pub(crate) fn pointer_gesture(&mut self, g: &Gesture, time: u32) {
        use smithay::input::pointer::{
            GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
            GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent,
            GestureSwipeEndEvent, GestureSwipeUpdateEvent,
        };
        let Some(ptr) = self.seat.get_pointer() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        match *g {
            Gesture::SwipeBegin { fingers } => ptr.gesture_swipe_begin(
                self,
                &GestureSwipeBeginEvent {
                    serial,
                    time,
                    fingers,
                },
            ),
            Gesture::SwipeUpdate { dx, dy } => ptr.gesture_swipe_update(
                self,
                &GestureSwipeUpdateEvent {
                    time,
                    delta: (dx, dy).into(),
                },
            ),
            Gesture::SwipeEnd { cancelled } => ptr.gesture_swipe_end(
                self,
                &GestureSwipeEndEvent {
                    serial,
                    time,
                    cancelled,
                },
            ),
            Gesture::PinchBegin { fingers } => ptr.gesture_pinch_begin(
                self,
                &GesturePinchBeginEvent {
                    serial,
                    time,
                    fingers,
                },
            ),
            Gesture::PinchUpdate {
                dx,
                dy,
                scale,
                rotation,
            } => ptr.gesture_pinch_update(
                self,
                &GesturePinchUpdateEvent {
                    time,
                    delta: (dx, dy).into(),
                    scale,
                    rotation,
                },
            ),
            Gesture::PinchEnd { cancelled } => ptr.gesture_pinch_end(
                self,
                &GesturePinchEndEvent {
                    serial,
                    time,
                    cancelled,
                },
            ),
            Gesture::HoldBegin { fingers } => ptr.gesture_hold_begin(
                self,
                &GestureHoldBeginEvent {
                    serial,
                    time,
                    fingers,
                },
            ),
            Gesture::HoldEnd { cancelled } => ptr.gesture_hold_end(
                self,
                &GestureHoldEndEvent {
                    serial,
                    time,
                    cancelled,
                },
            ),
        }
    }

    pub(crate) fn touch_down(
        &mut self,
        target: Option<(SurfaceId, [f64; 2])>,
        slot: u32,
        time_ms: u32,
    ) {
        let Some(touch) = self.seat.get_touch() else {
            return;
        };
        let focus = target
            .filter(|(id, _)| self.input_allowed(*id))
            .and_then(|(id, _)| Some((self.wl(id)?, Point::from((0.0, 0.0)))));
        let location = target
            .map(|(_, p)| Point::from((p[0], p[1])))
            .unwrap_or_default();
        let serial = SERIAL_COUNTER.next_serial();
        let client = target.and_then(|(id, _)| self.client_of_surface(id));
        self.remember_serial(serial, client);
        touch.down(
            self,
            focus,
            &DownEvent {
                slot: TouchSlot::from(Some(slot)),
                location,
                serial,
                time: time_ms,
            },
        );
    }

    pub(crate) fn touch_motion(
        &mut self,
        target: Option<(SurfaceId, [f64; 2])>,
        slot: u32,
        time_ms: u32,
    ) {
        if self.drag_touch_slot() == Some(slot) {
            self.drag_motion(target, time_ms);
            return;
        }
        let Some(touch) = self.seat.get_touch() else {
            return;
        };
        let focus = target
            .filter(|(id, _)| self.input_allowed(*id))
            .and_then(|(id, _)| Some((self.wl(id)?, Point::from((0.0, 0.0)))));
        let location = target
            .map(|(_, p)| Point::from((p[0], p[1])))
            .unwrap_or_default();
        touch.motion(
            self,
            focus,
            &TouchMotionEvent {
                slot: TouchSlot::from(Some(slot)),
                location,
                time: time_ms,
            },
        );
    }

    pub(crate) fn touch_up(&mut self, slot: u32, time_ms: u32) {
        let Some(touch) = self.seat.get_touch() else {
            return;
        };
        let dropping = self.drag_touch_slot() == Some(slot);
        touch.up(
            self,
            &UpEvent {
                slot: TouchSlot::from(Some(slot)),
                serial: SERIAL_COUNTER.next_serial(),
                time: time_ms,
            },
        );
        if dropping {
            self.drag_drop();
        }
    }

    pub(crate) fn touch_frame(&mut self) {
        if let Some(touch) = self.seat.get_touch() {
            touch.frame(self);
        }
    }

    pub(crate) fn touch_cancel(&mut self) {
        if let Some(touch) = self.seat.get_touch() {
            touch.cancel(self);
        }
    }

    fn constraint_kind(c: &PointerConstraint) -> PointerConstraintKind {
        match c {
            PointerConstraint::Locked(l) => PointerConstraintKind::Lock {
                cursor_hint: l.cursor_position_hint().map(|p| [p.x, p.y]),
            },
            PointerConstraint::Confined(c) => PointerConstraintKind::Confine {
                region: c.region().map(region_from),
            },
        }
    }

    /// Where a motion routed to `target` takes the pointer while the surface with the pointer
    /// holds an active constraint (I-11); `None` drops the motion. A locked pointer stays where
    /// it is (`zwp_locked_pointer_v1`: no motion at all). A confined one stays on its surface
    /// inside the region (`zwp_confined_pointer_v1`): a motion routed to that surface lands on
    /// the region's nearest point, and is dropped when that is where the pointer is already (a
    /// hand pushing against the edge moves nothing); one routed anywhere else is dropped, as
    /// sway and Smithay's compositors drop a motion off the confining surface. One lookup in a
    /// map that is almost always empty (at most the pointer's surface has an active constraint).
    fn held_target(
        &mut self,
        target: Option<(SurfaceId, [f64; 2])>,
    ) -> Option<Option<(SurfaceId, [f64; 2])>> {
        let Some(id) = self.pointer_target else {
            return Some(target);
        };
        match self.active_constraints.get(&id) {
            None => Some(target),
            Some(PointerConstraintKind::Lock { .. }) => None,
            Some(PointerConstraintKind::Confine { .. }) => match target {
                Some((to, p)) if to == id => {
                    let q = self.confined_point(id, p);
                    let here = self.seat.get_pointer().map(|ptr| ptr.current_location());
                    if here.is_some_and(|h| same_fixed(h, Point::from((q[0], q[1])))) {
                        return None;
                    }
                    Some(Some((id, q)))
                }
                _ => None,
            },
        }
    }

    /// The point of the active confinement of `id` nearest to `p` (surface-local): its region's
    /// rectangles cut to the surface, the whole surface without a region — what the glue gives
    /// the Stage (G-01) — clamped by the Stage's own rule ([`confine`]), so a motion clamped on
    /// either side lands on the same point. The rectangles are kept while the region and the
    /// surface's size stay the same.
    fn confined_point(&mut self, id: SurfaceId, p: [f64; 2]) -> [f64; 2] {
        let size = self.surfaces.get(&id).map_or([0, 0], |r| r.size);
        let Some(PointerConstraintKind::Confine { region }) = self.active_constraints.get(&id)
        else {
            return p;
        };
        let kept = self
            .confine_rects
            .as_ref()
            .is_some_and(|k| k.surface == id && k.size == size && k.region == *region);
        if !kept {
            let region = region.clone();
            let whole = Rect::new(0, 0, size[0], size[1]);
            let mut rects: Vec<Rect> = region.as_ref().map_or_else(Vec::new, |r| {
                r.rects()
                    .into_iter()
                    .filter_map(|q| q.intersection(&whole))
                    .collect()
            });
            if rects.is_empty() {
                rects.push(whole);
            }
            self.confine_rects = Some(ConfineRects {
                surface: id,
                size,
                region,
                rects,
            });
        }
        self.confine_rects
            .as_ref()
            .map_or(p, |k| confine(p, &k.rects))
    }

    /// Whether a surface's window has the keyboard (the Stage's choice): a constraint is active
    /// only then (I-04).
    fn has_keyboard(&self, id: SurfaceId) -> bool {
        let Some(k) = self.keyboard_target else {
            return false;
        };
        let root = |s: SurfaceId| self.window_root_of(s).unwrap_or(s);
        k == id || root(k) == root(id)
    }

    /// Activates the constraint of the surface under the pointer when the pointer is inside its
    /// region and its window has the keyboard (`zwp_pointer_constraints_v1`: the compositor
    /// decides when; I-04). Costs one set lookup for a surface that never asked for one.
    fn maybe_activate_constraint(&mut self, id: SurfaceId, location: Point<f64, Logical>) {
        if !self.constrained.contains(&id)
            || self.active_constraints.contains_key(&id)
            || !self.has_keyboard(id)
        {
            return;
        }
        let Some(wl) = self.wl(id) else { return };
        let Some(ptr) = self.seat.get_pointer() else {
            return;
        };
        let mut exists = true;
        let activated = with_pointer_constraint(&wl, &ptr, |c| {
            let Some(c) = c else {
                exists = false;
                return None;
            };
            if c.is_active() {
                return None;
            }
            let inside = c
                .region()
                .map(|r| r.contains(location.to_i32_round()))
                .unwrap_or(true);
            if !inside {
                return None;
            }
            c.activate();
            Some(Self::constraint_kind(&c))
        });
        if !exists {
            self.constrained.remove(&id);
        }
        if let Some(kind) = activated {
            self.active_constraints.insert(id, kind.clone());
            self.emit(Event::PointerConstraintChanged {
                surface: id,
                kind,
                active: true,
            });
        }
    }

    /// Smithay deactivates a constraint when its surface loses the pointer; report it.
    fn constraint_focus_lost(&mut self, id: SurfaceId) {
        let Some(last) = self.active_constraints.remove(&id) else {
            return;
        };
        let exists = self
            .wl(id)
            .zip(self.seat.get_pointer())
            .is_some_and(|(wl, ptr)| with_pointer_constraint(&wl, &ptr, |c| c.is_some()));
        if exists {
            self.emit(Event::PointerConstraintChanged {
                surface: id,
                kind: last,
                active: false,
            });
        } else {
            self.emit(Event::PointerConstraintRemoved { surface: id });
        }
    }

    /// Brings the active constraints up to date, looking only at them (at most the pointer's
    /// surface, P-04): one ends when its program destroyed it (Smithay says nothing then), its
    /// surface went away, the pointer was taken from programs (a lock, a drag) or its window lost
    /// the keyboard; a confinement whose region changed is reported again. Run after every
    /// dispatch and keyboard focus change; nothing when no constraint is active.
    pub(crate) fn refresh_constraints(&mut self) {
        if self.active_constraints.is_empty() {
            return;
        }
        let mut active = std::mem::take(&mut self.active_constraints);
        active.retain(|&id, last| self.keep_constraint(id, last));
        self.active_constraints = active;
    }

    /// Whether the active constraint of `id` stays active; reports its end or its new region.
    fn keep_constraint(&mut self, id: SurfaceId, last: &mut PointerConstraintKind) -> bool {
        let shown = self.surfaces.get(&id).is_some_and(|r| r.buffer.is_some());
        let holds = shown
            && self.pointer_target == Some(id)
            && self.input_allowed(id)
            && self.has_keyboard(id);
        let now = self
            .wl(id)
            .zip(self.seat.get_pointer())
            .and_then(|(wl, ptr)| {
                with_pointer_constraint(&wl, &ptr, |c| {
                    let c = c?;
                    if !c.is_active() {
                        return Some(None);
                    }
                    if !holds {
                        c.deactivate();
                        return Some(None);
                    }
                    Some(Some(Self::constraint_kind(&c)))
                })
            });
        match now {
            Some(Some(kind)) => {
                if kind != *last {
                    *last = kind.clone();
                    self.emit(Event::PointerConstraintChanged {
                        surface: id,
                        kind,
                        active: true,
                    });
                }
                true
            }
            Some(None) => {
                self.emit(Event::PointerConstraintChanged {
                    surface: id,
                    kind: last.clone(),
                    active: false,
                });
                false
            }
            None => {
                self.constrained.remove(&id);
                self.emit(Event::PointerConstraintRemoved { surface: id });
                false
            }
        }
    }
}

impl SeatHandler for State {
    type KeyboardFocus = crate::xwayland::KbFocus;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<State> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&crate::xwayland::KbFocus>) {
        use smithay::wayland::seat::WaylandFocus;
        let client = focused
            .and_then(|f| f.wl_surface())
            .and_then(|s| self.dh.get_client(s.id()).ok());
        self.clipboard_focus_changed(client.as_ref().map(|c| c.id()));
        set_primary_focus(&self.dh, seat, client);
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        let image = match image {
            CursorImageStatus::Hidden => CursorImage::Hidden,
            CursorImageStatus::Named(icon) => CursorImage::Named(icon.name()),
            CursorImageStatus::Surface(s) => match State::id_of(&s) {
                Some(id) => {
                    if let Some(r) = self.surfaces.get_mut(&id) {
                        r.role = Some(Role::Cursor);
                    }
                    CursorImage::Surface(id)
                }
                None => CursorImage::Hidden,
            },
        };
        let surface = self.pointer_target;
        self.emit(Event::CursorChanged { image, surface });
    }
}

impl PointerConstraintsHandler for State {
    fn new_constraint(
        &mut self,
        surface: &WlSurface,
        _pointer: &smithay::input::pointer::PointerHandle<Self>,
    ) {
        let Some(id) = State::id_of(surface) else {
            return;
        };
        self.constrained.insert(id);
        if self.pointer_target == Some(id) {
            let location = self
                .seat
                .get_pointer()
                .map(|p| p.current_location())
                .unwrap_or_default();
            self.maybe_activate_constraint(id, location);
        }
    }

    fn cursor_position_hint(
        &mut self,
        surface: &WlSurface,
        _pointer: &smithay::input::pointer::PointerHandle<Self>,
        location: Point<f64, Logical>,
    ) {
        let Some(id) = State::id_of(surface) else {
            return;
        };
        if let Some(last) = self.active_constraints.get_mut(&id) {
            let kind = PointerConstraintKind::Lock {
                cursor_hint: Some([location.x, location.y]),
            };
            *last = kind.clone();
            self.emit(Event::PointerConstraintChanged {
                surface: id,
                kind,
                active: true,
            });
        }
    }
}

impl IdleInhibitHandler for State {
    fn inhibit(&mut self, surface: WlSurface) {
        if let Some(id) = State::id_of(&surface) {
            self.emit(Event::IdleInhibitChanged {
                surface: id,
                inhibit: true,
            });
        }
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        if let Some(id) = State::id_of(&surface) {
            self.emit(Event::IdleInhibitChanged {
                surface: id,
                inhibit: false,
            });
        }
    }
}

impl KeyboardShortcutsInhibitHandler for State {
    fn keyboard_shortcuts_inhibit_state(&mut self) -> &mut KeyboardShortcutsInhibitState {
        &mut self.shortcuts_inhibit
    }

    fn new_inhibitor(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        inhibitor.activate();
        if let Some(id) = State::id_of(inhibitor.wl_surface()) {
            self.emit(Event::ShortcutsInhibitChanged {
                surface: id,
                inhibit: true,
            });
        }
    }

    fn inhibitor_destroyed(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        if let Some(id) = State::id_of(inhibitor.wl_surface()) {
            self.emit(Event::ShortcutsInhibitChanged {
                surface: id,
                inhibit: false,
            });
        }
    }
}

/// A private copy of the keymap, used only to turn the Stage's xkb masks into the modifier
/// flags Smithay keeps (the Stage's xkb state is the only one that interprets keys).
pub(crate) struct MaskKeymap {
    state: xkb::State,
}

impl MaskKeymap {
    pub(crate) fn from_config(kb: &KeyboardConfig) -> Option<Self> {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_names(
            &ctx,
            &kb.rules,
            &kb.model,
            &kb.layout,
            &kb.variant,
            kb.options.clone(),
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )?;
        Some(Self {
            state: xkb::State::new(&keymap),
        })
    }

    pub(crate) fn from_string(text: &str) -> Option<Self> {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_string(
            &ctx,
            text.to_string(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )?;
        Some(Self {
            state: xkb::State::new(&keymap),
        })
    }

    fn mods(&mut self, [depressed, latched, locked, layout]: [u32; 4]) -> ModifiersState {
        self.state
            .update_mask(depressed, latched, locked, 0, 0, layout);
        let on = |name: &str| {
            self.state
                .mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE)
        };
        let mut m = ModifiersState {
            ctrl: on(xkb::MOD_NAME_CTRL),
            alt: on(xkb::MOD_NAME_ALT),
            shift: on(xkb::MOD_NAME_SHIFT),
            caps_lock: on(xkb::MOD_NAME_CAPS),
            logo: on(xkb::MOD_NAME_LOGO),
            num_lock: on(xkb::MOD_NAME_NUM),
            iso_level3_shift: on(xkb::MOD_NAME_ISO_LEVEL3_SHIFT),
            iso_level5_shift: on(xkb::MOD_NAME_MOD3),
            ..ModifiersState::default()
        };
        m.serialized.depressed = depressed;
        m.serialized.latched = latched;
        m.serialized.locked = locked;
        m.serialized.layout_effective = layout;
        m
    }
}

/// Recent input serials: a bounded queue of (serial, client).
pub(crate) type RecentSerials = VecDeque<(Serial, ClientId)>;

#[cfg(test)]
mod tests {
    use super::*;

    /// The Stage's own cases (`lince_stage::input::programs::confine`): both sides clamp alike.
    #[test]
    fn a_confined_point_stays_inside_and_comes_back_to_the_nearest_edge() {
        let region = [Rect::new(10, 10, 100, 50), Rect::new(200, 10, 50, 50)];
        assert_eq!(confine([20.0, 20.0], &region), [20.0, 20.0]);
        assert_eq!(
            confine([150.0, 20.0], &region),
            [109.5, 20.0],
            "nearer the first rectangle"
        );
        assert_eq!(confine([190.0, 100.0], &region), [200.0, 59.5]);
        assert_eq!(
            confine([-5.0, 400.0], &[Rect::new(0, 0, 300, 300)]),
            [0.0, 299.5],
            "the whole surface"
        );
        assert_eq!(
            confine([7.0, 7.0], &[Rect::new(0, 0, 0, 0)]),
            [0.0, 0.0],
            "a surface with no size"
        );
    }
}
