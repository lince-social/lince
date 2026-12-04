//! xdg-shell: windows, popups and decorations, and the per-role steps of the commit path.
//!
//! Who decides what: the caller (the Stage) decides every window's size and states — it answers
//! [`Event::ToplevelNeedsConfigure`] with [`State::configure_toplevel`]. The compositor places
//! popups itself, from the positioner and the constraint rectangle the caller keeps per window
//! (`02d` §9.2: the usable rectangle in window coordinates when the window is axis-aligned,
//! none otherwise), so a popup is configured in the same turn as its first commit.

use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as XdgDecoMode;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel;
use smithay::reexports::wayland_server::protocol::{wl_output, wl_seat};
use smithay::reexports::wayland_server::Resource;
use smithay::utils::Serial;
use smithay::wayland::compositor;
use smithay::wayland::shell::xdg::decoration::XdgDecorationHandler;
use smithay::wayland::shell::xdg::{
    PopupSurface, PositionerState, ShellClient, ToplevelSurface, XdgShellHandler, XdgShellState, XdgToplevelSurfaceData,
};

use crate::event::Event;
use crate::state::{PopupGrab, PopupRec, State, ToplevelRec};
use crate::surface::lock;
use crate::types::*;

fn positioner_of(p: &PositionerState) -> Positioner {
    Positioner {
        size: [p.rect_size.w, p.rect_size.h],
        anchor_rect: crate::surface::rect_from(p.anchor_rect),
        anchor: p.anchor_edges as u32,
        gravity: p.gravity as u32,
        constraint_adjustment: p.constraint_adjustment.bits(),
        offset: [p.offset.x, p.offset.y],
        reactive: p.reactive,
    }
}

fn to_smithay_rect(r: Rect) -> smithay::utils::Rectangle<i32, smithay::utils::Logical> {
    smithay::utils::Rectangle::new((r.x, r.y).into(), (r.w, r.h).into())
}

impl State {
    fn toplevel_meta(
        t: &ToplevelSurface,
    ) -> (
        Option<String>,
        Option<String>,
        Option<smithay::reexports::wayland_server::protocol::wl_surface::WlSurface>,
    ) {
        compositor::with_states(t.wl_surface(), |s| {
            s.data_map
                .get::<XdgToplevelSurfaceData>()
                .map(|d| {
                    let d = lock(d);
                    (d.title.clone(), d.app_id.clone(), d.parent.clone())
                })
                .unwrap_or((None, None, None))
        })
    }

    fn resolve_decoration(&self, rec: &ToplevelRec) -> DecorationMode {
        if let Some(m) = rec.last.as_ref().and_then(|c| c.decoration) {
            return m;
        }
        match self.config.decoration {
            DecorationPolicy::ClientSide => DecorationMode::ClientSide,
            DecorationPolicy::ServerSide => DecorationMode::ServerSide,
            DecorationPolicy::FollowClient => rec
                .requested_decoration
                .unwrap_or(DecorationMode::ClientSide),
        }
    }

    /// Sends a configure to a window. Before the window's initial commit the configure is kept
    /// and sent at that commit instead.
    pub(crate) fn configure_toplevel(
        &mut self,
        id: SurfaceId,
        cfg: &ToplevelConfigure,
    ) -> Option<ConfigureSerial> {
        let rec = self.toplevels.get_mut(&id)?;
        rec.last = Some(cfg.clone());
        let initial_sent = rec.toplevel.is_initial_configure_sent();
        if !initial_sent && !rec.awaiting_configure {
            return None;
        }
        self.send_toplevel_configure(id)
    }

    fn send_toplevel_configure(&mut self, id: SurfaceId) -> Option<ConfigureSerial> {
        let rec = self.toplevels.get(&id)?;
        let cfg = rec.last.clone().unwrap_or_default();
        let toplevel = rec.toplevel.clone();
        let initial_sent = toplevel.is_initial_configure_sent();
        let mode = self.resolve_decoration(rec);
        let has_deco = rec.has_decoration_object;
        let old_mode = rec.decoration;
        let fullscreen_output = cfg.fullscreen_output.and_then(|o| {
            let client = toplevel.wl_surface().client()?;
            self.outputs.get(&o)?.output.client_outputs(&client).next()
        });
        if !initial_sent {
            let scale = self.initial_scale(id);
            self.send_scale(id, scale);
        }
        toplevel.with_pending_state(|s| {
            s.size = cfg.size.map(|[w, h]| (w, h).into());
            s.bounds = cfg.bounds.map(|[w, h]| (w, h).into());
            let st = cfg.states;
            let mut set = |state: xdg_toplevel::State, on: bool| {
                if on {
                    s.states.set(state);
                } else {
                    s.states.unset(state);
                }
            };
            set(xdg_toplevel::State::Maximized, st.maximized);
            set(xdg_toplevel::State::Fullscreen, st.fullscreen);
            set(xdg_toplevel::State::Resizing, st.resizing);
            set(xdg_toplevel::State::Activated, st.activated);
            set(xdg_toplevel::State::TiledLeft, st.tiled.left);
            set(xdg_toplevel::State::TiledRight, st.tiled.right);
            set(xdg_toplevel::State::TiledTop, st.tiled.top);
            set(xdg_toplevel::State::TiledBottom, st.tiled.bottom);
            set(xdg_toplevel::State::Suspended, st.suspended);
            s.fullscreen_output = fullscreen_output;
            if has_deco {
                s.decoration_mode = Some(match mode {
                    DecorationMode::ClientSide => XdgDecoMode::ClientSide,
                    DecorationMode::ServerSide => XdgDecoMode::ServerSide,
                });
            }
        });
        let serial = if initial_sent {
            toplevel.send_pending_configure()
        } else {
            Some(toplevel.send_configure())
        };
        if let Some(rec) = self.toplevels.get_mut(&id) {
            rec.awaiting_configure = false;
            if has_deco {
                rec.decoration = Some(mode);
            }
        }
        if has_deco && old_mode != Some(mode) {
            self.emit(Event::DecorationChanged { surface: id, mode });
        }
        serial.map(|s| ConfigureSerial(s.into()))
    }

    /// Re-sends the decoration mode after the program changed its preference.
    fn decoration_changed(&mut self, t: &ToplevelSurface) {
        let Some(id) = State::id_of(t.wl_surface()) else {
            return;
        };
        let Some(rec) = self.toplevels.get(&id) else {
            return;
        };
        if rec.toplevel.is_initial_configure_sent() {
            self.send_toplevel_configure(id);
        }
    }

    /// The toplevel or layer surface at the top of a popup chain.
    pub(crate) fn popup_root(&self, mut id: SurfaceId) -> SurfaceId {
        for _ in 0..64 {
            let parent = self
                .popups
                .get(&id)
                .and_then(|p| p.parent)
                .or_else(|| self.x11_popups.get(&id).map(|(p, _)| *p));
            match parent {
                Some(parent) => id = parent,
                None => break,
            }
        }
        id
    }

    /// Offset of a surface's window-geometry origin from its popup root's, following popups.
    pub(crate) fn window_offset_in_root(&self, mut id: SurfaceId) -> [i32; 2] {
        let mut off = [0, 0];
        for _ in 0..64 {
            match self.popups.get(&id) {
                Some(p) => {
                    off[0] += p.geometry.x;
                    off[1] += p.geometry.y;
                    match p.parent {
                        Some(parent) => id = parent,
                        None => break,
                    }
                }
                None => break,
            }
        }
        off
    }

    /// The rectangle a popup chain must fit in, in the root's window-geometry coordinates.
    fn popup_constraint(&self, root: SurfaceId) -> Option<Rect> {
        if let Some(r) = self.popup_constraints.get(&root) {
            return Some(*r);
        }
        let layer = self.layers.get(&root)?;
        let placed = layer.placed?;
        let out = self.outputs.get(&layer.output?)?;
        let [w, h] = out.desc.logical_size();
        Some(Rect::new(-placed.x, -placed.y, w, h))
    }

    /// Computes a popup's placement from its positioner; stores it as the pending state.
    fn place_popup(&mut self, id: SurfaceId) -> Option<Rect> {
        let rec = self.popups.get(&id)?;
        let parent = rec.parent?;
        let positioner = rec.positioner;
        let root = self.popup_root(id);
        let geometry = match self.popup_constraint(root) {
            Some(c) => {
                let off = self.window_offset_in_root(parent);
                let target = Rect::new(c.x - off[0], c.y - off[1], c.w, c.h);
                crate::surface::rect_from(
                    positioner.get_unconstrained_geometry(to_smithay_rect(target)),
                )
            }
            None => crate::surface::rect_from(positioner.get_geometry()),
        };
        let rec = self.popups.get_mut(&id)?;
        rec.geometry = geometry;
        rec.popup.with_pending_state(|s| {
            s.geometry = to_smithay_rect(geometry);
            s.positioner = positioner;
        });
        Some(geometry)
    }

    fn announce_popup(&mut self, id: SurfaceId) {
        let Some(rec) = self.popups.get(&id) else {
            return;
        };
        if rec.announced {
            return;
        }
        let Some(parent) = rec.parent else { return };
        let geometry = rec.geometry;
        let positioner = positioner_of(&rec.positioner);
        let root = self.popup_root(id);
        if let Some(r) = self.popups.get_mut(&id) {
            r.announced = true;
        }
        self.emit(Event::PopupCreated {
            surface: id,
            parent,
            root,
            geometry,
            positioner,
        });
        self.dirty_windows.insert(root);
    }

    pub(crate) fn popup_parent_set(&mut self, id: SurfaceId, parent: SurfaceId) {
        if let Some(r) = self.popups.get_mut(&id) {
            r.parent = Some(parent);
        }
        if let Some(scale) = self.surfaces.get(&parent).and_then(|r| r.scale) {
            self.send_scale(id, scale);
        }
        self.place_popup(id);
        self.announce_popup(id);
        self.index_popup(id);
    }

    /// Re-places every reactive popup of a root after its constraint changed.
    pub(crate) fn reconstrain_popups(&mut self, root: SurfaceId) {
        let Some(ids) = self
            .window_popups
            .get(&root)
            .filter(|l| !l.is_empty())
            .cloned()
        else {
            return;
        };
        for id in ids {
            let Some(rec) = self.popups.get(&id) else {
                continue;
            };
            if !rec.positioner.reactive || !rec.popup.is_initial_configure_sent() {
                continue;
            }
            let old = rec.geometry;
            if let Some(g) = self.place_popup(id)
                && g != old
            {
                if let Some(rec) = self.popups.get(&id) {
                    let _ = rec.popup.send_configure();
                }
                self.emit(Event::PopupRepositioned {
                    surface: id,
                    geometry: g,
                });
            }
        }
    }

    /// Starts an explicit popup grab, or joins the running grab of the same program.
    fn start_popup_grab(&mut self, id: SurfaceId) {
        let Some(client) = self.client_of_surface(id) else {
            return;
        };
        match &mut self.popup_grab {
            Some(g) if g.client == client => g.stack.push(id),
            _ => {
                self.dismiss_popup_grab();
                self.popup_grab = Some(PopupGrab {
                    client,
                    stack: vec![id],
                });
            }
        }
        self.emit(Event::PopupGrabbed { surface: id });
        self.apply_keyboard_focus();
    }

    /// Dismisses every popup of the grab, newest first, and gives the keyboard back.
    pub(crate) fn dismiss_popup_grab(&mut self) {
        let Some(grab) = self.popup_grab.take() else {
            return;
        };
        for id in grab.stack.iter().rev() {
            if let Some(rec) = self.popups.get(id) {
                rec.popup.send_popup_done();
            }
            self.emit(Event::PopupDismissed { surface: *id });
        }
        self.apply_keyboard_focus();
    }

    /// Dismisses one popup and those stacked above it in the grab.
    pub(crate) fn dismiss_popup(&mut self, id: SurfaceId) {
        if let Some(grab) = &mut self.popup_grab
            && let Some(pos) = grab.stack.iter().position(|p| *p == id)
        {
            let above: Vec<SurfaceId> = grab.stack.drain(pos..).collect();
            if grab.stack.is_empty() {
                self.popup_grab = None;
            }
            for p in above.iter().rev() {
                if let Some(rec) = self.popups.get(p) {
                    rec.popup.send_popup_done();
                }
                self.emit(Event::PopupDismissed { surface: *p });
            }
            self.apply_keyboard_focus();
            return;
        }
        if let Some(rec) = self.popups.get(&id) {
            rec.popup.send_popup_done();
            self.emit(Event::PopupDismissed { surface: id });
        }
    }

    /// Configure handshakes that happen at a commit, before its content is reported.
    pub(crate) fn role_commit(&mut self, id: SurfaceId) {
        match self.surfaces.get(&id).and_then(|r| r.role) {
            Some(Role::Toplevel) => {
                let Some(rec) = self.toplevels.get(&id) else {
                    return;
                };
                if rec.toplevel.is_initial_configure_sent() || rec.awaiting_configure {
                    return;
                }
                if rec.last.is_some() {
                    self.send_toplevel_configure(id);
                    return;
                }
                let toplevel = rec.toplevel.clone();
                if let Some(rec) = self.toplevels.get_mut(&id) {
                    rec.awaiting_configure = true;
                }
                let (title, app_id, parent) = Self::toplevel_meta(&toplevel);
                let (min_size, max_size) = compositor::with_states(toplevel.wl_surface(), |s| {
                    let mut c = s
                        .cached_state
                        .get::<smithay::wayland::shell::xdg::SurfaceCachedState>();
                    let c = c.current();
                    ([c.min_size.w, c.min_size.h], [c.max_size.w, c.max_size.h])
                });
                let parent = parent.as_ref().and_then(State::id_of);
                self.emit(Event::ToplevelNeedsConfigure {
                    surface: id,
                    title,
                    app_id,
                    parent,
                    min_size,
                    max_size,
                });
            }
            Some(Role::Popup) => {
                let Some(rec) = self.popups.get(&id) else {
                    return;
                };
                if rec.popup.is_initial_configure_sent() {
                    return;
                }
                let scale = self.initial_scale(id);
                self.send_scale(id, scale);
                self.place_popup(id);
                self.announce_popup(id);
                if let Some(rec) = self.popups.get(&id) {
                    let _ = rec.popup.send_configure();
                }
            }
            Some(Role::Layer) => self.layer_commit(id),
            _ => {}
        }
    }

    /// Steps after a commit's content has been reported.
    pub(crate) fn role_after_commit(&mut self, id: SurfaceId) {
        if let Some(out) = self.layers.get(&id).and_then(|l| l.output) {
            self.dirty_outputs.insert(out);
        }
    }

    pub(crate) fn role_mapped(&mut self, id: SurfaceId, role: Role) {
        if role == Role::Layer
            && let Some(out) = self.layers.get(&id).and_then(|l| l.output)
        {
            self.dirty_outputs.insert(out);
        }
    }

    pub(crate) fn role_unmapped(&mut self, id: SurfaceId, role: Role) {
        match role {
            Role::Toplevel => {
                if let Some(rec) = self.toplevels.get_mut(&id) {
                    rec.toplevel.reset_initial_configure_sent();
                    rec.awaiting_configure = false;
                    rec.last = None;
                }
            }
            Role::Popup => {
                if let Some(rec) = self.popups.get(&id) {
                    rec.popup.reset_initial_configure_sent();
                }
                self.dismiss_popup(id);
            }
            Role::Layer => self.layer_unmapped(id),
            _ => {}
        }
    }

    /// Cleans role records of a destroyed surface whose role object outlived the handlers.
    pub(crate) fn role_destroyed(&mut self, id: SurfaceId) {
        if self.toplevels.remove(&id).is_some() {
            self.emit(Event::ToplevelDestroyed { surface: id });
        }
        if self.popups.remove(&id).is_some() {
            self.emit(Event::PopupDestroyed { surface: id });
        }
        self.unindex_popup(id);
        self.layer_destroyed_id(id);
        self.lock_surfaces.remove(&id);
        self.lock_handles.remove(&id);
        if let Some(grab) = &mut self.popup_grab {
            grab.stack.retain(|p| *p != id);
            if grab.stack.is_empty() {
                self.popup_grab = None;
            }
        }
    }

    fn input_source_for(&self, serial: Serial) -> Option<InputSource> {
        if self.seat.get_pointer().is_some_and(|p| p.has_grab(serial)) {
            return Some(InputSource::Pointer);
        }
        if self.seat.get_touch().is_some_and(|t| t.has_grab(serial)) {
            return Some(InputSource::Touch);
        }
        None
    }
}

/// The compositor's id for a shell client, kept in its data.
struct PingClient(ClientId);

impl State {
    /// Pings the program owning a window; false when it cannot be pinged (not an xdg window, or
    /// a ping is pending).
    pub(crate) fn ping(&mut self, id: SurfaceId) -> bool {
        let Some(rec) = self.toplevels.get(&id) else {
            return self.x11_ping(id);
        };
        let Some(client) = self.surfaces.get(&id).map(|r| r.client) else {
            return false;
        };
        let shell = rec.toplevel.client();
        let _ = shell.with_data(|d| d.insert_if_missing(|| PingClient(client)));
        if shell
            .send_ping(smithay::utils::SERIAL_COUNTER.next_serial())
            .is_err()
        {
            return false;
        }
        self.pings
            .entry(client)
            .or_insert((std::time::Instant::now(), false));
        true
    }

    /// When the earliest ping not yet reported runs out of `timeout` (a few pending pings at
    /// most: one per program, X11 windows each).
    pub(crate) fn next_ping_due(&self, timeout: std::time::Duration) -> Option<std::time::Instant> {
        self.pings
            .values()
            .chain(self.x11_pings.values())
            .filter(|(_, reported)| !reported)
            .map(|(t, _)| *t + timeout)
            .min()
    }

    /// Reports, once each, programs that have not answered a ping within `timeout`.
    pub(crate) fn check_pings(&mut self, timeout: std::time::Duration) {
        let now = std::time::Instant::now();
        let late: Vec<ClientId> = self
            .pings
            .iter()
            .filter(|(_, (t, reported))| !reported && now.duration_since(*t) >= timeout)
            .map(|(c, _)| *c)
            .collect();
        for client in late {
            if let Some(p) = self.pings.get_mut(&client) {
                p.1 = true;
            }
            self.emit(Event::ClientUnresponsive { client });
        }
        let late: Vec<SurfaceId> = self
            .x11_pings
            .iter()
            .filter(|(_, (t, reported))| !reported && now.duration_since(*t) >= timeout)
            .map(|(w, _)| *w)
            .collect();
        for window in late {
            if let Some(p) = self.x11_pings.get_mut(&window) {
                p.1 = true;
            }
            self.emit(Event::WindowUnresponsive { window });
        }
    }
}

impl XdgShellHandler for State {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell
    }

    fn client_pong(&mut self, shell: ShellClient) {
        let Ok(Some(client)) = shell.with_data(|d| d.get::<PingClient>().map(|c| c.0)) else {
            return;
        };
        if let Some((_, true)) = self.pings.remove(&client) {
            self.emit(Event::ClientResponsive { client });
        }
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        let Some(id) = State::id_of(surface.wl_surface()) else {
            return;
        };
        let client = self.client_of_surface(id).unwrap_or(ClientId(0));
        if let Some(r) = self.surfaces.get_mut(&id) {
            r.role = Some(Role::Toplevel);
        }
        self.toplevels.insert(
            id,
            ToplevelRec {
                toplevel: surface,
                awaiting_configure: false,
                decoration: None,
                requested_decoration: None,
                has_decoration_object: false,
                last: None,
            },
        );
        self.emit(Event::ToplevelCreated {
            surface: id,
            client,
        });
    }

    fn new_popup(&mut self, surface: PopupSurface, positioner: PositionerState) {
        let Some(id) = State::id_of(surface.wl_surface()) else {
            return;
        };
        if let Some(r) = self.surfaces.get_mut(&id) {
            r.role = Some(Role::Popup);
        }
        let parent = surface.get_parent_surface().as_ref().and_then(State::id_of);
        self.popups.insert(
            id,
            PopupRec {
                popup: surface,
                parent: None,
                positioner,
                geometry: Rect::default(),
                announced: false,
            },
        );
        if let Some(parent) = parent {
            self.popup_parent_set(id, parent);
        }
    }

    fn move_request(&mut self, surface: ToplevelSurface, _seat: wl_seat::WlSeat, serial: Serial) {
        let Some(id) = State::id_of(surface.wl_surface()) else {
            return;
        };
        if let Some(source) = self.input_source_for(serial) {
            self.emit(Event::MoveRequested {
                surface: id,
                source,
            });
        }
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        _seat: wl_seat::WlSeat,
        serial: Serial,
        edges: xdg_toplevel::ResizeEdge,
    ) {
        let Some(id) = State::id_of(surface.wl_surface()) else {
            return;
        };
        let Some(source) = self.input_source_for(serial) else {
            return;
        };
        use xdg_toplevel::ResizeEdge as E;
        let e = match edges {
            E::Top => Edges {
                top: true,
                ..Edges::default()
            },
            E::Bottom => Edges {
                bottom: true,
                ..Edges::default()
            },
            E::Left => Edges {
                left: true,
                ..Edges::default()
            },
            E::Right => Edges {
                right: true,
                ..Edges::default()
            },
            E::TopLeft => Edges {
                top: true,
                left: true,
                ..Edges::default()
            },
            E::TopRight => Edges {
                top: true,
                right: true,
                ..Edges::default()
            },
            E::BottomLeft => Edges {
                bottom: true,
                left: true,
                ..Edges::default()
            },
            E::BottomRight => Edges {
                bottom: true,
                right: true,
                ..Edges::default()
            },
            _ => Edges::default(),
        };
        self.emit(Event::ResizeRequested {
            surface: id,
            edges: e,
            source,
        });
    }

    fn grab(&mut self, surface: PopupSurface, _seat: wl_seat::WlSeat, serial: Serial) {
        let Some(id) = State::id_of(surface.wl_surface()) else {
            return;
        };
        let client = self.client_of_surface(id);
        let valid =
            self.input_source_for(serial).is_some() || self.serial_was_sent_to(serial, client);
        if valid && !self.is_locked() {
            self.start_popup_grab(id);
        } else {
            surface.send_popup_done();
            self.emit(Event::PopupDismissed { surface: id });
        }
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        let Some(id) = State::id_of(surface.wl_surface()) else {
            return;
        };
        if let Some(r) = self.popups.get_mut(&id) {
            r.positioner = positioner;
        }
        if let Some(g) = self.place_popup(id) {
            surface.send_repositioned(token);
            self.emit(Event::PopupRepositioned {
                surface: id,
                geometry: g,
            });
            let root = self.popup_root(id);
            self.dirty_windows.insert(root);
        }
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(id) = State::id_of(surface.wl_surface()) {
            self.emit(Event::MaximizeRequested {
                surface: id,
                maximized: true,
            });
        }
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(id) = State::id_of(surface.wl_surface()) {
            self.emit(Event::MaximizeRequested {
                surface: id,
                maximized: false,
            });
        }
    }

    fn fullscreen_request(
        &mut self,
        surface: ToplevelSurface,
        output: Option<wl_output::WlOutput>,
    ) {
        if let Some(id) = State::id_of(surface.wl_surface()) {
            let output = output.as_ref().and_then(|o| self.output_of(o));
            self.emit(Event::FullscreenRequested {
                surface: id,
                fullscreen: true,
                output,
            });
        }
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        if let Some(id) = State::id_of(surface.wl_surface()) {
            self.emit(Event::FullscreenRequested {
                surface: id,
                fullscreen: false,
                output: None,
            });
        }
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        if let Some(id) = State::id_of(surface.wl_surface()) {
            self.emit(Event::MinimizeRequested { surface: id });
        }
    }

    fn show_window_menu(
        &mut self,
        surface: ToplevelSurface,
        _seat: wl_seat::WlSeat,
        serial: Serial,
        location: smithay::utils::Point<i32, smithay::utils::Logical>,
    ) {
        let Some(id) = State::id_of(surface.wl_surface()) else {
            return;
        };
        if self.input_source_for(serial).is_some() {
            self.emit(Event::WindowMenuRequested {
                surface: id,
                at: [location.x, location.y],
            });
        }
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        let Some(id) = State::id_of(surface.wl_surface()) else {
            return;
        };
        if self.surfaces.get(&id).is_some_and(|r| r.mapped) {
            if let Some(r) = self.surfaces.get_mut(&id) {
                r.mapped = false;
            }
            self.emit(Event::Unmapped {
                surface: id,
                role: Role::Toplevel,
            });
        }
        if self.toplevels.remove(&id).is_some() {
            self.emit(Event::ToplevelDestroyed { surface: id });
        }
        self.popup_constraints.remove(&id);
    }

    fn popup_destroyed(&mut self, surface: PopupSurface) {
        let Some(id) = State::id_of(surface.wl_surface()) else {
            return;
        };
        if let Some(grab) = &mut self.popup_grab {
            grab.stack.retain(|p| *p != id);
            if grab.stack.is_empty() {
                self.popup_grab = None;
            }
            self.apply_keyboard_focus();
        }
        if self.surfaces.get(&id).is_some_and(|r| r.mapped) {
            if let Some(r) = self.surfaces.get_mut(&id) {
                r.mapped = false;
            }
            self.emit(Event::Unmapped {
                surface: id,
                role: Role::Popup,
            });
        }
        let root = self.popup_root(id);
        if self.popups.remove(&id).is_some() {
            self.emit(Event::PopupDestroyed { surface: id });
        }
        self.unindex_popup(id);
        self.dirty_windows.insert(root);
    }

    fn app_id_changed(&mut self, surface: ToplevelSurface) {
        let Some(id) = State::id_of(surface.wl_surface()) else {
            return;
        };
        let (_, app_id, _) = Self::toplevel_meta(&surface);
        self.emit(Event::AppIdChanged {
            surface: id,
            app_id: app_id.unwrap_or_default(),
        });
    }

    fn title_changed(&mut self, surface: ToplevelSurface) {
        let Some(id) = State::id_of(surface.wl_surface()) else {
            return;
        };
        let (title, _, _) = Self::toplevel_meta(&surface);
        self.emit(Event::TitleChanged {
            surface: id,
            title: title.unwrap_or_default(),
        });
    }

    fn parent_changed(&mut self, surface: ToplevelSurface) {
        let Some(id) = State::id_of(surface.wl_surface()) else {
            return;
        };
        let parent = surface.parent().as_ref().and_then(State::id_of);
        self.emit(Event::ParentChanged {
            surface: id,
            parent,
        });
    }
}

impl XdgDecorationHandler for State {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        if let Some(rec) =
            State::id_of(toplevel.wl_surface()).and_then(|id| self.toplevels.get_mut(&id))
        {
            rec.has_decoration_object = true;
        }
        self.decoration_changed(&toplevel);
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, mode: XdgDecoMode) {
        if let Some(rec) =
            State::id_of(toplevel.wl_surface()).and_then(|id| self.toplevels.get_mut(&id))
        {
            rec.has_decoration_object = true;
            rec.requested_decoration = Some(match mode {
                XdgDecoMode::ServerSide => DecorationMode::ServerSide,
                _ => DecorationMode::ClientSide,
            });
        }
        self.decoration_changed(&toplevel);
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        if let Some(rec) =
            State::id_of(toplevel.wl_surface()).and_then(|id| self.toplevels.get_mut(&id))
        {
            rec.requested_decoration = None;
        }
        self.decoration_changed(&toplevel);
    }
}
