//! X11 programs through Xwayland, as ordinary windows (`02d` §9.2).
//!
//! Smithay spawns Xwayland (rootless, on a socket pair) and runs its X11 window manager on the
//! Stage thread, inside this crate's small calloop loop whose fd sits in the compositor's epoll
//! set. An X11 window is announced once Xwayland has associated it with a `wl_surface` and it
//! asked to be mapped: a managed window as a toplevel, an override-redirect window (menu,
//! tooltip) as a popup of its parent. Both are named by their `wl_surface`, so commits, buffers,
//! frame callbacks and presentation take the same path as for Wayland windows.
//!
//! Positions: X11 windows keep the position they asked for in X's root coordinates; only their
//! size is ours. An override-redirect window is placed relative to the window it is transient
//! for, or to the X11 window the pointer or keyboard was last on.

use std::borrow::Cow;

use smithay::input::Seat;
use smithay::input::keyboard::{KeyboardTarget, KeysymHandle, ModifiersState};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{IsAlive, Logical, Rectangle, Serial};
use smithay::wayland::seat::WaylandFocus;
use smithay::wayland::selection::SelectionTarget;
use smithay::wayland::selection::primary_selection::{
    clear_primary_selection, current_primary_selection_userdata, request_primary_client_selection,
    set_primary_selection,
};
use smithay::wayland::xwayland_shell::{XWaylandShellHandler, XWaylandShellState};
use smithay::xwayland::xwm::{Reorder, ResizeEdge as X11ResizeEdge, WmWindowProperty, XwmId};
use smithay::xwayland::{X11Surface, X11Wm, XwmHandler};

use crate::event::Event;
use crate::state::{SelectionOwner, State};
use crate::types::*;

/// Keyboard focus: a Wayland surface, or an X11 window, which also needs X input focus.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum KbFocus {
    Surface(WlSurface),
    X11(X11Surface),
}

impl IsAlive for KbFocus {
    fn alive(&self) -> bool {
        match self {
            KbFocus::Surface(s) => s.alive(),
            KbFocus::X11(x) => x.alive(),
        }
    }
}

impl WaylandFocus for KbFocus {
    fn wl_surface(&self) -> Option<Cow<'_, WlSurface>> {
        match self {
            KbFocus::Surface(s) => Some(Cow::Borrowed(s)),
            KbFocus::X11(x) => x.wl_surface().map(Cow::Owned),
        }
    }
}

impl KeyboardTarget<State> for KbFocus {
    fn enter(
        &self,
        seat: &Seat<State>,
        data: &mut State,
        keys: Vec<KeysymHandle<'_>>,
        serial: Serial,
    ) {
        match self {
            KbFocus::Surface(s) => KeyboardTarget::enter(s, seat, data, keys, serial),
            KbFocus::X11(x) => KeyboardTarget::enter(x, seat, data, keys, serial),
        }
    }

    fn leave(&self, seat: &Seat<State>, data: &mut State, serial: Serial) {
        match self {
            KbFocus::Surface(s) => KeyboardTarget::leave(s, seat, data, serial),
            KbFocus::X11(x) => KeyboardTarget::leave(x, seat, data, serial),
        }
    }

    fn key(
        &self,
        seat: &Seat<State>,
        data: &mut State,
        key: KeysymHandle<'_>,
        state: smithay::backend::input::KeyState,
        serial: Serial,
        time: u32,
    ) {
        match self {
            KbFocus::Surface(s) => KeyboardTarget::key(s, seat, data, key, state, serial, time),
            KbFocus::X11(x) => KeyboardTarget::key(x, seat, data, key, state, serial, time),
        }
    }

    fn modifiers(
        &self,
        seat: &Seat<State>,
        data: &mut State,
        modifiers: ModifiersState,
        serial: Serial,
    ) {
        let modifiers = data.stage_mods.unwrap_or(modifiers);
        match self {
            KbFocus::Surface(s) => KeyboardTarget::modifiers(s, seat, data, modifiers, serial),
            KbFocus::X11(x) => KeyboardTarget::modifiers(x, seat, data, modifiers, serial),
        }
    }
}

/// What the compositor knows of one X11 window.
pub(crate) struct X11Rec {
    pub window: X11Surface,
    pub surface: Option<SurfaceId>,
    /// Mapping was asked for and granted.
    pub granted: bool,
    pub announced: bool,
}

fn rect_of(r: Rectangle<i32, Logical>) -> Rect {
    Rect::new(r.loc.x, r.loc.y, r.size.w, r.size.h)
}

fn kind_of(t: SelectionTarget) -> SelectionKind {
    match t {
        SelectionTarget::Clipboard => SelectionKind::Clipboard,
        SelectionTarget::Primary => SelectionKind::Primary,
    }
}

impl State {
    pub(crate) fn x11_rec_of_surface(&self, id: SurfaceId) -> Option<&X11Rec> {
        let wid = self.x11_by_surface.get(&id)?;
        self.x11.get(wid)
    }

    /// The keyboard focus object for a surface: X11 windows also get X input focus.
    pub(crate) fn kb_focus_for(&self, id: SurfaceId) -> Option<KbFocus> {
        if let Some(rec) = self.x11_rec_of_surface(id)
            && !rec.window.is_override_redirect()
        {
            return Some(KbFocus::X11(rec.window.clone()));
        }
        self.wl(id).map(KbFocus::Surface)
    }

    pub(crate) fn is_x11_surface(&self, id: SurfaceId) -> bool {
        self.x11_by_surface.contains_key(&id)
    }

    /// The caller's configure, applied to an X11 window: its size and states.
    pub(crate) fn configure_x11(&mut self, id: SurfaceId, cfg: &ToplevelConfigure) -> bool {
        let Some(rec) = self.x11_rec_of_surface(id) else {
            return false;
        };
        let w = rec.window.clone();
        let geo = w.geometry();
        let size = cfg.size.map(|[a, b]| (a, b).into()).unwrap_or(geo.size);
        let _ = w.configure(Some(Rectangle::new(geo.loc, size)));
        let _ = w.set_activated(cfg.states.activated);
        let _ = w.set_maximized(cfg.states.maximized);
        let _ = w.set_fullscreen(cfg.states.fullscreen);
        let _ = w.set_suspended(cfg.states.suspended);
        if cfg.states.activated
            && let Some(wm) = self.xwm.as_mut()
        {
            let _ = wm.raise_window(&w);
        }
        true
    }

    pub(crate) fn close_x11(&mut self, id: SurfaceId) -> bool {
        match self.x11_rec_of_surface(id) {
            Some(rec) => {
                let _ = rec.window.close();
                true
            }
            None => false,
        }
    }

    /// The X11 window an override-redirect window belongs to.
    fn x11_parent_of(&self, window: &X11Surface) -> Option<SurfaceId> {
        if let Some(parent) = window.is_transient_for()
            && let Some(rec) = self.x11.get(&parent)
        {
            return rec.surface;
        }
        [self.pointer_target, self.effective_keyboard_focus()]
            .into_iter()
            .flatten()
            .find(|id| {
                self.x11_rec_of_surface(*id)
                    .is_some_and(|r| !r.window.is_override_redirect())
            })
    }

    /// Announces an X11 window once it is mapped and has a surface.
    fn x11_try_announce(&mut self, wid: u32) {
        let Some(rec) = self.x11.get(&wid) else {
            return;
        };
        let (Some(id), true, false) = (rec.surface, rec.granted, rec.announced) else {
            return;
        };
        let window = rec.window.clone();
        let client = self
            .xwayland_client
            .as_ref()
            .map(|(_, c)| *c)
            .unwrap_or(ClientId(0));
        if let Some(r) = self.x11.get_mut(&wid) {
            r.announced = true;
        }
        if window.is_override_redirect() {
            let Some(parent) = self.x11_parent_of(&window) else {
                return;
            };
            let parent_loc = self
                .x11_rec_of_surface(parent)
                .map(|r| r.window.geometry().loc)
                .unwrap_or_default();
            let g = window.geometry();
            let geometry = Rect::new(
                g.loc.x - parent_loc.x,
                g.loc.y - parent_loc.y,
                g.size.w,
                g.size.h,
            );
            if let Some(r) = self.surfaces.get_mut(&id) {
                r.role = Some(Role::Popup);
            }
            self.x11_popups.insert(id, (parent, geometry));
            self.index_popup(id);
            let root = self.popup_root(parent);
            let positioner = Positioner {
                size: [g.size.w, g.size.h],
                anchor_rect: geometry,
                anchor: 0,
                gravity: 0,
                constraint_adjustment: 0,
                offset: [0, 0],
                reactive: false,
            };
            self.emit(Event::PopupCreated {
                surface: id,
                parent,
                root,
                geometry,
                positioner,
            });
            self.dirty_windows.insert(root);
        } else {
            if let Some(r) = self.surfaces.get_mut(&id) {
                r.role = Some(Role::Toplevel);
            }
            let parent = window
                .is_transient_for()
                .and_then(|p| self.x11.get(&p))
                .and_then(|r| r.surface);
            let size = |s: Option<smithay::utils::Size<i32, Logical>>| {
                s.map(|s| [s.w, s.h]).unwrap_or([0, 0])
            };
            self.emit(Event::ToplevelCreated {
                surface: id,
                client,
            });
            self.emit(Event::ToplevelNeedsConfigure {
                surface: id,
                title: Some(window.title()).filter(|t| !t.is_empty()),
                app_id: Some(window.class()).filter(|c| !c.is_empty()),
                parent,
                min_size: size(window.min_size()),
                max_size: size(window.max_size()),
            });
        }
        self.update_mapping(id);
        self.dirty_windows
            .insert(self.window_root_of(id).unwrap_or(id));
    }

    /// An X11 window leaves the canvas: unmapped on the X side, destroyed, or its surface went
    /// away (Xwayland makes a new surface each time a window is mapped). It ends like a Wayland
    /// window, and a later map announces it afresh with its new surface.
    /// Pings an X11 window's program (`_NET_WM_PING`); false when the window does not take part
    /// in the protocol. One ping is timed per window until it is answered.
    pub(crate) fn x11_ping(&mut self, id: SurfaceId) -> bool {
        let Some(rec) = self.x11_by_surface.get(&id).and_then(|w| self.x11.get(w)) else {
            return false;
        };
        let t = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
        let stamp = (t.tv_sec as u64 * 1000 + t.tv_nsec as u64 / 1_000_000) as u32;
        if !matches!(rec.window.ping(stamp), Ok(true)) {
            return false;
        }
        self.x11_pings
            .entry(id)
            .or_insert((std::time::Instant::now(), false));
        true
    }

    /// The program of an X11 window, from `_NET_WM_PID` (to end one that stopped answering).
    pub(crate) fn x11_pid(&self, id: SurfaceId) -> Option<u32> {
        self.x11_by_surface
            .get(&id)
            .and_then(|w| self.x11.get(w))
            .and_then(|r| r.window.pid())
    }

    /// The process of an X11 window's program as the X server knows it (XRes: the peer of its
    /// connection), not the `_NET_WM_PID` the program claims. One round trip to Xwayland, which
    /// answers whatever its clients do; asked only when the user ends a program that stopped
    /// answering.
    pub(crate) fn x11_client_pid(&self, id: SurfaceId) -> Option<u32> {
        let rec = self.x11_by_surface.get(&id).and_then(|w| self.x11.get(w))?;
        rec.window.get_client_pid().ok().filter(|p| *p > 0)
    }

    fn x11_withdraw(&mut self, wid: u32) {
        let Some(rec) = self.x11.get_mut(&wid) else {
            return;
        };
        let announced = std::mem::replace(&mut rec.announced, false);
        let Some(id) = rec.surface.take() else { return };
        self.x11_pings.remove(&id);
        let override_redirect = rec.window.is_override_redirect();
        self.x11_by_surface.remove(&id);
        if !announced {
            return;
        }
        let root = self.window_root_of(id);
        let role = if override_redirect {
            Role::Popup
        } else {
            Role::Toplevel
        };
        if self.surfaces.get(&id).is_some_and(|r| r.mapped) {
            if let Some(r) = self.surfaces.get_mut(&id) {
                r.mapped = false;
            }
            self.emit(Event::Unmapped { surface: id, role });
        }
        if self.x11_popups.remove(&id).is_some() {
            self.unindex_popup(id);
            self.emit(Event::PopupDestroyed { surface: id });
            if let Some(root) = root.filter(|r| *r != id) {
                self.dirty_windows.insert(root);
            }
        } else {
            self.emit(Event::ToplevelDestroyed { surface: id });
        }
    }

    /// A surface is being destroyed; if it was an X11 window's, that window leaves the canvas.
    pub(crate) fn x11_surface_destroyed(&mut self, id: SurfaceId) {
        if let Some(wid) = self.x11_by_surface.get(&id).copied() {
            self.x11_withdraw(wid);
        }
    }

    /// The Wayland selection a program set, offered to X11 programs too.
    pub(crate) fn x11_offer_selection(
        &mut self,
        kind: SelectionKind,
        mime_types: Option<Vec<String>>,
    ) {
        let target = match kind {
            SelectionKind::Clipboard => SelectionTarget::Clipboard,
            SelectionKind::Primary => SelectionTarget::Primary,
        };
        if let Some(wm) = self.xwm.as_mut() {
            let _ = wm.new_selection(target, mime_types);
        }
    }
}

impl XWaylandShellHandler for State {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.xwayland_shell
    }

    fn surface_associated(&mut self, _xwm: XwmId, wl_surface: WlSurface, window: X11Surface) {
        let Some(id) = State::id_of(&wl_surface) else {
            return;
        };
        let wid = window.window_id();
        if let Some(rec) = self.x11.get_mut(&wid) {
            rec.surface = Some(id);
        }
        self.x11_by_surface.insert(id, wid);
        self.x11_try_announce(wid);
    }
}

impl XwmHandler for State {
    fn xwm_state(&mut self, _xwm: XwmId) -> &mut X11Wm {
        self.xwm
            .as_mut()
            .expect("the X11 window manager is running while its events arrive")
    }

    fn new_window(&mut self, _xwm: XwmId, window: X11Surface) {
        self.x11.insert(
            window.window_id(),
            X11Rec {
                window,
                surface: None,
                granted: false,
                announced: false,
            },
        );
    }

    fn new_override_redirect_window(&mut self, _xwm: XwmId, window: X11Surface) {
        if self.xdnd_owns(window.window_id()) {
            return;
        }
        self.x11.insert(
            window.window_id(),
            X11Rec {
                window,
                surface: None,
                granted: false,
                announced: false,
            },
        );
    }

    fn map_window_request(&mut self, _xwm: XwmId, window: X11Surface) {
        let _ = window.set_mapped(true);
        let _ = window.configure(Some(window.geometry()));
        if let Some(wm) = self.xwm.as_mut() {
            let _ = wm.raise_window(&window);
        }
        let wid = window.window_id();
        if let Some(rec) = self.x11.get_mut(&wid) {
            rec.granted = true;
        }
        self.x11_try_announce(wid);
    }

    fn mapped_override_redirect_window(&mut self, _xwm: XwmId, window: X11Surface) {
        let wid = window.window_id();
        if let Some(rec) = self.x11.get_mut(&wid) {
            rec.granted = true;
        }
        self.x11_try_announce(wid);
    }

    fn unmapped_window(&mut self, _xwm: XwmId, window: X11Surface) {
        if !window.is_override_redirect() {
            let _ = window.set_mapped(false);
        }
        let wid = window.window_id();
        if let Some(rec) = self.x11.get_mut(&wid) {
            rec.granted = false;
        }
        self.x11_withdraw(wid);
    }

    fn pong(&mut self, _xwm: XwmId, window: X11Surface, _timestamp: u32) {
        let Some(id) = self.x11.get(&window.window_id()).and_then(|r| r.surface) else {
            return;
        };
        if let Some((_, true)) = self.x11_pings.remove(&id) {
            self.emit(Event::WindowResponsive { window: id });
        }
    }

    fn destroyed_window(&mut self, _xwm: XwmId, window: X11Surface) {
        let wid = window.window_id();
        self.x11_withdraw(wid);
        self.x11.remove(&wid);
    }

    fn configure_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        _reorder: Option<Reorder>,
    ) {
        let mut g = window.geometry();
        if let Some(x) = x {
            g.loc.x = x;
        }
        if let Some(y) = y {
            g.loc.y = y;
        }
        if let Some(w) = w {
            g.size.w = w as i32;
        }
        if let Some(h) = h {
            g.size.h = h as i32;
        }
        let _ = window.configure(Some(g));
    }

    fn configure_notify(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        geometry: Rectangle<i32, Logical>,
        _above: Option<u32>,
    ) {
        let Some(id) = self.x11.get(&window.window_id()).and_then(|r| r.surface) else {
            return;
        };
        let Some((parent, _)) = self.x11_popups.get(&id).copied() else {
            return;
        };
        let parent_loc = self
            .x11_rec_of_surface(parent)
            .map(|r| r.window.geometry().loc)
            .unwrap_or_default();
        let g = rect_of(geometry);
        let rel = Rect::new(g.x - parent_loc.x, g.y - parent_loc.y, g.w, g.h);
        self.x11_popups.insert(id, (parent, rel));
        self.emit(Event::PopupRepositioned {
            surface: id,
            geometry: rel,
        });
        let root = self.popup_root(parent);
        self.dirty_windows.insert(root);
    }

    fn property_notify(&mut self, _xwm: XwmId, window: X11Surface, property: WmWindowProperty) {
        let Some(id) = self
            .x11
            .get(&window.window_id())
            .filter(|r| r.announced)
            .and_then(|r| r.surface)
        else {
            return;
        };
        match property {
            WmWindowProperty::Title => self.emit(Event::TitleChanged {
                surface: id,
                title: window.title(),
            }),
            WmWindowProperty::Class => self.emit(Event::AppIdChanged {
                surface: id,
                app_id: window.class(),
            }),
            WmWindowProperty::TransientFor => {
                let parent = window
                    .is_transient_for()
                    .and_then(|p| self.x11.get(&p))
                    .and_then(|r| r.surface);
                self.emit(Event::ParentChanged {
                    surface: id,
                    parent,
                });
            }
            _ => {}
        }
    }

    fn maximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(id) = self.x11.get(&window.window_id()).and_then(|r| r.surface) {
            self.emit(Event::MaximizeRequested {
                surface: id,
                maximized: true,
            });
        }
    }

    fn unmaximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(id) = self.x11.get(&window.window_id()).and_then(|r| r.surface) {
            self.emit(Event::MaximizeRequested {
                surface: id,
                maximized: false,
            });
        }
    }

    fn fullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(id) = self.x11.get(&window.window_id()).and_then(|r| r.surface) {
            self.emit(Event::FullscreenRequested {
                surface: id,
                fullscreen: true,
                output: None,
            });
        }
    }

    fn unfullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(id) = self.x11.get(&window.window_id()).and_then(|r| r.surface) {
            self.emit(Event::FullscreenRequested {
                surface: id,
                fullscreen: false,
                output: None,
            });
        }
    }

    fn minimize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(id) = self.x11.get(&window.window_id()).and_then(|r| r.surface) {
            self.emit(Event::MinimizeRequested { surface: id });
        }
    }

    fn resize_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        _button: u32,
        edge: X11ResizeEdge,
    ) {
        let Some(id) = self.x11.get(&window.window_id()).and_then(|r| r.surface) else {
            return;
        };
        let edges = match edge {
            X11ResizeEdge::Top => Edges {
                top: true,
                ..Edges::default()
            },
            X11ResizeEdge::Bottom => Edges {
                bottom: true,
                ..Edges::default()
            },
            X11ResizeEdge::Left => Edges {
                left: true,
                ..Edges::default()
            },
            X11ResizeEdge::Right => Edges {
                right: true,
                ..Edges::default()
            },
            X11ResizeEdge::TopLeft => Edges {
                top: true,
                left: true,
                ..Edges::default()
            },
            X11ResizeEdge::TopRight => Edges {
                top: true,
                right: true,
                ..Edges::default()
            },
            X11ResizeEdge::BottomLeft => Edges {
                bottom: true,
                left: true,
                ..Edges::default()
            },
            X11ResizeEdge::BottomRight => Edges {
                bottom: true,
                right: true,
                ..Edges::default()
            },
        };
        self.emit(Event::ResizeRequested {
            surface: id,
            edges,
            source: InputSource::Pointer,
        });
    }

    fn move_request(&mut self, _xwm: XwmId, window: X11Surface, _button: u32) {
        if let Some(id) = self.x11.get(&window.window_id()).and_then(|r| r.surface) {
            self.emit(Event::MoveRequested {
                surface: id,
                source: InputSource::Pointer,
            });
        }
    }

    fn allow_selection_access(&mut self, _xwm: XwmId, _selection: SelectionTarget) -> bool {
        self.effective_keyboard_focus()
            .is_some_and(|id| self.is_x11_surface(id))
    }

    fn send_selection(
        &mut self,
        _xwm: XwmId,
        selection: SelectionTarget,
        mime_type: String,
        fd: std::os::fd::OwnedFd,
    ) {
        match selection {
            SelectionTarget::Clipboard => self.clipboard_to_x11(mime_type, fd),
            SelectionTarget::Primary => {
                if current_primary_selection_userdata(&self.seat)
                    .is_some_and(|u| *u == SelectionOwner::Native)
                {
                    self.emit(Event::SelectionRequested {
                        kind: kind_of(selection),
                        mime_type,
                        fd,
                    });
                } else {
                    let _ = request_primary_client_selection(&self.seat, mime_type, fd);
                }
            }
        }
    }

    fn new_selection(&mut self, _xwm: XwmId, selection: SelectionTarget, mime_types: Vec<String>) {
        match selection {
            SelectionTarget::Clipboard => {
                self.set_clipboard(crate::datadevice::Clipboard::X11(mime_types), true)
            }
            SelectionTarget::Primary => {
                let seat = self.seat.clone();
                set_primary_selection(&self.dh, &seat, mime_types.clone(), SelectionOwner::X11);
                self.emit(Event::SelectionChanged {
                    kind: kind_of(selection),
                    mime_types: Some(mime_types),
                });
            }
        }
    }

    fn cleared_selection(&mut self, _xwm: XwmId, selection: SelectionTarget) {
        match selection {
            SelectionTarget::Clipboard => {
                if self.clipboard_is_x11() {
                    self.set_clipboard(crate::datadevice::Clipboard::Empty, true);
                }
            }
            SelectionTarget::Primary => {
                let seat = self.seat.clone();
                if current_primary_selection_userdata(&seat)
                    .is_some_and(|u| *u == SelectionOwner::X11)
                {
                    clear_primary_selection(&self.dh, &seat);
                    self.emit(Event::SelectionChanged {
                        kind: kind_of(selection),
                        mime_types: None,
                    });
                }
            }
        }
    }

    fn xwm_event(
        &mut self,
        _xwm: XwmId,
        event: &smithay::reexports::x11rb::protocol::Event,
    ) -> bool {
        self.xdnd_event(event)
    }

    fn disconnected(&mut self, _xwm: XwmId) {
        self.xdnd_stop();
        self.xwm = None;
        self.emit(Event::XwaylandExited);
    }
}
