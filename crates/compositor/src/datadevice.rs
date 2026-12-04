//! The clipboard and drag-and-drop (`wl_data_device_manager` v3), served here rather than by
//! Smithay so that a drag released over no program can land on the native canvas (`05d` §11,
//! `02e` §10.2): the Stage accepts it, reads the data through a pipe, and finishes it.
//!
//! The compositor never reads selection or drag data itself. While a drag runs, the Stage's
//! pointer target names the program surface under the pointer, or nothing for the canvas; the
//! seat routes the pointer here instead of to programs, which see no pointer during a drag.

use std::os::fd::{AsFd, OwnedFd};
use std::sync::Mutex;

use smithay::reexports::wayland_server::backend::ClientId as WlClientId;
use smithay::reexports::wayland_server::protocol::wl_data_device::{self, WlDataDevice};
use smithay::reexports::wayland_server::protocol::wl_data_device_manager::{
    self, DndAction, WlDataDeviceManager,
};
use smithay::reexports::wayland_server::protocol::wl_data_offer::{self, WlDataOffer};
use smithay::reexports::wayland_server::protocol::wl_data_source::{self, WlDataSource};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};
use smithay::utils::{SERIAL_COUNTER, Serial};
use smithay::wayland::compositor;
use smithay::wayland::selection::SelectionTarget;

use crate::event::Event;
use crate::selection::SelectionError;
use crate::state::State;
use crate::types::*;

/// The role of a drag icon surface.
pub(crate) const DND_ICON_ROLE: &str = "dnd_icon";

/// Who holds the clipboard.
#[derive(Default)]
pub(crate) enum Clipboard {
    #[default]
    Empty,
    Program(WlDataSource),
    /// The Stage (a copy from a native field): programs that paste ask it to write.
    Native(Vec<String>),
    /// An X11 program, through Smithay's window manager.
    X11(Vec<String>),
}

#[derive(Default)]
pub(crate) struct DataDevices {
    devices: Vec<WlDataDevice>,
    clipboard: Clipboard,
    /// Bumped at every clipboard change: an offer made for an older one reads nothing.
    generation: u64,
    /// The client whose devices were last given the clipboard.
    focus: Option<WlClientId>,
    drag: Option<Drag>,
    /// What the canvas accepts during the current drag (the Stage's choice).
    canvas_accept: Option<(String, DropAction)>,
    /// A drop on a program waiting for `finish`, or on the canvas waiting for the Stage.
    dropped: Option<Dropped>,
}

struct Drag {
    source: Option<WlDataSource>,
    /// What the canvas offers when the drag is native content's (`start_canvas_drag`).
    canvas: Option<CanvasSource>,
    /// The program surface the drag began on; none for native content.
    origin: Option<WlSurface>,
    target: DragTarget,
    /// The touch point that drags, or `None` for the pointer.
    touch_slot: Option<u32>,
    /// An X11 program's drag through XDND (`xdnd.rs`, X-10): its types are the source's.
    x11: bool,
}

/// Native content dragged into programs: what the Stage offers (`05d` §11).
struct CanvasSource {
    mime_types: Vec<String>,
    actions: DndAction,
}

enum DragTarget {
    None,
    Program {
        surface: WlSurface,
        offers: Vec<WlDataOffer>,
    },
    /// An X11 window, through XDND (`xdnd.rs`, X-10).
    X11 {
        surface: WlSurface,
    },
    Canvas,
}

enum Dropped {
    Program {
        offers: Vec<WlDataOffer>,
    },
    Canvas {
        source: WlDataSource,
    },
    /// On an X11 window, until its `XdndFinished`: the program's source, or native content's.
    X11 {
        source: Option<WlDataSource>,
        canvas: bool,
    },
    /// An X11 program's drag on the canvas, until the Stage has read it: the action it took.
    CanvasX11 {
        mime_types: Vec<String>,
        action: DropAction,
    },
}

/// `wl_data_source` user data.
pub(crate) struct SourceData(Mutex<SourceInner>);

struct SourceInner {
    mime_types: Vec<String>,
    actions: DndAction,
    used: bool,
}

/// `wl_data_offer` user data.
pub(crate) struct OfferData {
    kind: OfferKind,
    inner: Mutex<OfferInner>,
}

enum OfferKind {
    Selection {
        generation: u64,
    },
    Drag {
        source: Option<WlDataSource>,
    },
    /// An offer of native content: what the program chooses and asks for goes to the Stage.
    Canvas {
        surface: Option<SurfaceId>,
    },
    /// An offer of an X11 program's drag: what the program chooses goes to the X11 source
    /// (`XdndStatus`), what it reads is converted from `XdndSelection`.
    X11,
}

struct OfferInner {
    mime_types: Vec<String>,
    source_actions: DndAction,
    accepted: Option<String>,
    chosen: DndAction,
    active: bool,
    dropped: bool,
    finished: bool,
}

impl OfferInner {
    fn new(mime_types: Vec<String>, source_actions: DndAction) -> Self {
        Self {
            mime_types,
            source_actions,
            accepted: None,
            chosen: DndAction::empty(),
            active: true,
            dropped: false,
            finished: false,
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn source_info(source: &WlDataSource) -> (Vec<String>, DndAction) {
    source
        .data::<SourceData>()
        .map(|d| {
            let s = lock(&d.0);
            (s.mime_types.clone(), s.actions)
        })
        .unwrap_or((Vec::new(), DndAction::empty()))
}

/// The action a drop performs: the target's preference when the source allows it, else copy,
/// move, ask in that order.
fn choose(available: DndAction, preferred: DndAction) -> DndAction {
    if !preferred.is_empty() && available.contains(preferred) {
        return preferred;
    }
    [DndAction::Copy, DndAction::Move, DndAction::Ask]
        .into_iter()
        .find(|a| available.contains(*a))
        .unwrap_or(DndAction::empty())
}

fn dnd_of(a: DropAction) -> DndAction {
    match a {
        DropAction::Copy => DndAction::Copy,
        DropAction::Move => DndAction::Move,
        DropAction::Ask => DndAction::Ask,
    }
}

/// The single action a program chose, in the Stage's terms; none while it chose nothing.
fn drop_action(a: DndAction) -> Option<DropAction> {
    if a == DndAction::Copy {
        Some(DropAction::Copy)
    } else if a == DndAction::Move {
        Some(DropAction::Move)
    } else if a == DndAction::Ask {
        Some(DropAction::Ask)
    } else {
        None
    }
}

fn single_action(a: DndAction) -> bool {
    a.is_empty() || a == DndAction::Copy || a == DndAction::Move || a == DndAction::Ask
}

impl State {
    fn clipboard_types(&self) -> Option<Vec<String>> {
        match &self.dd.clipboard {
            Clipboard::Empty => None,
            Clipboard::Program(s) => Some(source_info(s).0),
            Clipboard::Native(m) | Clipboard::X11(m) => Some(m.clone()),
        }
    }

    /// Gives one device the current clipboard as a fresh offer (or none).
    fn offer_clipboard(&mut self, device: &WlDataDevice) {
        let Some(mime_types) = self.clipboard_types() else {
            device.selection(None);
            return;
        };
        let Some(client) = device.client() else {
            return;
        };
        let data = OfferData {
            kind: OfferKind::Selection {
                generation: self.dd.generation,
            },
            inner: Mutex::new(OfferInner::new(mime_types.clone(), DndAction::empty())),
        };
        let Ok(offer) = client.create_resource::<WlDataOffer, OfferData, State>(
            &self.dh,
            device.version(),
            data,
        ) else {
            return;
        };
        device.data_offer(&offer);
        for m in mime_types {
            offer.offer(m);
        }
        device.selection(Some(&offer));
    }

    fn devices_of(&self, client: &WlClientId) -> Vec<WlDataDevice> {
        self.dd
            .devices
            .iter()
            .filter(|d| d.client().is_some_and(|c| c.id() == *client))
            .cloned()
            .collect()
    }

    /// The keyboard went to another client: its devices get the clipboard (`02e` §10.2).
    pub(crate) fn clipboard_focus_changed(&mut self, client: Option<WlClientId>) {
        if self.dd.focus == client {
            return;
        }
        self.dd.focus = client.clone();
        if let Some(c) = client {
            for d in self.devices_of(&c) {
                self.offer_clipboard(&d);
            }
        }
    }

    /// A new holder of the clipboard: the old program source is cancelled, the focused program
    /// and X11 programs are told, and the caller hears of it when `report` (a program's or an
    /// X11 program's change, not the caller's own).
    pub(crate) fn set_clipboard(&mut self, new: Clipboard, report: bool) {
        let old = std::mem::replace(&mut self.dd.clipboard, new);
        if let Clipboard::Program(o) = &old
            && !matches!(&self.dd.clipboard, Clipboard::Program(n) if n == o)
            && o.is_alive()
        {
            o.cancelled();
        }
        self.dd.generation += 1;
        if let Some(c) = self.dd.focus.clone() {
            for d in self.devices_of(&c) {
                self.offer_clipboard(&d);
            }
        }
        let types = self.clipboard_types();
        match &self.dd.clipboard {
            Clipboard::X11(_) => {}
            _ => self.x11_offer_selection(SelectionKind::Clipboard, types.clone()),
        }
        if report {
            self.emit(Event::SelectionChanged {
                kind: SelectionKind::Clipboard,
                mime_types: types,
            });
        }
    }

    pub(crate) fn clipboard_is_x11(&self) -> bool {
        matches!(self.dd.clipboard, Clipboard::X11(_))
    }

    /// The caller reads the clipboard: a program's or an X11 program's.
    pub(crate) fn request_clipboard(
        &mut self,
        mime_type: String,
        fd: OwnedFd,
    ) -> Result<(), SelectionError> {
        match &self.dd.clipboard {
            Clipboard::Program(s) if source_info(s).0.contains(&mime_type) => {
                s.send(mime_type, fd.as_fd());
                Ok(())
            }
            Clipboard::X11(m) if m.contains(&mime_type) => {
                let handle = self.loop_handle.clone();
                match self.xwm.as_mut() {
                    Some(wm) => wm
                        .send_selection(SelectionTarget::Clipboard, mime_type, fd, handle)
                        .map_err(|_| SelectionError::Unavailable),
                    None => Err(SelectionError::Unavailable),
                }
            }
            _ => Err(SelectionError::Unavailable),
        }
    }

    /// An X11 program reads a Wayland or native clipboard.
    pub(crate) fn clipboard_to_x11(&mut self, mime_type: String, fd: OwnedFd) {
        match &self.dd.clipboard {
            Clipboard::Program(s) => s.send(mime_type, fd.as_fd()),
            Clipboard::Native(_) => self.emit(Event::SelectionRequested {
                kind: SelectionKind::Clipboard,
                mime_type,
                fd,
            }),
            _ => {}
        }
    }

    fn clipboard_offer_receive(&mut self, generation: u64, mime_type: String, fd: OwnedFd) {
        if generation != self.dd.generation {
            return;
        }
        match &self.dd.clipboard {
            Clipboard::Program(s) => {
                if source_info(s).0.contains(&mime_type) {
                    s.send(mime_type, fd.as_fd());
                }
            }
            Clipboard::Native(m) => {
                if m.contains(&mime_type) {
                    self.emit(Event::SelectionRequested {
                        kind: SelectionKind::Clipboard,
                        mime_type,
                        fd,
                    });
                }
            }
            Clipboard::X11(m) => {
                if m.contains(&mime_type) {
                    let handle = self.loop_handle.clone();
                    if let Some(wm) = self.xwm.as_mut() {
                        let _ =
                            wm.send_selection(SelectionTarget::Clipboard, mime_type, fd, handle);
                    }
                }
            }
            Clipboard::Empty => {}
        }
    }

    pub(crate) fn drag_active(&self) -> bool {
        self.dd.drag.is_some()
    }

    fn start_drag(
        &mut self,
        device: &WlDataDevice,
        source: Option<WlDataSource>,
        origin: WlSurface,
        icon: Option<WlSurface>,
        serial: Serial,
    ) {
        let ptr = self.seat.get_pointer();
        let by_pointer = ptr.as_ref().is_some_and(|p| p.has_grab(serial));
        let touch_slot = match by_pointer {
            true => None,
            false => self
                .seat
                .get_touch()
                .filter(|t| t.has_grab(serial))
                .and_then(|t| t.grab_start_data())
                .map(|g| i32::from(g.slot) as u32),
        };
        if (!by_pointer && touch_slot.is_none())
            || self.dd.drag.is_some()
            || !origin.id().same_client_as(&device.id())
        {
            if let Some(s) = source {
                s.cancelled();
            }
            return;
        }
        if let Some(icon) = &icon
            && compositor::give_role(icon, DND_ICON_ROLE).is_err()
        {
            device.post_error(
                wl_data_device::Error::Role,
                "the drag icon already has another role",
            );
            return;
        }
        let icon = icon.as_ref().and_then(State::id_of);
        if let Some(i) = icon
            && let Some(r) = self.surfaces.get_mut(&i)
        {
            r.role = Some(Role::DragIcon);
        }
        let mime_types = source
            .as_ref()
            .map(|s| source_info(s).0)
            .unwrap_or_default();
        if let Some(ptr) = ptr.filter(|_| by_pointer) {
            ptr.unset_grab(self, SERIAL_COUNTER.next_serial(), 0);
            let location = ptr.current_location();
            ptr.motion(
                self,
                None,
                &smithay::input::pointer::MotionEvent {
                    location,
                    serial: SERIAL_COUNTER.next_serial(),
                    time: 0,
                },
            );
            ptr.frame(self);
            self.pointer_target = None;
        }
        let origin_id = State::id_of(&origin);
        self.dd.canvas_accept = None;
        self.dd.drag = Some(Drag {
            source,
            canvas: None,
            origin: Some(origin),
            target: DragTarget::None,
            touch_slot,
            x11: false,
        });
        self.emit(Event::DragStarted {
            mime_types,
            icon,
            origin: origin_id,
        });
    }

    /// Native content starts a drag that programs may take (`05d` §11); see
    /// [`crate::Compositor::start_canvas_drag`].
    pub(crate) fn start_canvas_drag(
        &mut self,
        mime_types: Vec<String>,
        actions: &[DropAction],
        touch_slot: Option<u32>,
    ) -> bool {
        let actions = actions
            .iter()
            .fold(DndAction::empty(), |a, b| a | dnd_of(*b));
        if self.dd.drag.is_some() || self.is_locked() || mime_types.is_empty() || actions.is_empty()
        {
            return false;
        }
        if touch_slot.is_none()
            && let Some(ptr) = self.seat.get_pointer()
        {
            let location = ptr.current_location();
            ptr.motion(
                self,
                None,
                &smithay::input::pointer::MotionEvent {
                    location,
                    serial: SERIAL_COUNTER.next_serial(),
                    time: 0,
                },
            );
            ptr.frame(self);
            self.pointer_target = None;
            self.refresh_constraints();
        }
        self.dd.canvas_accept = None;
        self.dd.drag = Some(Drag {
            source: None,
            canvas: Some(CanvasSource {
                mime_types,
                actions,
            }),
            origin: None,
            target: DragTarget::None,
            touch_slot,
            x11: false,
        });
        true
    }

    /// A drag runs and the pointer moves it.
    pub(crate) fn drag_by_pointer(&self) -> bool {
        self.dd
            .drag
            .as_ref()
            .is_some_and(|d| d.touch_slot.is_none())
    }

    /// The touch point that moves the drag, if a touch began it.
    pub(crate) fn drag_touch_slot(&self) -> Option<u32> {
        self.dd.drag.as_ref().and_then(|d| d.touch_slot)
    }

    /// The Stage's pointer target during a drag: a program surface, or nothing (the canvas).
    pub(crate) fn drag_motion(&mut self, target: Option<(SurfaceId, [f64; 2])>, time_ms: u32) {
        let target = target.and_then(|(id, p)| self.wl(id).map(|s| (s, p)));
        let Some(drag) = self.dd.drag.as_ref() else {
            return;
        };
        let same = match (&drag.target, &target) {
            (DragTarget::Program { surface, .. } | DragTarget::X11 { surface }, Some((s, _))) => {
                surface == s
            }
            (DragTarget::Canvas, None) => true,
            _ => false,
        };
        let x11 = drag.x11;
        if same {
            match (&drag.target, &target) {
                (DragTarget::Program { surface, .. }, Some((_, p))) => {
                    for d in surface
                        .client()
                        .map(|c| self.devices_of(&c.id()))
                        .unwrap_or_default()
                    {
                        d.motion(time_ms, p[0], p[1]);
                    }
                }
                (DragTarget::X11 { .. }, Some((_, p))) => {
                    let p = *p;
                    self.xdnd_position(p);
                }
                _ => {}
            }
        } else {
            self.drag_leave();
            match target {
                Some((surface, p))
                    if State::id_of(&surface).is_some_and(|id| self.is_x11_surface(id)) =>
                {
                    self.drag_enter_x11(surface, p)
                }
                Some((surface, p)) => self.drag_enter_program(surface, p),
                None => self.drag_enter_canvas(),
            }
            if x11 {
                self.xdnd_in_status();
            }
        }
        if x11 {
            self.xdnd_nudge();
        }
    }

    fn drag_leave(&mut self) {
        let Some(drag) = self.dd.drag.as_mut() else {
            return;
        };
        let old = std::mem::replace(&mut drag.target, DragTarget::None);
        if let DragTarget::X11 { .. } = old {
            self.xdnd_leave();
            return;
        }
        if let DragTarget::Program { surface, offers } = old {
            for o in &offers {
                if let Some(d) = o.data::<OfferData>() {
                    lock(&d.inner).active = false;
                }
            }
            if let Some(c) = surface.client() {
                for d in self.devices_of(&c.id()) {
                    d.leave();
                }
            }
        }
    }

    fn drag_enter_program(&mut self, surface: WlSurface, p: [f64; 2]) {
        let Some(drag) = self.dd.drag.as_ref() else {
            return;
        };
        if drag.canvas.is_some() {
            self.canvas_drag_enter(surface, p);
            return;
        }
        if drag.x11 {
            self.x11_drag_enter(surface, p);
            return;
        }
        let source = drag.source.clone();
        let reaches = source.is_some()
            || drag
                .origin
                .as_ref()
                .is_some_and(|o| o.id().same_client_as(&surface.id()));
        if let Some(s) = &source {
            s.target(None);
            if s.version() >= 3 {
                s.action(DndAction::empty());
            }
        }
        let mut offers = Vec::new();
        if reaches && let Some(client) = surface.client() {
            let serial = SERIAL_COUNTER.next_serial();
            let (mime_types, actions) = source
                .as_ref()
                .map(source_info)
                .unwrap_or((Vec::new(), DndAction::empty()));
            for d in self.devices_of(&client.id()) {
                let offer = source.as_ref().and_then(|s| {
                    let data = OfferData {
                        kind: OfferKind::Drag {
                            source: Some(s.clone()),
                        },
                        inner: Mutex::new(OfferInner::new(mime_types.clone(), actions)),
                    };
                    client
                        .create_resource::<WlDataOffer, OfferData, State>(
                            &self.dh,
                            d.version(),
                            data,
                        )
                        .ok()
                });
                if let Some(o) = &offer {
                    d.data_offer(o);
                    for m in &mime_types {
                        o.offer(m.clone());
                    }
                    if o.version() >= 3 {
                        o.source_actions(actions);
                    }
                    offers.push(o.clone());
                }
                d.enter(serial.into(), &surface, p[0], p[1], offer.as_ref());
            }
        }
        if let Some(drag) = self.dd.drag.as_mut() {
            drag.target = DragTarget::Program { surface, offers };
        }
    }

    /// A drag over an X11 window: the compositor is the XDND source toward it (X-10). Its types
    /// and actions are the program's source's or native content's; a drag without a source
    /// offers nothing outside its own program.
    fn drag_enter_x11(&mut self, surface: WlSurface, p: [f64; 2]) {
        let Some(drag) = self.dd.drag.as_mut() else {
            return;
        };
        let x11_types = drag
            .x11
            .then(|| self.xdnd.as_ref().and_then(|x| x.in_types()))
            .flatten();
        let Some(drag) = self.dd.drag.as_mut() else {
            return;
        };
        let offer = match (&drag.source, &drag.canvas, x11_types) {
            (Some(s), _, _) => Some(source_info(s)),
            (None, Some(c), _) => Some((c.mime_types.clone(), c.actions)),
            (None, None, Some(types)) => Some((types, DndAction::Copy | DndAction::Move)),
            (None, None, None) => None,
        };
        if let Some(s) = &drag.source {
            s.target(None);
            if s.version() >= 3 {
                s.action(DndAction::empty());
            }
        }
        let canvas = drag.canvas.is_some();
        let id = State::id_of(&surface);
        drag.target = DragTarget::X11 { surface };
        if canvas {
            self.emit(Event::CanvasDragTarget {
                surface: id,
                mime_type: None,
                action: None,
            });
        }
        if let (Some(id), Some((mime_types, actions))) = (id, offer)
            && !mime_types.is_empty()
        {
            self.xdnd_enter(id, p, &mime_types, actions);
        }
    }

    /// What the X11 window under a drag said of it (its `XdndStatus`): the program that drags,
    /// or the Stage for native content, hears it as from a Wayland target.
    pub(crate) fn drag_x11_status(
        &mut self,
        surface: SurfaceId,
        mime_type: Option<String>,
        action: Option<DropAction>,
    ) {
        let Some(drag) = self.dd.drag.as_ref() else {
            return;
        };
        if !matches!(&drag.target, DragTarget::X11 { surface: s } if State::id_of(s) == Some(surface))
        {
            return;
        }
        if let Some(s) = &drag.source {
            s.target(mime_type.clone());
            if s.version() >= 3 {
                s.action(action.map(dnd_of).unwrap_or(DndAction::empty()));
            }
        }
        let (canvas, x11) = (drag.canvas.is_some(), drag.x11);
        if canvas {
            self.emit(Event::CanvasDragTarget {
                surface: Some(surface),
                mime_type,
                action,
            });
        }
        if x11 {
            self.xdnd_in_status();
        }
    }

    /// The X11 window a drag was dropped on has its data (its `XdndFinished`): the program that
    /// dragged, or the Stage for native content (a move removes what moved), hears the end.
    pub(crate) fn drag_x11_finished(&mut self, performed: bool, action: Option<DropAction>) {
        let Some(Dropped::X11 { source, canvas }) = self
            .dd
            .dropped
            .take_if(|d| matches!(d, Dropped::X11 { .. }))
        else {
            return;
        };
        if source.is_none() && !canvas && self.xdnd_in_types().is_some() {
            self.xdnd_in_finish(performed, action.filter(|_| performed));
            return;
        }
        if let Some(s) = source.filter(|s| s.is_alive()) {
            if !performed {
                s.cancelled();
            } else if s.version() >= 3 {
                s.dnd_finished();
            }
        }
        if canvas {
            self.emit(Event::CanvasDragFinished {
                action: action.filter(|_| performed),
            });
        }
    }

    /// An X11 program reads the data of a drag over it or dropped on it: the program that drags
    /// writes `mime_type` into `fd`, or the Stage's worker for native content. False when nothing
    /// can.
    pub(crate) fn drag_data_to(&mut self, mime_type: String, fd: OwnedFd) -> bool {
        let (source, canvas) = match (&self.dd.drag, &self.dd.dropped) {
            (Some(d), _) => (d.source.clone(), d.canvas.is_some()),
            (None, Some(Dropped::X11 { source, canvas })) => (source.clone(), *canvas),
            _ => return false,
        };
        match source.filter(|s| s.is_alive()) {
            Some(s) if source_info(&s).0.contains(&mime_type) => {
                s.send(mime_type, fd.as_fd());
                true
            }
            Some(_) => false,
            None if canvas => {
                self.emit(Event::CanvasDragSend { mime_type, fd });
                true
            }
            None => false,
        }
    }

    /// An X11 program's drag over a Wayland program: each of its data devices gets an offer of
    /// the X11 source's types, to copy or move.
    fn x11_drag_enter(&mut self, surface: WlSurface, p: [f64; 2]) {
        let mime_types = self.xdnd_in_types().unwrap_or_default();
        let actions = DndAction::Copy | DndAction::Move;
        let mut offers = Vec::new();
        if let Some(client) = surface.client() {
            let serial = SERIAL_COUNTER.next_serial();
            for d in self.devices_of(&client.id()) {
                let data = OfferData {
                    kind: OfferKind::X11,
                    inner: Mutex::new(OfferInner::new(mime_types.clone(), actions)),
                };
                let offer = client
                    .create_resource::<WlDataOffer, OfferData, State>(&self.dh, d.version(), data)
                    .ok();
                if let Some(o) = &offer {
                    d.data_offer(o);
                    for m in &mime_types {
                        o.offer(m.clone());
                    }
                    if o.version() >= 3 {
                        o.source_actions(actions);
                    }
                    offers.push(o.clone());
                }
                d.enter(serial.into(), &surface, p[0], p[1], offer.as_ref());
            }
        }
        if let Some(drag) = self.dd.drag.as_mut() {
            drag.target = DragTarget::Program { surface, offers };
        }
    }

    /// An X11 program began a drag (`xdnd.rs`): it becomes the Stage's like a Wayland program's
    /// (`DragStarted`). Xwayland keeps the pointer on the source's window, which needs its
    /// motion and its release.
    pub(crate) fn drag_start_x11(&mut self, origin: SurfaceId, mime_types: Vec<String>) {
        if self.dd.drag.is_some() {
            return;
        }
        self.dd.canvas_accept = None;
        self.dd.drag = Some(Drag {
            source: None,
            canvas: None,
            origin: self.wl(origin),
            target: DragTarget::None,
            touch_slot: None,
            x11: true,
        });
        self.emit(Event::DragStarted {
            mime_types,
            icon: None,
            origin: Some(origin),
        });
    }

    /// What the target under an X11 program's drag chose: an action when it takes the data.
    pub(crate) fn drag_x11_source_choice(&self) -> Option<DropAction> {
        let drag = self.dd.drag.as_ref().filter(|d| d.x11)?;
        match &drag.target {
            DragTarget::Program { offers, .. } => offers.iter().find_map(|o| {
                let d = o.data::<OfferData>()?;
                let i = lock(&d.inner);
                i.accepted.as_ref()?;
                if o.version() < 3 {
                    Some(DropAction::Copy)
                } else {
                    drop_action(i.chosen)
                }
            }),
            DragTarget::Canvas => {
                let types = self.xdnd_in_types().unwrap_or_default();
                self.dd
                    .canvas_accept
                    .as_ref()
                    .filter(|(m, _)| types.contains(m))
                    .map(|(_, a)| *a)
            }
            DragTarget::X11 { .. } => self.xdnd_out_choice(),
            DragTarget::None => None,
        }
    }

    /// An X11 program's drag ended on the compositor's side (its time ran out): nothing waits for
    /// it any more.
    pub(crate) fn drag_x11_source_gone(&mut self) {
        if self.dd.drag.as_ref().is_some_and(|d| d.x11) {
            self.drag_leave();
            self.dd.drag = None;
            self.emit(Event::DragEnded {
                target: None,
                validated: false,
            });
        }
        let ours = match &self.dd.dropped {
            Some(Dropped::CanvasX11 { .. }) => true,
            Some(Dropped::Program { offers }) => offers.iter().any(|o| {
                o.data::<OfferData>()
                    .is_some_and(|d| matches!(d.kind, OfferKind::X11))
            }),
            _ => false,
        };
        if ours {
            self.dd.dropped = None;
        }
    }

    /// Native content's drag over a program: each of its data devices gets an offer of the
    /// canvas's types and actions.
    fn canvas_drag_enter(&mut self, surface: WlSurface, p: [f64; 2]) {
        let Some((mime_types, actions)) = self
            .dd
            .drag
            .as_ref()
            .and_then(|d| d.canvas.as_ref())
            .map(|c| (c.mime_types.clone(), c.actions))
        else {
            return;
        };
        let target = State::id_of(&surface);
        let mut offers = Vec::new();
        if let Some(client) = surface.client() {
            let serial = SERIAL_COUNTER.next_serial();
            for d in self.devices_of(&client.id()) {
                let data = OfferData {
                    kind: OfferKind::Canvas { surface: target },
                    inner: Mutex::new(OfferInner::new(mime_types.clone(), actions)),
                };
                let offer = client
                    .create_resource::<WlDataOffer, OfferData, State>(&self.dh, d.version(), data)
                    .ok();
                if let Some(o) = &offer {
                    d.data_offer(o);
                    for m in &mime_types {
                        o.offer(m.clone());
                    }
                    if o.version() >= 3 {
                        o.source_actions(actions);
                    }
                    offers.push(o.clone());
                }
                d.enter(serial.into(), &surface, p[0], p[1], offer.as_ref());
            }
        }
        if let Some(drag) = self.dd.drag.as_mut() {
            drag.target = DragTarget::Program { surface, offers };
        }
        self.emit(Event::CanvasDragTarget {
            surface: target,
            mime_type: None,
            action: None,
        });
    }

    fn drag_enter_canvas(&mut self) {
        let accept = self.dd.canvas_accept.clone();
        let Some(drag) = self.dd.drag.as_mut() else {
            return;
        };
        drag.target = DragTarget::Canvas;
        if drag.x11 {
            return;
        }
        if drag.canvas.is_some() {
            self.emit(Event::CanvasDragTarget {
                surface: None,
                mime_type: None,
                action: None,
            });
            return;
        }
        if let Some(s) = &drag.source {
            let (mime_types, actions) = source_info(s);
            let ok = accept.filter(|(m, a)| mime_types.contains(m) && actions.contains(dnd_of(*a)));
            s.target(ok.as_ref().map(|(m, _)| m.clone()));
            if s.version() >= 3 {
                s.action(ok.map(|(_, a)| dnd_of(a)).unwrap_or(DndAction::empty()));
            }
        }
    }

    /// What the canvas accepts during the current drag; `None` refuses. Feedback reaches the
    /// program that drags when the pointer is over the canvas.
    pub(crate) fn set_canvas_accept(&mut self, accept: Option<(String, DropAction)>) {
        self.dd.canvas_accept = accept;
        if self
            .dd
            .drag
            .as_ref()
            .is_some_and(|d| matches!(d.target, DragTarget::Canvas))
        {
            self.drag_enter_canvas();
            self.xdnd_in_status();
        }
    }

    /// The button that held the drag was released.
    pub(crate) fn drag_drop(&mut self) {
        let Some(drag) = self.dd.drag.take() else {
            return;
        };
        match drag.target {
            DragTarget::Program { surface, offers } => {
                let target = State::id_of(&surface);
                let validated = match &drag.source {
                    None if drag.canvas.is_none() && !drag.x11 => drag
                        .origin
                        .as_ref()
                        .is_some_and(|o| o.id().same_client_as(&surface.id())),
                    _ => offers.iter().any(|o| {
                        o.data::<OfferData>().is_some_and(|d| {
                            let i = lock(&d.inner);
                            i.accepted.is_some() && (o.version() < 3 || !i.chosen.is_empty())
                        })
                    }),
                };
                let devices = surface
                    .client()
                    .map(|c| self.devices_of(&c.id()))
                    .unwrap_or_default();
                if validated {
                    for d in &devices {
                        d.drop();
                    }
                    for o in &offers {
                        if let Some(d) = o.data::<OfferData>() {
                            lock(&d.inner).dropped = true;
                        }
                    }
                    if let Some(s) = &drag.source
                        && s.version() >= 3
                    {
                        s.dnd_drop_performed();
                    }
                    if drag.source.is_some() || drag.canvas.is_some() || drag.x11 {
                        self.dd.dropped = Some(Dropped::Program { offers });
                    }
                    if drag.x11 {
                        self.xdnd_in_dropped();
                    }
                } else {
                    for d in &devices {
                        d.leave();
                    }
                    if let Some(s) = &drag.source {
                        s.cancelled();
                    }
                    if drag.x11 {
                        self.xdnd_in_finish(false, None);
                    }
                }
                self.emit(Event::DragEnded { target, validated });
            }
            DragTarget::X11 { surface } => {
                let target = State::id_of(&surface);
                let validated = self.xdnd_drop();
                if validated {
                    if let Some(s) = &drag.source
                        && s.version() >= 3
                    {
                        s.dnd_drop_performed();
                    }
                    self.dd.dropped = Some(Dropped::X11 {
                        source: drag.source,
                        canvas: drag.canvas.is_some(),
                    });
                    if drag.x11 {
                        self.xdnd_in_dropped();
                    }
                } else {
                    if let Some(s) = &drag.source {
                        s.cancelled();
                    }
                    if drag.x11 {
                        self.xdnd_in_finish(false, None);
                    }
                }
                self.emit(Event::DragEnded { target, validated });
            }
            DragTarget::Canvas if drag.x11 => {
                let accept = self.dd.canvas_accept.take();
                let mime_types = self.xdnd_in_types().unwrap_or_default();
                match accept.filter(|(m, _)| mime_types.contains(m)) {
                    Some((mime_type, action)) => {
                        self.xdnd_in_dropped();
                        self.dd.dropped = Some(Dropped::CanvasX11 {
                            mime_types: mime_types.clone(),
                            action,
                        });
                        self.emit(Event::DragEnded {
                            target: None,
                            validated: true,
                        });
                        self.emit(Event::CanvasDrop {
                            mime_types,
                            mime_type,
                            action,
                        });
                    }
                    None => {
                        self.xdnd_in_finish(false, None);
                        self.emit(Event::DragEnded {
                            target: None,
                            validated: false,
                        });
                    }
                }
            }
            DragTarget::Canvas => {
                let accept = self.dd.canvas_accept.take();
                let offered = drag.source.as_ref().map(source_info);
                match (drag.source, accept, offered) {
                    (Some(source), Some((mime_type, action)), Some((mime_types, actions)))
                        if mime_types.contains(&mime_type) && actions.contains(dnd_of(action)) =>
                    {
                        if source.version() >= 3 {
                            source.dnd_drop_performed();
                        }
                        self.dd.dropped = Some(Dropped::Canvas { source });
                        self.emit(Event::DragEnded {
                            target: None,
                            validated: true,
                        });
                        self.emit(Event::CanvasDrop {
                            mime_types,
                            mime_type,
                            action,
                        });
                    }
                    (source, _, _) => {
                        if let Some(s) = source {
                            s.cancelled();
                        }
                        self.emit(Event::DragEnded {
                            target: None,
                            validated: false,
                        });
                    }
                }
            }
            DragTarget::None => {
                if let Some(s) = &drag.source {
                    s.cancelled();
                }
                if drag.x11 {
                    self.xdnd_in_finish(false, None);
                }
                self.emit(Event::DragEnded {
                    target: None,
                    validated: false,
                });
            }
        }
    }

    /// The caller ends the drag (Escape, a lock), or gives up a drop on the canvas it has not
    /// finished: the source is cancelled.
    pub(crate) fn drag_cancel(&mut self) {
        if matches!(self.dd.dropped, Some(Dropped::Canvas { .. }))
            && let Some(Dropped::Canvas { source }) = self.dd.dropped.take()
            && source.is_alive()
        {
            source.cancelled();
        }
        if self.dd.drag.is_none() {
            return;
        }
        self.drag_leave();
        if let Some(drag) = self.dd.drag.take() {
            if let Some(s) = drag.source {
                s.cancelled();
            }
            if drag.x11 {
                self.xdnd_in_refuse();
            }
            self.emit(Event::DragEnded {
                target: None,
                validated: false,
            });
        }
    }

    /// The Stage reads the data of a drop on the canvas (more than one type may be read).
    pub(crate) fn canvas_drop_receive(
        &mut self,
        mime_type: String,
        fd: OwnedFd,
    ) -> Result<(), SelectionError> {
        if matches!(&self.dd.dropped, Some(Dropped::CanvasX11 { mime_types, .. }) if mime_types.contains(&mime_type))
        {
            self.xdnd_fetch(&mime_type, fd);
            return Ok(());
        }
        match &self.dd.dropped {
            Some(Dropped::Canvas { source })
                if source.is_alive() && source_info(source).0.contains(&mime_type) =>
            {
                source.send(mime_type, fd.as_fd());
                Ok(())
            }
            _ => Err(SelectionError::Unavailable),
        }
    }

    /// The Stage has the data of a drop on the canvas: the program that dragged is told.
    pub(crate) fn canvas_drop_finish(&mut self) {
        if let Some(Dropped::CanvasX11 { action, .. }) = self
            .dd
            .dropped
            .take_if(|d| matches!(d, Dropped::CanvasX11 { .. }))
        {
            self.xdnd_in_finish(true, Some(action));
            return;
        }
        if let Some(Dropped::Canvas { source }) = &self.dd.dropped {
            if source.is_alive() && source.version() >= 3 {
                source.dnd_finished();
            }
            self.dd.dropped = None;
        }
    }

    fn source_gone(&mut self, source: &WlDataSource) {
        if matches!(&self.dd.clipboard, Clipboard::Program(s) if s == source) {
            self.dd.clipboard = Clipboard::Empty;
            self.set_clipboard(Clipboard::Empty, true);
        }
        if self
            .dd
            .drag
            .as_ref()
            .is_some_and(|d| d.source.as_ref() == Some(source))
        {
            self.drag_leave();
            self.dd.drag = None;
            self.emit(Event::DragEnded {
                target: None,
                validated: false,
            });
        }
        if matches!(&self.dd.dropped, Some(Dropped::Canvas { source: s }) | Some(Dropped::X11 { source: Some(s), .. }) if s == source)
        {
            self.dd.dropped = None;
        }
    }
}

impl GlobalDispatch<WlDataDeviceManager, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlDataDeviceManager>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<WlDataDeviceManager, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &WlDataDeviceManager,
        request: wl_data_device_manager::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_device_manager::Request::CreateDataSource { id } => {
                init.init(
                    id,
                    SourceData(Mutex::new(SourceInner {
                        mime_types: Vec::new(),
                        actions: DndAction::empty(),
                        used: false,
                    })),
                );
            }
            wl_data_device_manager::Request::GetDataDevice { id, .. } => {
                let device = init.init(id, ());
                state.dd.devices.push(device.clone());
                if state.dd.focus.as_ref() == Some(&client.id()) {
                    state.offer_clipboard(&device);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataSource, SourceData> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        source: &WlDataSource,
        request: wl_data_source::Request,
        data: &SourceData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mut s = lock(&data.0);
        match request {
            wl_data_source::Request::Offer { mime_type } => {
                if !s.mime_types.contains(&mime_type) {
                    s.mime_types.push(mime_type);
                }
            }
            wl_data_source::Request::SetActions { dnd_actions } => match dnd_actions {
                WEnum::Value(a) if !s.used => s.actions = a,
                WEnum::Value(_) => source.post_error(
                    wl_data_source::Error::InvalidSource,
                    "set_actions after the source was used",
                ),
                WEnum::Unknown(_) => source.post_error(
                    wl_data_source::Error::InvalidActionMask,
                    "unknown drag-and-drop action",
                ),
            },
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: WlClientId, source: &WlDataSource, _: &SourceData) {
        state.source_gone(source);
    }
}

/// Marks a source used; false (and a protocol error) if it was already.
fn take_source(device: &WlDataDevice, source: &WlDataSource) -> bool {
    let Some(d) = source.data::<SourceData>() else {
        return false;
    };
    let mut s = lock(&d.0);
    if s.used {
        device.post_error(
            wl_data_device::Error::UsedSource,
            "the source was already used",
        );
        return false;
    }
    s.used = true;
    true
}

impl Dispatch<WlDataDevice, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        device: &WlDataDevice,
        request: wl_data_device::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_device::Request::StartDrag {
                source,
                origin,
                icon,
                serial,
            } => {
                if let Some(s) = &source
                    && !take_source(device, s)
                {
                    return;
                }
                state.start_drag(device, source, origin, icon, Serial::from(serial));
            }
            wl_data_device::Request::SetSelection { source, .. } => {
                if state.dd.focus.as_ref() != Some(&client.id()) {
                    if let Some(s) = source {
                        s.cancelled();
                    }
                    return;
                }
                if let Some(s) = &source
                    && !take_source(device, s)
                {
                    return;
                }
                state.set_clipboard(source.map(Clipboard::Program).unwrap_or_default(), true);
            }
            wl_data_device::Request::Release => {}
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: WlClientId, device: &WlDataDevice, _: &()) {
        state.dd.devices.retain(|d| d != device);
    }
}

impl Dispatch<WlDataOffer, OfferData> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        offer: &WlDataOffer,
        request: wl_data_offer::Request,
        data: &OfferData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match (&data.kind, request) {
            (
                OfferKind::Selection { generation },
                wl_data_offer::Request::Receive { mime_type, fd },
            ) => {
                state.clipboard_offer_receive(*generation, mime_type, fd);
            }
            (OfferKind::Selection { .. }, wl_data_offer::Request::Finish) => {
                offer.post_error(
                    wl_data_offer::Error::InvalidFinish,
                    "finish on a selection offer",
                );
            }
            (OfferKind::Drag { source }, wl_data_offer::Request::Accept { mime_type, .. }) => {
                let mut i = lock(&data.inner);
                if !i.active || i.dropped {
                    return;
                }
                let mime_type = mime_type.filter(|m| i.mime_types.contains(m));
                i.accepted = mime_type.clone();
                if let Some(s) = source {
                    s.target(mime_type);
                }
            }
            (OfferKind::Drag { source }, wl_data_offer::Request::Receive { mime_type, fd }) => {
                let i = lock(&data.inner);
                if (i.active || i.dropped)
                    && i.mime_types.contains(&mime_type)
                    && let Some(s) = source.as_ref().filter(|s| s.is_alive())
                {
                    s.send(mime_type, fd.as_fd());
                }
            }
            (
                OfferKind::Drag { source },
                wl_data_offer::Request::SetActions {
                    dnd_actions,
                    preferred_action,
                },
            ) => {
                let (WEnum::Value(actions), WEnum::Value(preferred)) =
                    (dnd_actions, preferred_action)
                else {
                    offer.post_error(
                        wl_data_offer::Error::InvalidActionMask,
                        "unknown drag-and-drop action",
                    );
                    return;
                };
                if !single_action(preferred)
                    || (!preferred.is_empty() && !actions.contains(preferred))
                {
                    offer.post_error(
                        wl_data_offer::Error::InvalidAction,
                        "the preferred action is not one of the actions",
                    );
                    return;
                }
                let mut i = lock(&data.inner);
                if i.finished {
                    return;
                }
                let chosen = choose(i.source_actions & actions, preferred);
                i.chosen = chosen;
                if offer.version() >= 3 {
                    offer.action(chosen);
                }
                if let Some(s) = source.as_ref().filter(|s| s.version() >= 3) {
                    s.action(chosen);
                }
            }
            (OfferKind::Canvas { surface }, wl_data_offer::Request::Accept { mime_type, .. }) => {
                let mut i = lock(&data.inner);
                if !i.active || i.dropped {
                    return;
                }
                i.accepted = mime_type.filter(|m| i.mime_types.contains(m));
                let (mime_type, action) = (i.accepted.clone(), drop_action(i.chosen));
                drop(i);
                state.emit(Event::CanvasDragTarget {
                    surface: *surface,
                    mime_type,
                    action,
                });
            }
            (
                OfferKind::Canvas { surface },
                wl_data_offer::Request::SetActions {
                    dnd_actions,
                    preferred_action,
                },
            ) => {
                let (WEnum::Value(actions), WEnum::Value(preferred)) =
                    (dnd_actions, preferred_action)
                else {
                    offer.post_error(
                        wl_data_offer::Error::InvalidActionMask,
                        "unknown drag-and-drop action",
                    );
                    return;
                };
                if !single_action(preferred)
                    || (!preferred.is_empty() && !actions.contains(preferred))
                {
                    offer.post_error(
                        wl_data_offer::Error::InvalidAction,
                        "the preferred action is not one of the actions",
                    );
                    return;
                }
                let mut i = lock(&data.inner);
                if i.finished {
                    return;
                }
                let chosen = choose(i.source_actions & actions, preferred);
                i.chosen = chosen;
                if offer.version() >= 3 {
                    offer.action(chosen);
                }
                let (mime_type, active) = (i.accepted.clone(), i.active && !i.dropped);
                drop(i);
                if active {
                    state.emit(Event::CanvasDragTarget {
                        surface: *surface,
                        mime_type,
                        action: drop_action(chosen),
                    });
                }
            }
            (OfferKind::Canvas { .. }, wl_data_offer::Request::Receive { mime_type, fd }) => {
                let i = lock(&data.inner);
                if (i.active || i.dropped) && i.mime_types.contains(&mime_type) {
                    drop(i);
                    state.emit(Event::CanvasDragSend { mime_type, fd });
                }
            }
            (OfferKind::Canvas { .. }, wl_data_offer::Request::Finish) => {
                let mut i = lock(&data.inner);
                if !i.dropped || i.finished || i.accepted.is_none() || i.chosen.is_empty() {
                    offer.post_error(
                        wl_data_offer::Error::InvalidFinish,
                        "finish without an accepted drop",
                    );
                    return;
                }
                i.finished = true;
                let action = drop_action(i.chosen);
                drop(i);
                if matches!(&state.dd.dropped, Some(Dropped::Program { offers }) if offers.contains(offer))
                {
                    state.dd.dropped = None;
                }
                state.emit(Event::CanvasDragFinished { action });
            }
            (OfferKind::X11, wl_data_offer::Request::Accept { mime_type, .. }) => {
                let mut i = lock(&data.inner);
                if !i.active || i.dropped {
                    return;
                }
                i.accepted = mime_type.filter(|m| i.mime_types.contains(m));
                drop(i);
                state.xdnd_in_status();
            }
            (
                OfferKind::X11,
                wl_data_offer::Request::SetActions {
                    dnd_actions,
                    preferred_action,
                },
            ) => {
                let (WEnum::Value(actions), WEnum::Value(preferred)) =
                    (dnd_actions, preferred_action)
                else {
                    offer.post_error(
                        wl_data_offer::Error::InvalidActionMask,
                        "unknown drag-and-drop action",
                    );
                    return;
                };
                if !single_action(preferred)
                    || (!preferred.is_empty() && !actions.contains(preferred))
                {
                    offer.post_error(
                        wl_data_offer::Error::InvalidAction,
                        "the preferred action is not one of the actions",
                    );
                    return;
                }
                let mut i = lock(&data.inner);
                if i.finished {
                    return;
                }
                let chosen = choose(i.source_actions & actions, preferred);
                i.chosen = chosen;
                if offer.version() >= 3 {
                    offer.action(chosen);
                }
                drop(i);
                state.xdnd_in_status();
            }
            (OfferKind::X11, wl_data_offer::Request::Receive { mime_type, fd }) => {
                let i = lock(&data.inner);
                if (i.active || i.dropped) && i.mime_types.contains(&mime_type) {
                    drop(i);
                    state.xdnd_fetch(&mime_type, fd);
                }
            }
            (OfferKind::X11, wl_data_offer::Request::Finish) => {
                let mut i = lock(&data.inner);
                if !i.dropped
                    || i.finished
                    || i.accepted.is_none()
                    || (offer.version() >= 3 && i.chosen.is_empty())
                {
                    offer.post_error(
                        wl_data_offer::Error::InvalidFinish,
                        "finish without an accepted drop",
                    );
                    return;
                }
                i.finished = true;
                let action = drop_action(i.chosen).or(Some(DropAction::Copy));
                drop(i);
                if matches!(&state.dd.dropped, Some(Dropped::Program { offers }) if offers.contains(offer))
                {
                    state.dd.dropped = None;
                }
                state.xdnd_in_finish(true, action);
            }
            (OfferKind::Drag { source }, wl_data_offer::Request::Finish) => {
                let mut i = lock(&data.inner);
                if !i.dropped || i.finished || i.accepted.is_none() || i.chosen.is_empty() {
                    offer.post_error(
                        wl_data_offer::Error::InvalidFinish,
                        "finish without an accepted drop",
                    );
                    return;
                }
                i.finished = true;
                drop(i);
                if let Some(s) = source.as_ref().filter(|s| s.is_alive() && s.version() >= 3) {
                    s.dnd_finished();
                }
                if matches!(&state.dd.dropped, Some(Dropped::Program { offers }) if offers.contains(offer))
                {
                    state.dd.dropped = None;
                }
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: WlClientId, offer: &WlDataOffer, data: &OfferData) {
        if let OfferKind::X11 = &data.kind {
            let i = lock(&data.inner);
            let ended = (i.dropped && !i.finished).then(|| offer.version() < 3);
            drop(i);
            if matches!(&state.dd.dropped, Some(Dropped::Program { offers }) if offers.contains(offer))
            {
                state.dd.dropped = None;
            }
            if let Some(copied) = ended {
                state.xdnd_in_finish(copied, copied.then_some(DropAction::Copy));
            }
            return;
        }
        if let OfferKind::Canvas { .. } = &data.kind {
            let i = lock(&data.inner);
            let ended = (i.dropped && !i.finished).then(|| {
                if offer.version() < 3 {
                    Some(DropAction::Copy)
                } else {
                    None
                }
            });
            drop(i);
            if matches!(&state.dd.dropped, Some(Dropped::Program { offers }) if offers.contains(offer))
            {
                state.dd.dropped = None;
            }
            if let Some(action) = ended {
                state.emit(Event::CanvasDragFinished { action });
            }
            return;
        }
        let OfferKind::Drag { source } = &data.kind else {
            return;
        };
        let i = lock(&data.inner);
        if i.dropped
            && !i.finished
            && let Some(s) = source.as_ref().filter(|s| s.is_alive())
        {
            if offer.version() < 3 {
                if s.version() >= 3 {
                    s.dnd_finished();
                }
            } else {
                s.cancelled();
            }
        }
        drop(i);
        if matches!(&state.dd.dropped, Some(Dropped::Program { offers }) if offers.contains(offer))
        {
            state.dd.dropped = None;
        }
    }
}
