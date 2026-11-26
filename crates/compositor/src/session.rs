//! Outputs, the session lock and window activation.

use std::time::{Duration, Instant};

use smithay::output::{Mode, Output, PhysicalProperties, Scale, Subpixel};
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::Resource;
use smithay::wayland::output::OutputHandler;
use smithay::wayland::session_lock::{LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker};
use smithay::wayland::xdg_activation::{
    XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
};

use crate::event::Event;
use crate::state::{client_id_of, LockState, OutputRec, State};
use crate::types::*;

/// An activation token is honoured for this long after it was made.
const TOKEN_LIFETIME: Duration = Duration::from_secs(10);

/// Marks a token as answering a real input event of a focused program, or made by the caller.
struct TokenValid(bool);

fn smithay_transform(t: Transform) -> smithay::utils::Transform {
    match t {
        Transform::Normal => smithay::utils::Transform::Normal,
        Transform::Rotate90 => smithay::utils::Transform::_90,
        Transform::Rotate180 => smithay::utils::Transform::_180,
        Transform::Rotate270 => smithay::utils::Transform::_270,
        Transform::Flipped => smithay::utils::Transform::Flipped,
        Transform::Flipped90 => smithay::utils::Transform::Flipped90,
        Transform::Flipped180 => smithay::utils::Transform::Flipped180,
        Transform::Flipped270 => smithay::utils::Transform::Flipped270,
    }
}

impl State {
    // ── outputs ───────────────────────────────────────────────────────────────────────────────

    pub(crate) fn add_output(&mut self, desc: OutputDesc) -> OutputId {
        let id = OutputId(self.next_id());
        let output = Output::new(
            desc.name.clone(),
            PhysicalProperties {
                size: (desc.physical_size_mm[0], desc.physical_size_mm[1]).into(),
                subpixel: Subpixel::Unknown,
                make: desc.make.clone(),
                model: desc.model.clone(),
            },
        );
        output.create_global::<State>(&self.dh);
        let [w, h] = desc.logical_size();
        self.outputs.insert(id, OutputRec { output, desc: desc.clone(), usable: Rect::new(0, 0, w, h) });
        self.apply_output_state(id);
        if self.active_output.is_none() {
            self.active_output = Some(id);
        }
        self.emit(Event::UsableAreaChanged { output: id, area: Rect::new(0, 0, w, h) });
        id
    }

    fn apply_output_state(&mut self, id: OutputId) {
        let Some(rec) = self.outputs.get(&id) else { return };
        let d = &rec.desc;
        let mode = Mode { size: (d.mode[0], d.mode[1]).into(), refresh: d.refresh_mhz };
        rec.output.change_current_state(
            Some(mode),
            Some(smithay_transform(d.transform)),
            Some(Scale::Fractional(d.scale)),
            Some((d.position[0], d.position[1]).into()),
        );
        rec.output.set_preferred(mode);
    }

    pub(crate) fn update_output(&mut self, id: OutputId, desc: OutputDesc) {
        let Some(rec) = self.outputs.get_mut(&id) else { return };
        rec.desc = desc;
        self.apply_output_state(id);
        self.arrange_output(id);
        if self.capture.active() {
            self.capture_source_changed(CaptureSource::Output(id));
        }
        // Lock surfaces always cover their output.
        let lock_ids: Vec<SurfaceId> = self.lock_surfaces.iter().filter(|(_, o)| **o == id).map(|(s, _)| *s).collect();
        for s in lock_ids {
            self.configure_lock_surface(s, id);
        }
    }

    pub(crate) fn remove_output(&mut self, id: OutputId) {
        let Some(rec) = self.outputs.remove(&id) else { return };
        self.capture_output_removed(id);
        // The global goes away; clients see wl_registry.global_remove.
        rec.output.cleanup();
        if self.active_output == Some(id) {
            self.active_output = self.outputs.keys().min().copied();
        }
        // Layer surfaces on a removed output are closed, as layer-shell asks.
        let closed: Vec<SurfaceId> = self.layers.iter().filter(|(_, l)| l.output == Some(id)).map(|(s, _)| *s).collect();
        for s in closed {
            if let Some(l) = self.layers.get(&s) {
                l.layer.send_close();
            }
        }
        for rec in self.surfaces.values_mut() {
            rec.outputs.retain(|o| *o != id);
        }
    }

    /// Tells a surface tree which outputs show it (`wl_surface.enter` / `leave`).
    pub(crate) fn set_surface_outputs(&mut self, id: SurfaceId, outputs: &[OutputId]) {
        let Some(wl) = self.wl(id) else { return };
        let old = self.surfaces.get(&id).map(|r| r.outputs.clone()).unwrap_or_default();
        if let Some(r) = self.surfaces.get_mut(&id) {
            r.outputs = outputs.to_vec();
        }
        // Only surfaces with content are on an output (X-08): the window's subsurfaces and popups
        // that show something now; the others are told when their first buffer arrives.
        let mut tree = Vec::new();
        smithay::wayland::compositor::with_surface_tree_downward(
            &wl,
            (),
            |_, _, _| smithay::wayland::compositor::TraversalAction::DoChildren(()),
            |s, states, _| {
                if let Some(c) = states.data_map.get::<crate::state::SurfaceIdCell>() {
                    tree.push((c.0, s.clone()));
                }
            },
            |_, _, _| true,
        );
        for &p in self.window_popups.get(&id).map_or(&[][..], Vec::as_slice) {
            if let Some(pw) = self.wl(p) {
                tree.push((p, pw));
            }
        }
        tree.retain(|(sid, _)| self.surfaces.get(sid).is_some_and(|r| r.buffer.is_some()));
        for o in old.iter().filter(|o| !outputs.contains(o)) {
            if let Some(rec) = self.outputs.get(o) {
                for (_, s) in &tree {
                    rec.output.leave(s);
                }
            }
        }
        for o in outputs.iter().filter(|o| !old.contains(o)) {
            if let Some(rec) = self.outputs.get(o) {
                for (_, s) in &tree {
                    rec.output.enter(s);
                }
            }
        }
    }

    /// A surface's content appeared or went away: it enters or leaves its window's outputs
    /// (X-08). Surfaces outside a window (cursors, drag icons) are on no output.
    pub(crate) fn content_outputs(&mut self, id: SurfaceId, shown: bool) {
        let Some(root) = self.window_root_of(id) else { return };
        let Some(outputs) = self.surfaces.get(&root).map(|r| r.outputs.clone()) else { return };
        let Some(wl) = self.wl(id) else { return };
        for o in &outputs {
            if let Some(rec) = self.outputs.get(o) {
                if shown {
                    rec.output.enter(&wl);
                } else {
                    rec.output.leave(&wl);
                }
            }
        }
    }

    // ── session lock ──────────────────────────────────────────────────────────────────────────

    fn configure_lock_surface(&mut self, id: SurfaceId, output: OutputId) {
        let Some(size) = self.outputs.get(&output).map(|o| o.desc.logical_size()) else { return };
        if let Some(lock) = self.lock_handles.get(&id) {
            lock.with_pending_state(|s| s.size = Some((size[0].max(1) as u32, size[1].max(1) as u32).into()));
            lock.send_configure();
        }
    }

    /// The caller has shown a locked frame on every presentable output (`01b` R2).
    pub(crate) fn confirm_lock(&mut self) {
        if let LockState::Locking(locker) = std::mem::take(&mut self.lock) {
            locker.lock();
        }
        self.lock = LockState::Locked;
    }

    // ── activation ────────────────────────────────────────────────────────────────────────────

    /// A token for a program the caller launches (`XDG_ACTIVATION_TOKEN`); always valid.
    pub(crate) fn create_activation_token(&mut self, app_id: Option<String>) -> String {
        let data = XdgActivationTokenData {
            client_id: None,
            serial: None,
            app_id,
            surface: None,
            timestamp: Instant::now(),
            user_data: Default::default(),
        };
        data.user_data.insert_if_missing_threadsafe(|| TokenValid(true));
        let (token, _) = self.activation.create_external_token(data);
        let token: String = token.clone().into();
        self.caller_tokens.insert(token.clone());
        token
    }
}

impl OutputHandler for State {}

impl SessionLockHandler for State {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.session_lock
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        match self.lock {
            // A new locker takes over after the old one died: still locked, confirm at once.
            LockState::Locked => confirmation.lock(),
            LockState::Locking(_) => {
                // A second request while one is pending is refused (the SessionLocker drop
                // sends `finished`).
                drop(confirmation);
            }
            LockState::Unlocked => {
                self.lock = LockState::Locking(confirmation);
                self.dismiss_popup_grab();
                self.apply_keyboard_focus();
                if let Some(ptr) = self.seat.get_pointer() {
                    ptr.motion(
                        self,
                        None,
                        &smithay::input::pointer::MotionEvent {
                            location: ptr.current_location(),
                            serial: smithay::utils::SERIAL_COUNTER.next_serial(),
                            time: 0,
                        },
                    );
                    ptr.frame(self);
                }
                self.pointer_target = None;
                // Nothing is captured while locking or locked (`02d` K3), and a drag ends.
                self.stop_all_captures();
                self.drag_cancel();
                self.emit(Event::LockRequested);
            }
        }
    }

    fn unlock(&mut self) {
        self.lock = LockState::Unlocked;
        self.emit(Event::Unlocked);
        self.apply_keyboard_focus();
    }

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        let Some(id) = State::id_of(surface.wl_surface()) else { return };
        let Some(out) = self.output_of(&output) else { return };
        if let Some(r) = self.surfaces.get_mut(&id) {
            r.role = Some(Role::Lock);
        }
        self.lock_surfaces.insert(id, out);
        self.lock_handles.insert(id, surface);
        self.configure_lock_surface(id, out);
        self.emit(Event::LockSurfaceCreated { surface: id, output: out });
    }
}

impl XdgActivationHandler for State {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.activation
    }

    fn token_created(&mut self, _token: XdgActivationToken, data: XdgActivationTokenData) -> bool {
        // Valid when it answers an input event that went to a program holding the keyboard.
        let client = data
            .client_id
            .as_ref()
            .and_then(|cid| self.clients.iter().find(|(_, c)| c.id() == *cid))
            .and_then(|(_, c)| client_id_of(c));
        let focused_client = self.effective_keyboard_focus().and_then(|id| self.client_of_surface(id));
        let valid = match &data.serial {
            Some((serial, _)) => self.serial_was_sent_to(*serial, client) && client.is_some() && client == focused_client,
            None => false,
        };
        data.user_data.insert_if_missing_threadsafe(|| TokenValid(valid));
        true
    }

    fn request_activation(&mut self, token: XdgActivationToken, token_data: XdgActivationTokenData, surface: WlSurface) {
        let Some(id) = State::id_of(&surface) else { return };
        let fresh = token_data.timestamp.elapsed() < TOKEN_LIFETIME;
        let marked = token_data.user_data.get::<TokenValid>().map(|v| v.0).unwrap_or(false);
        let token_valid = fresh && marked;
        let app_id = token_data.app_id.clone();
        let key: String = token.clone().into();
        self.caller_tokens.remove(&key);
        self.activation.remove_token(&token);
        let _ = surface.id();
        self.emit(Event::ActivationRequested { surface: id, token_valid, app_id });
    }
}
