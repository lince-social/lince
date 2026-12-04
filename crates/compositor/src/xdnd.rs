//! X11 drag and drop (XDND, version 5), which Smithay's window manager lacks (DECISIONS X-10).
//!
//! A drag of a Wayland program or of native content over an X11 window: the compositor is the
//! XDND source toward it. A window of its own owns `XdndSelection` and sends `XdndEnter`,
//! `XdndPosition`, `XdndLeave` and `XdndDrop` to the X11 program; the program's `XdndStatus` and
//! `XdndFinished` become what a Wayland target's choices are (`wl_data_source.target` and
//! `action`, `dnd_finished`, or `CanvasDragTarget` and `CanvasDragFinished` for native content).
//! The program reads the data by converting `XdndSelection`: the compositor asks the drag's
//! source for that type into a pipe (`wl_data_source.send`, or `CanvasDragSend` for the Stage's
//! worker), reads it without blocking, and writes it to the requestor's property, in pieces
//! (`INCR`) when large. Everything runs on Smithay's window manager connection, whose events
//! reach [`State::xdnd_event`] first (V-01 item 7). The round trips — the atoms at start, a
//! window's `XdndAware` and `XdndProxy` when a drag enters it, the requestor's event mask for a
//! large transfer — happen only when a drag reaches an X11 window.
//!
//! An X11 program's drag (it takes `XdndSelection` while a button is held on its window): an
//! input-only proxy, `XdndAware`, goes over the whole X screen above every window, so the
//! program's XDND messages come to the compositor wherever the pointer is, and the drag becomes
//! the Stage's like a Wayland program's (`DragStarted`). The Stage names the real target: a
//! Wayland program (offers of the X11 types; its `receive` converts `XdndSelection` into its
//! pipe, in `INCR` pieces when large), the canvas (`CanvasDrop`, read the same way), or another
//! X11 window (the compositor enters it as above, without taking `XdndSelection`, which it
//! reads from the source directly). The source hears the target's choice as `XdndStatus` and
//! its end as `XdndFinished`. Xwayland keeps the pointer on the source's window through the
//! drag, nudged a pixel at each motion so the source keeps asking, and hears the release.
//!
//! A broken or hostile X11 program cannot hold anything: a drop whose `XdndFinished` or whose
//! conversions never come ends after [`PATIENCE`] without progress (the dragging program hears
//! it as refused), a transfer whose source never closes its pipe or whose requestor stops taking
//! `INCR` pieces is given up after the same, at most [`MAX_SENDS`] transfers run at once, each of
//! at most [`MAX_DATA`]. Nothing here waits: a timer in the compositor's event loop checks.

use std::collections::{HashMap, VecDeque};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, Mode, PostAction, RegistrationToken};
use smithay::reexports::wayland_server::protocol::wl_data_device_manager::DndAction;
use smithay::reexports::x11rb::connection::Connection as _;
use smithay::reexports::x11rb::errors::{ConnectionError, ReplyError, ReplyOrIdError};
use smithay::reexports::x11rb::protocol::Event as XEvent;
use smithay::reexports::x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use smithay::reexports::x11rb::protocol::xproto::{
    self, Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConfigureWindowAux,
    ConnectionExt as _, CreateWindowAux, EventMask, PropMode, Property, SelectionNotifyEvent,
    SelectionRequestEvent, StackMode, Window, WindowClass,
};
use smithay::reexports::x11rb::rust_connection::RustConnection;
use smithay::reexports::x11rb::wrapper::ConnectionExt as _;
use smithay::reexports::x11rb::{COPY_FROM_PARENT, CURRENT_TIME, NONE};

use crate::state::State;
use crate::types::*;

/// The XDND version spoken.
const VERSION: u32 = 5;
/// Data up to this size goes in one property; more in `INCR` pieces of this size.
const PIECE: usize = 256 * 1024;
/// A transfer larger than this is given up (the requestor gets nothing).
const MAX_DATA: usize = 64 * 1024 * 1024;
/// At most this many transfers at once; another request gets nothing.
const MAX_SENDS: usize = 4;
/// How long a drop waits for the X11 program's next step (a conversion, a piece taken, its
/// `XdndFinished`), and a transfer for its source's data or its requestor.
const PATIENCE: Duration = Duration::from_secs(5);

smithay::reexports::x11rb::atom_manager! {
    pub(crate) Atoms: AtomsCookie {
        XdndAware,
        XdndProxy,
        XdndEnter,
        XdndPosition,
        XdndStatus,
        XdndLeave,
        XdndDrop,
        XdndFinished,
        XdndSelection,
        XdndTypeList,
        XdndActionCopy,
        XdndActionMove,
        XdndActionAsk,
        XdndActionPrivate,
        TARGETS,
        INCR,
        UTF8_STRING,
        TEXT,
        _LINCE_XDND_IN,
    }
}

/// The compositor's XDND state, from the moment Smithay's window manager runs.
pub(crate) struct Xdnd {
    conn: Arc<RustConnection>,
    atoms: Atoms,
    /// The compositor's own window: it owns `XdndSelection` while a drag is over or dropped on
    /// an X11 window, and XDND messages name it as the source.
    window: Window,
    /// MIME types and their atoms, as interned.
    by_mime: HashMap<String, Atom>,
    by_atom: HashMap<Atom, String>,
    /// The X11 window a drag is over, or was dropped on and has not finished.
    out: Option<Out>,
    /// Data being read from a drag's source for an X11 program, by transfer.
    sends: HashMap<u64, Send>,
    next_send: u64,
    /// Wakes the event loop at the earliest deadline (a timerfd), and its registration.
    timer: Arc<OwnedFd>,
    timer_token: Option<RegistrationToken>,
    root: Window,
    /// The proxy: input-only, `XdndAware`, mapped over the whole X screen above every window
    /// while an X11 program drags, so the drag's messages come here.
    proxy: Window,
    /// An X11 program's drag, the compositor its target.
    inc: Option<In>,
    /// Conversions of the X11 source's `XdndSelection` into readers' pipes, one at a time.
    fetches: VecDeque<Fetch>,
}

/// An X11 program's drag (the compositor is its target, through the proxy).
struct In {
    /// The X11 window the drag began on, and the source's window once its `XdndEnter` came.
    origin: SurfaceId,
    source: Window,
    version: u32,
    /// The types offered, as MIME types, with the atom each is converted with.
    mime_types: Vec<String>,
    atoms: HashMap<String, Atom>,
    /// The action the source asks for (its last `XdndPosition`).
    asked: DndAction,
    /// What the compositor told it last (`XdndStatus`): told again on a change only.
    told: Option<(bool, Atom)>,
    /// The Stage ended the drag (Escape, a lock): every answer is a refusal from then on.
    refused: bool,
    /// When the drag ends unless the source makes progress: its `XdndEnter` after it began, its
    /// conversions after the drop.
    deadline: Option<Instant>,
    /// Where Xwayland's pointer is held, and the pixel it is nudged to and from.
    at: smithay::utils::Point<f64, smithay::utils::Logical>,
    nudged: bool,
}

/// A conversion of the X11 source's `XdndSelection` into a reader's pipe.
struct Fetch {
    atom: Atom,
    fd: OwnedFd,
    /// The conversion went out; pieces are coming (`INCR`); the last has come.
    asked: bool,
    incr: bool,
    ended: bool,
    /// Bytes read from the source and not yet written to the pipe.
    pending: Vec<u8>,
    deadline: Instant,
    /// The pipe's writability, registered while it is full.
    token: Option<RegistrationToken>,
}

/// The X11 window a drag is over (the compositor is the source).
struct Out {
    /// The program's window, and where messages go (its `XdndProxy`, else itself).
    window: Window,
    dest: Window,
    surface: SurfaceId,
    version: u32,
    /// The types offered, as MIME types and as the atoms announced.
    mime_types: Vec<String>,
    actions: DndAction,
    /// What its last `XdndStatus` said.
    accepted: bool,
    action: Option<DropAction>,
    dropped: bool,
    /// After the drop: when it ends unless the program makes progress.
    deadline: Option<Instant>,
}

/// One conversion of `XdndSelection` an X11 program asked for.
struct Send {
    request: SelectionRequestEvent,
    data: Vec<u8>,
    /// The data has been read; with `INCR`, how much has gone.
    read: bool,
    incr: Option<usize>,
    /// When it is given up unless it makes progress, and its pipe's registration.
    deadline: Instant,
    token: Option<RegistrationToken>,
}

impl Xdnd {
    /// Interns the atoms and makes the compositor's window (round trips at start, once).
    pub(crate) fn start(conn: Arc<RustConnection>, root: Window) -> Result<Xdnd, ReplyOrIdError> {
        let atoms = Atoms::new(&*conn)?.reply()?;
        let window = conn.generate_id()?;
        conn.create_window(
            0,
            window,
            root,
            -1,
            -1,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            COPY_FROM_PARENT,
            &CreateWindowAux::new().override_redirect(1),
        )?;
        let proxy = conn.generate_id()?;
        let aux = CreateWindowAux::new()
            .override_redirect(1)
            .event_mask(EventMask::PROPERTY_CHANGE);
        conn.create_window(
            0,
            proxy,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            COPY_FROM_PARENT,
            &aux,
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            proxy,
            atoms.XdndAware,
            AtomEnum::ATOM,
            &[VERSION],
        )?;
        let changes = SelectionEventMask::SET_SELECTION_OWNER
            | SelectionEventMask::SELECTION_WINDOW_DESTROY
            | SelectionEventMask::SELECTION_CLIENT_CLOSE;
        conn.xfixes_select_selection_input(window, atoms.XdndSelection, changes)?;
        conn.flush()?;
        let timer = rustix::time::timerfd_create(
            rustix::time::TimerfdClockId::Monotonic,
            rustix::time::TimerfdFlags::CLOEXEC | rustix::time::TimerfdFlags::NONBLOCK,
        )
        .map_err(|e| ReplyOrIdError::ConnectionError(ConnectionError::IoError(e.into())))?;
        Ok(Xdnd {
            conn,
            atoms,
            window,
            by_mime: HashMap::new(),
            by_atom: HashMap::new(),
            out: None,
            sends: HashMap::new(),
            next_send: 0,
            timer: Arc::new(timer),
            timer_token: None,
            root,
            proxy,
            inc: None,
            fetches: VecDeque::new(),
        })
    }

    /// Whether `window` is one of the compositor's own (the window manager leaves them alone).
    pub(crate) fn owns(&self, window: Window) -> bool {
        window == self.window || window == self.proxy
    }

    /// The MIME types an X11 program's drag offers.
    pub(crate) fn in_types(&self) -> Option<Vec<String>> {
        self.inc.as_ref().map(|i| i.mime_types.clone())
    }

    /// The MIME types and atoms of an X11 source's types, named in one round trip for those not
    /// known yet: only names that are MIME types, with plain UTF-8 text for `UTF8_STRING`.
    fn names_of(
        &mut self,
        atoms: &[Atom],
    ) -> Result<(Vec<String>, HashMap<String, Atom>), ReplyError> {
        let missing: Vec<Atom> = atoms
            .iter()
            .copied()
            .filter(|a| !self.by_atom.contains_key(a))
            .collect();
        let mut cookies = Vec::with_capacity(missing.len());
        for a in &missing {
            cookies.push(self.conn.get_atom_name(*a)?);
        }
        for (a, c) in missing.into_iter().zip(cookies) {
            let name = String::from_utf8_lossy(&c.reply()?.name).into_owned();
            self.by_mime.insert(name.clone(), a);
            self.by_atom.insert(a, name);
        }
        let mut out = HashMap::new();
        let mut mime_types = Vec::new();
        for a in atoms {
            if let Some(name) = self.by_atom.get(a).filter(|n| n.contains('/')) {
                mime_types.push(name.clone());
                out.insert(name.clone(), *a);
            }
        }
        let utf8 = "text/plain;charset=utf-8";
        if atoms.contains(&self.atoms.UTF8_STRING) && !out.contains_key(utf8) {
            mime_types.push(utf8.to_string());
            out.insert(utf8.to_string(), self.atoms.UTF8_STRING);
        }
        Ok((mime_types, out))
    }

    /// The drop under way made progress: it waits [`PATIENCE`] again.
    fn progress(&mut self) {
        if let Some(o) = self.out.as_mut().filter(|o| o.dropped) {
            o.deadline = Some(Instant::now() + PATIENCE);
        }
    }

    /// Arms the timer for the earliest deadline, or disarms it.
    fn arm(&self) {
        let drop = self.out.as_ref().and_then(|o| o.deadline);
        let inc = self.inc.as_ref().and_then(|i| i.deadline);
        let fetch = self.fetches.front().map(|f| f.deadline);
        let due = self
            .sends
            .values()
            .map(|s| s.deadline)
            .chain(drop)
            .chain(inc)
            .chain(fetch)
            .min();
        let wait = due.map(|d| {
            d.saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1))
        });
        let ts = |d: Duration| rustix::time::Timespec {
            tv_sec: d.as_secs() as i64,
            tv_nsec: i64::from(d.subsec_nanos()),
        };
        let spec = rustix::time::Itimerspec {
            it_interval: ts(Duration::ZERO),
            it_value: ts(wait.unwrap_or(Duration::ZERO)),
        };
        let _ = rustix::time::timerfd_settime(
            &*self.timer,
            rustix::time::TimerfdTimerFlags::empty(),
            &spec,
        );
    }

    /// The atoms of `mime_types`, interned in one round trip for those not known yet, with
    /// `UTF8_STRING` and `TEXT` added for plain text as X11 programs expect.
    fn atoms_of(&mut self, mime_types: &[String]) -> Result<Vec<Atom>, ReplyError> {
        let missing: Vec<&String> = mime_types
            .iter()
            .filter(|m| !self.by_mime.contains_key(*m))
            .collect();
        let mut cookies = Vec::with_capacity(missing.len());
        for m in &missing {
            cookies.push(self.conn.intern_atom(false, m.as_bytes())?);
        }
        for (m, c) in missing.into_iter().zip(cookies) {
            let atom = c.reply()?.atom;
            self.by_mime.insert(m.clone(), atom);
            self.by_atom.insert(atom, m.clone());
        }
        let mut atoms: Vec<Atom> = mime_types
            .iter()
            .filter_map(|m| self.by_mime.get(m).copied())
            .collect();
        let text = |m: &String| {
            m.eq_ignore_ascii_case("text/plain;charset=utf-8")
                || m.eq_ignore_ascii_case("text/plain")
        };
        if mime_types.iter().any(text) {
            atoms.extend([self.atoms.UTF8_STRING, self.atoms.TEXT]);
        }
        atoms.dedup();
        Ok(atoms)
    }

    /// The MIME type of the offered `mime_types` an atom an X11 program asks for names.
    fn mime_for(&self, atom: Atom, mime_types: &[String]) -> Option<String> {
        if let Some(m) = self.by_atom.get(&atom).filter(|m| mime_types.contains(m)) {
            return Some(m.clone());
        }
        if atom == self.atoms.UTF8_STRING
            || atom == self.atoms.TEXT
            || atom == u32::from(AtomEnum::STRING)
        {
            let utf8 = mime_types
                .iter()
                .find(|m| m.eq_ignore_ascii_case("text/plain;charset=utf-8"));
            return utf8
                .or_else(|| {
                    mime_types
                        .iter()
                        .find(|m| m.to_ascii_lowercase().starts_with("text/plain"))
                })
                .cloned();
        }
        None
    }

    /// The action atom XDND speaks for `actions` (copy first, then move, then ask, as wlroots).
    fn action_atom(&self, actions: DndAction) -> Atom {
        if actions.contains(DndAction::Copy) || actions.is_empty() {
            self.atoms.XdndActionCopy
        } else if actions.contains(DndAction::Move) {
            self.atoms.XdndActionMove
        } else {
            self.atoms.XdndActionAsk
        }
    }

    fn action_of(&self, atom: Atom) -> Option<DropAction> {
        match atom {
            a if a == self.atoms.XdndActionCopy || a == self.atoms.XdndActionPrivate => {
                Some(DropAction::Copy)
            }
            a if a == self.atoms.XdndActionMove => Some(DropAction::Move),
            a if a == self.atoms.XdndActionAsk => Some(DropAction::Ask),
            _ => None,
        }
    }

    fn message(&self, dest: Window, kind: Atom, data: [u32; 5]) -> Result<(), ConnectionError> {
        let ev = ClientMessageEvent::new(32, dest, kind, data);
        self.conn.send_event(false, dest, EventMask::NO_EVENT, ev)?;
        Ok(())
    }

    fn notify(&self, req: &SelectionRequestEvent, property: Atom) -> Result<(), ConnectionError> {
        let ev = SelectionNotifyEvent {
            response_type: xproto::SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: req.time,
            requestor: req.requestor,
            selection: req.selection,
            target: req.target,
            property,
        };
        self.conn
            .send_event(false, req.requestor, EventMask::NO_EVENT, ev)?;
        Ok(())
    }

    /// The window an XDND message for `window` goes to, and the version it speaks: its
    /// `XdndAware`, through its `XdndProxy` if it names one; `None` when it takes no drops.
    fn aware(&self, window: Window) -> Result<Option<(Window, u32)>, ReplyError> {
        let proxy = self
            .conn
            .get_property(false, window, self.atoms.XdndProxy, AtomEnum::WINDOW, 0, 1)?
            .reply()?;
        let dest = proxy
            .value32()
            .and_then(|mut v| v.next())
            .filter(|w| *w != NONE)
            .unwrap_or(window);
        let aware = self
            .conn
            .get_property(false, dest, self.atoms.XdndAware, AtomEnum::ATOM, 0, 1)?
            .reply()?;
        Ok(aware
            .value32()
            .and_then(|mut v| v.next())
            .map(|v| (dest, v.min(VERSION))))
    }
}

/// A root-coordinate pair packed as XDND carries it.
fn packed(x: i32, y: i32) -> u32 {
    let c = |v: i32| (v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16 as u16) as u32;
    (c(x) << 16) | c(y)
}

impl State {
    /// Starts XDND on the window manager's connection (when Xwayland is ready).
    pub(crate) fn xdnd_start(&mut self) {
        let Some((conn, root)) = self.xwm.as_ref().map(|wm| {
            let (c, r) = wm.connection();
            (Arc::clone(c), r)
        }) else {
            return;
        };
        let Ok(mut x) = Xdnd::start(conn, root) else {
            return;
        };
        let timer = Generic::new(Arc::clone(&x.timer), Interest::READ, Mode::Level);
        x.timer_token = self
            .loop_handle
            .insert_source(timer, |_, fd, state: &mut State| {
                let _ = rustix::io::read(fd.as_fd(), &mut [0u8; 8]);
                state.xdnd_expire();
                Ok(PostAction::Continue)
            })
            .ok();
        self.xdnd = Some(x);
    }

    /// Xwayland went away: XDND ends, with its sources in the event loop.
    pub(crate) fn xdnd_stop(&mut self) {
        let Some(x) = self.xdnd.take() else { return };
        let fetches = x.fetches.into_iter().filter_map(|f| f.token);
        for token in x
            .sends
            .into_values()
            .filter_map(|s| s.token)
            .chain(fetches)
            .chain(x.timer_token)
        {
            self.loop_handle.remove(token);
        }
    }

    /// Whether an X11 window is one of the compositor's own (the window manager's handler leaves
    /// them alone).
    pub(crate) fn xdnd_owns(&self, window: u32) -> bool {
        self.xdnd.as_ref().is_some_and(|x| x.owns(window))
    }

    /// `XdndSelection` changed hands. An X11 program that takes it while a button is held on its
    /// window begins a drag: the proxy goes over the whole X screen, above every window, so the
    /// drag's messages come here wherever the pointer is (one round trip for the screen's size).
    fn xdnd_owner_changed(&mut self, owner: Window) {
        let pressed = self
            .pointer_target
            .filter(|id| self.is_x11_surface(*id))
            .filter(|_| self.seat.get_pointer().is_some_and(|p| p.is_grabbed()));
        let at = self
            .seat
            .get_pointer()
            .map(|p| p.current_location())
            .unwrap_or_default();
        let dragging = self.drag_active();
        let Some(x) = self.xdnd.as_mut() else { return };
        if owner == x.window {
            return;
        }
        if owner == NONE {
            if x.inc.is_some() && !dragging {
                self.xdnd_in_end();
            }
            return;
        }
        let (Some(origin), None, false) = (pressed, x.inc.as_ref(), dragging) else {
            return;
        };
        let Ok(geometry) = x
            .conn
            .get_geometry(x.root)
            .map_err(ReplyError::from)
            .and_then(|c| c.reply())
        else {
            return;
        };
        let cover = ConfigureWindowAux::new()
            .x(0)
            .y(0)
            .width(u32::from(geometry.width))
            .height(u32::from(geometry.height))
            .stack_mode(StackMode::ABOVE);
        let _ = x.conn.configure_window(x.proxy, &cover);
        let _ = x.conn.map_window(x.proxy);
        let _ = x.conn.flush();
        x.inc = Some(In {
            origin,
            source: NONE,
            version: 0,
            mime_types: Vec::new(),
            atoms: HashMap::new(),
            asked: DndAction::Copy,
            told: None,
            refused: false,
            deadline: Some(Instant::now() + PATIENCE),
            at,
            nudged: false,
        });
        x.arm();
    }

    /// The X11 source entered the proxy with its types: the drag becomes the Stage's.
    fn xdnd_in_enter(&mut self, d: [u32; 5]) {
        let Some(x) = self.xdnd.as_mut() else { return };
        if x.inc.is_none() {
            return;
        }
        let source = d[0];
        let atoms: Vec<Atom> = if d[1] & 1 == 1 {
            let list = x
                .conn
                .get_property(false, source, x.atoms.XdndTypeList, AtomEnum::ATOM, 0, 256)
                .map_err(ReplyError::from)
                .and_then(|c| c.reply());
            list.ok()
                .and_then(|l| l.value32().map(|v| v.collect()))
                .unwrap_or_default()
        } else {
            d[2..].iter().copied().filter(|a| *a != NONE).collect()
        };
        let Ok((mime_types, by_mime)) = x.names_of(&atoms) else {
            return;
        };
        let Some(i) = x.inc.as_mut() else { return };
        let first = i.source == NONE;
        i.source = source;
        i.version = (d[1] >> 24).min(VERSION);
        i.mime_types = mime_types.clone();
        i.atoms = by_mime;
        i.deadline = None;
        let origin = i.origin;
        x.arm();
        if first && !self.drag_active() {
            self.drag_start_x11(origin, mime_types);
        }
    }

    /// The X11 source moved over the proxy and asks for an action: it is answered with what the
    /// target under the Stage's pointer chose.
    fn xdnd_in_position(&mut self, d: [u32; 5]) {
        let Some(x) = self.xdnd.as_mut() else { return };
        let asked = match x.action_of(d[4]) {
            Some(DropAction::Move) => DndAction::Move,
            Some(DropAction::Ask) => DndAction::Ask,
            _ => DndAction::Copy,
        };
        let Some(i) = x.inc.as_mut().filter(|i| i.source == d[0]) else {
            return;
        };
        i.asked = asked;
        i.told = None;
        self.xdnd_in_status();
    }

    /// Tells the X11 source what the target under the drag chose, when that changed (or it
    /// asked): `XdndStatus`, accepted with an action or refused.
    pub(crate) fn xdnd_in_status(&mut self) {
        let choice = self.drag_x11_source_choice();
        let Some(x) = self.xdnd.as_mut() else { return };
        let Some(i) = x.inc.as_mut().filter(|i| i.source != NONE) else {
            return;
        };
        let choice = choice.filter(|_| !i.refused);
        let atom = match choice {
            Some(DropAction::Copy) => x.atoms.XdndActionCopy,
            Some(DropAction::Move) => x.atoms.XdndActionMove,
            Some(DropAction::Ask) => x.atoms.XdndActionAsk,
            None => NONE,
        };
        let told = (choice.is_some(), atom);
        if i.told == Some(told) {
            return;
        }
        i.told = Some(told);
        let (source, flags) = (i.source, u32::from(choice.is_some()) | 2);
        let _ = x.message(source, x.atoms.XdndStatus, [x.proxy, flags, 0, 0, atom]);
        let _ = x.conn.flush();
    }

    /// The X11 drag's end: the source hears whether the target took the data (`XdndFinished`),
    /// and the proxy leaves the screen.
    pub(crate) fn xdnd_in_finish(&mut self, performed: bool, action: Option<DropAction>) {
        let Some(x) = self.xdnd.as_mut() else { return };
        let Some(i) = x.inc.as_ref() else { return };
        if i.source != NONE {
            let atom = match action.filter(|_| performed) {
                Some(DropAction::Move) => x.atoms.XdndActionMove,
                Some(DropAction::Ask) => x.atoms.XdndActionAsk,
                Some(DropAction::Copy) => x.atoms.XdndActionCopy,
                None => NONE,
            };
            let _ = x.message(
                i.source,
                x.atoms.XdndFinished,
                [x.proxy, u32::from(performed), atom, 0, 0],
            );
        }
        self.xdnd_in_end();
    }

    /// The X11 drag is over here: the proxy unmapped, its conversions dropped.
    fn xdnd_in_end(&mut self) {
        let Some(x) = self.xdnd.as_mut() else { return };
        x.inc = None;
        let _ = x.conn.unmap_window(x.proxy);
        let _ = x.conn.flush();
        let tokens: Vec<RegistrationToken> = x.fetches.drain(..).filter_map(|f| f.token).collect();
        x.arm();
        for token in tokens {
            self.loop_handle.remove(token);
        }
    }

    /// The Stage ended an X11 program's drag (Escape, a lock): the source is refused from now on
    /// and lets go at its release.
    pub(crate) fn xdnd_in_refuse(&mut self) {
        if let Some(i) = self.xdnd.as_mut().and_then(|x| x.inc.as_mut()) {
            i.refused = true;
        }
        self.xdnd_in_status();
    }

    /// The drag was released: the X11 source's conversions have [`PATIENCE`] to come.
    pub(crate) fn xdnd_in_dropped(&mut self) {
        if let Some(x) = self.xdnd.as_mut()
            && let Some(i) = x.inc.as_mut()
        {
            i.deadline = Some(Instant::now() + PATIENCE);
            x.arm();
        }
    }

    /// The MIME types an X11 program's drag offers.
    pub(crate) fn xdnd_in_types(&self) -> Option<Vec<String>> {
        self.xdnd.as_ref().and_then(Xdnd::in_types)
    }

    /// What the X11 window under a drag said (its last `XdndStatus`): an action when it takes it.
    pub(crate) fn xdnd_out_choice(&self) -> Option<DropAction> {
        self.xdnd
            .as_ref()
            .and_then(|x| x.out.as_ref())
            .filter(|o| o.accepted && !o.dropped)
            .and_then(|o| o.action)
    }

    /// Keeps the X11 source asking: Xwayland's pointer, held on its window, moves a pixel and
    /// back with each motion of the drag (the proxy is under it either way).
    pub(crate) fn xdnd_nudge(&mut self) {
        let Some((origin, at, nudged)) = self.xdnd.as_mut().and_then(|x| x.inc.as_mut()).map(|i| {
            i.nudged = !i.nudged;
            (i.origin, i.at, i.nudged)
        }) else {
            return;
        };
        let (Some(ptr), Some(wl)) = (self.seat.get_pointer(), self.wl(origin)) else {
            return;
        };
        let location = if nudged {
            at + smithay::utils::Point::from((1.0, 0.0))
        } else {
            at
        };
        let event = smithay::input::pointer::MotionEvent {
            location,
            serial: smithay::utils::SERIAL_COUNTER.next_serial(),
            time: 0,
        };
        ptr.motion(
            self,
            Some((wl, smithay::utils::Point::from((0.0, 0.0)))),
            &event,
        );
        ptr.frame(self);
    }

    /// A reader wants the X11 source's data as `mime_type`: `XdndSelection` is converted into
    /// its pipe, after the conversions before it.
    pub(crate) fn xdnd_fetch(&mut self, mime_type: &str, fd: OwnedFd) {
        let Some(x) = self.xdnd.as_mut() else { return };
        let Some(atom) = x.inc.as_ref().and_then(|i| i.atoms.get(mime_type).copied()) else {
            return;
        };
        if x.fetches.len() >= MAX_SENDS {
            return;
        }
        let _ = rustix::fs::fcntl_setfl(&fd, rustix::fs::OFlags::NONBLOCK);
        x.fetches.push_back(Fetch {
            atom,
            fd,
            asked: false,
            incr: false,
            ended: false,
            pending: Vec::new(),
            deadline: Instant::now() + PATIENCE,
            token: None,
        });
        self.xdnd_fetch_next();
    }

    /// Starts the first conversion waiting.
    fn xdnd_fetch_next(&mut self) {
        let Some(x) = self.xdnd.as_mut() else { return };
        let Some(f) = x.fetches.front_mut().filter(|f| !f.asked) else {
            return;
        };
        f.asked = true;
        f.deadline = Instant::now() + PATIENCE;
        let atom = f.atom;
        let _ = x.conn.convert_selection(
            x.proxy,
            x.atoms.XdndSelection,
            atom,
            x.atoms._LINCE_XDND_IN,
            CURRENT_TIME,
        );
        let _ = x.conn.flush();
        x.arm();
    }

    /// The source answered the conversion: the data, its first piece announced (`INCR`), or
    /// nothing.
    fn xdnd_fetched(&mut self, property: Atom) {
        let Some(x) = self.xdnd.as_mut() else { return };
        if x.fetches.front().is_none_or(|f| !f.asked || f.incr) {
            return;
        }
        if property == NONE {
            self.xdnd_fetch_done();
            return;
        }
        let reply = x
            .conn
            .get_property(
                true,
                x.proxy,
                x.atoms._LINCE_XDND_IN,
                AtomEnum::ANY,
                0,
                (MAX_DATA / 4) as u32,
            )
            .map_err(ReplyError::from)
            .and_then(|c| c.reply());
        let incr = x.atoms.INCR;
        let Some(f) = x.fetches.front_mut() else {
            return;
        };
        match reply {
            Ok(r) if r.type_ == incr => {
                f.incr = true;
                f.deadline = Instant::now() + PATIENCE;
            }
            Ok(r) => {
                f.pending.extend_from_slice(&r.value);
                f.ended = true;
            }
            Err(_) => f.ended = true,
        }
        self.xdnd_fetch_write();
    }

    /// The next `INCR` piece is there: read and deleted (the source then writes the next), or
    /// empty, the end.
    fn xdnd_fetch_piece(&mut self) {
        let Some(x) = self.xdnd.as_mut() else { return };
        if x.fetches.front().is_none_or(|f| !f.incr || f.ended) {
            return;
        }
        let reply = x
            .conn
            .get_property(
                true,
                x.proxy,
                x.atoms._LINCE_XDND_IN,
                AtomEnum::ANY,
                0,
                (MAX_DATA / 4) as u32,
            )
            .map_err(ReplyError::from)
            .and_then(|c| c.reply());
        let Some(f) = x.fetches.front_mut() else {
            return;
        };
        match reply {
            Ok(r) if r.value.is_empty() => f.ended = true,
            Ok(r) if f.pending.len() + r.value.len() <= MAX_DATA => {
                f.pending.extend_from_slice(&r.value);
                f.deadline = Instant::now() + PATIENCE;
            }
            _ => {
                f.pending.clear();
                f.ended = true;
            }
        }
        if let Some(i) = x.inc.as_mut().filter(|i| i.deadline.is_some()) {
            i.deadline = Some(Instant::now() + PATIENCE);
        }
        self.xdnd_fetch_write();
    }

    /// Writes what the reader's pipe takes; registers for its writability when full, and ends
    /// the conversion once everything has gone after the last piece.
    fn xdnd_fetch_write(&mut self) {
        let Some(x) = self.xdnd.as_mut() else { return };
        let Some(f) = x.fetches.front_mut() else {
            return;
        };
        while !f.pending.is_empty() {
            match rustix::io::write(&f.fd, &f.pending) {
                Ok(n) => {
                    f.pending.drain(..n);
                }
                Err(rustix::io::Errno::INTR) => {}
                Err(rustix::io::Errno::AGAIN) => {
                    if f.token.is_none() {
                        let dup = rustix::io::dup(&f.fd).ok();
                        let source = dup.map(|fd| Generic::new(fd, Interest::WRITE, Mode::Level));
                        let token = source.and_then(|s| {
                            self.loop_handle
                                .insert_source(s, |_, _, state: &mut State| {
                                    Ok(state.xdnd_fetch_writable())
                                })
                                .ok()
                        });
                        if let Some(f) = self.xdnd.as_mut().and_then(|x| x.fetches.front_mut()) {
                            f.token = token;
                        }
                    }
                    return;
                }
                Err(_) => {
                    f.pending.clear();
                    f.ended = true;
                }
            }
        }
        if f.ended {
            self.xdnd_fetch_done();
        }
    }

    /// The reader's pipe takes more.
    fn xdnd_fetch_writable(&mut self) -> PostAction {
        let Some(f) = self.xdnd.as_mut().and_then(|x| x.fetches.front_mut()) else {
            return PostAction::Remove;
        };
        f.token = None;
        self.xdnd_fetch_write();
        PostAction::Remove
    }

    /// The first conversion is over: its pipe closes (the reader sees the end) and the next goes.
    fn xdnd_fetch_done(&mut self) {
        let Some(x) = self.xdnd.as_mut() else { return };
        let Some(f) = x.fetches.pop_front() else {
            return;
        };
        x.arm();
        if let Some(token) = f.token {
            self.loop_handle.remove(token);
        }
        drop(f);
        self.xdnd_fetch_next();
    }

    /// Deadlines passed: transfers without progress are given up, and a drop whose program
    /// never finished ends as refused.
    fn xdnd_expire(&mut self) {
        let now = Instant::now();
        let Some(x) = self.xdnd.as_mut() else { return };
        let late: Vec<u64> = x
            .sends
            .iter()
            .filter(|(_, s)| s.deadline <= now)
            .map(|(id, _)| *id)
            .collect();
        for id in late {
            self.xdnd_give_up(id);
        }
        let Some(x) = self.xdnd.as_mut() else { return };
        if x.out
            .as_ref()
            .is_some_and(|o| o.deadline.is_some_and(|d| d <= now))
        {
            x.out = None;
            let _ = x
                .conn
                .set_selection_owner(NONE, x.atoms.XdndSelection, CURRENT_TIME);
            let _ = x.conn.flush();
            self.drag_x11_finished(false, None);
        }
        if self
            .xdnd
            .as_ref()
            .and_then(|x| x.fetches.front())
            .is_some_and(|f| f.deadline <= now)
        {
            self.xdnd_fetch_done();
        }
        if self
            .xdnd
            .as_ref()
            .and_then(|x| x.inc.as_ref())
            .is_some_and(|i| i.deadline.is_some_and(|d| d <= now))
        {
            if self.drag_active() {
                self.drag_cancel();
            }
            self.drag_x11_source_gone();
            self.xdnd_in_finish(false, None);
        }
        if let Some(x) = self.xdnd.as_ref() {
            x.arm();
        }
    }

    /// A drag of `mime_types` entered X11 window `surface` at surface point `p`: the compositor
    /// takes `XdndSelection` and enters it, if it takes drops.
    pub(crate) fn xdnd_enter(
        &mut self,
        surface: SurfaceId,
        p: [f64; 2],
        mime_types: &[String],
        actions: DndAction,
    ) {
        let Some(window) = self
            .x11_rec_of_surface(surface)
            .map(|r| r.window.window_id())
        else {
            return;
        };
        if let Some(x) = self.xdnd.as_mut()
            && x.out.take_if(|o| o.dropped).is_some()
        {
            x.arm();
            self.drag_x11_finished(false, None);
        }
        let Some(x) = self.xdnd.as_mut() else { return };
        let Ok(Some((dest, version))) = x.aware(window) else {
            return;
        };
        let Ok(types) = x.atoms_of(mime_types) else {
            return;
        };
        if x.inc.is_none() {
            let _ = x
                .conn
                .set_selection_owner(x.window, x.atoms.XdndSelection, CURRENT_TIME);
        }
        let many = types.len() > 3;
        if many {
            let _ = x.conn.change_property32(
                PropMode::REPLACE,
                x.window,
                x.atoms.XdndTypeList,
                AtomEnum::ATOM,
                &types,
            );
        }
        let t = |i: usize| {
            if many {
                0
            } else {
                types.get(i).copied().unwrap_or(0)
            }
        };
        let _ = x.message(
            dest,
            x.atoms.XdndEnter,
            [
                x.window,
                (version << 24) | u32::from(many),
                t(0),
                t(1),
                t(2),
            ],
        );
        x.out = Some(Out {
            window,
            dest,
            surface,
            version,
            mime_types: mime_types.to_vec(),
            actions,
            accepted: false,
            action: None,
            dropped: false,
            deadline: None,
        });
        self.xdnd_position(p);
    }

    /// The drag moved over the X11 window it is over.
    pub(crate) fn xdnd_position(&mut self, p: [f64; 2]) {
        let origin = self
            .xdnd
            .as_ref()
            .and_then(|x| x.out.as_ref())
            .and_then(|o| self.x11_rec_of_surface(o.surface))
            .map(|r| r.window.geometry().loc);
        let Some(x) = self.xdnd.as_ref() else { return };
        let (Some(o), Some(origin)) = (x.out.as_ref(), origin) else {
            return;
        };
        let at = packed(origin.x + p[0] as i32, origin.y + p[1] as i32);
        let _ = x.message(
            o.dest,
            x.atoms.XdndPosition,
            [x.window, 0, at, CURRENT_TIME, x.action_atom(o.actions)],
        );
        let _ = x.conn.flush();
    }

    /// The drag left the X11 window it was over.
    pub(crate) fn xdnd_leave(&mut self) {
        let Some(x) = self.xdnd.as_mut() else { return };
        if let Some(o) = x.out.take_if(|o| !o.dropped) {
            let _ = x.message(o.dest, x.atoms.XdndLeave, [x.window, 0, 0, 0, 0]);
            let _ = x.conn.flush();
        }
    }

    /// The drag was released over the X11 window: dropped there when the program accepted it
    /// (`true`; its `XdndFinished` ends it), else left.
    pub(crate) fn xdnd_drop(&mut self) -> bool {
        let Some(x) = self.xdnd.as_mut() else {
            return false;
        };
        let Some(o) = x.out.as_mut() else {
            return false;
        };
        if !o.accepted {
            let dest = o.dest;
            x.out = None;
            let _ = x.message(dest, x.atoms.XdndLeave, [x.window, 0, 0, 0, 0]);
            let _ = x.conn.flush();
            return false;
        }
        o.dropped = true;
        let dest = o.dest;
        let _ = x.message(dest, x.atoms.XdndDrop, [x.window, 0, CURRENT_TIME, 0, 0]);
        let _ = x.conn.flush();
        x.progress();
        x.arm();
        true
    }

    /// An X11 event, before Smithay's window manager sees it: XDND's are taken here.
    pub(crate) fn xdnd_event(&mut self, event: &XEvent) -> bool {
        let Some(x) = self.xdnd.as_ref() else {
            return false;
        };
        let (window, selection, status, finished) = (
            x.window,
            x.atoms.XdndSelection,
            x.atoms.XdndStatus,
            x.atoms.XdndFinished,
        );
        let (proxy, enter, position, leave, fetched) = (
            x.proxy,
            x.atoms.XdndEnter,
            x.atoms.XdndPosition,
            x.atoms.XdndLeave,
            x.atoms._LINCE_XDND_IN,
        );
        let drop_ = x.atoms.XdndDrop;
        match event {
            XEvent::XfixesSelectionNotify(n) if n.selection == selection => {
                self.xdnd_owner_changed(n.owner)
            }
            XEvent::ClientMessage(m) if m.window == proxy && m.format == 32 && m.type_ == enter => {
                self.xdnd_in_enter(m.data.as_data32())
            }
            XEvent::ClientMessage(m)
                if m.window == proxy && m.format == 32 && m.type_ == position =>
            {
                self.xdnd_in_position(m.data.as_data32())
            }
            XEvent::ClientMessage(m) if m.window == proxy && m.format == 32 && m.type_ == leave => {
                if self
                    .xdnd
                    .as_ref()
                    .and_then(|x| x.inc.as_ref())
                    .is_some_and(|i| i.deadline.is_none())
                    && self.drag_active()
                {
                    self.drag_cancel();
                }
            }
            XEvent::ClientMessage(m) if m.window == proxy && m.format == 32 && m.type_ == drop_ => {
            }
            XEvent::SelectionNotify(n) if n.requestor == proxy && n.selection == selection => {
                self.xdnd_fetched(n.property)
            }
            XEvent::PropertyNotify(n) if n.window == proxy && n.atom == fetched => {
                if n.state == Property::NEW_VALUE {
                    self.xdnd_fetch_piece();
                }
            }
            XEvent::ClientMessage(m)
                if m.window == window && m.format == 32 && m.type_ == status =>
            {
                self.xdnd_status(m.data.as_data32())
            }
            XEvent::ClientMessage(m)
                if m.window == window && m.format == 32 && m.type_ == finished =>
            {
                self.xdnd_finished(m.data.as_data32())
            }
            XEvent::SelectionRequest(r) if r.owner == window && r.selection == selection => {
                self.xdnd_request(*r)
            }
            XEvent::SelectionClear(c) if c.owner == window && c.selection == selection => {}
            XEvent::PropertyNotify(n) if n.state == Property::DELETE => {
                let incr = |s: &Send| {
                    s.incr.is_some()
                        && s.request.requestor == n.window
                        && s.request.property == n.atom
                };
                let Some(id) = x.sends.iter().find(|(_, s)| incr(s)).map(|(id, _)| *id) else {
                    return false;
                };
                self.xdnd_piece(id);
            }
            _ => return false,
        }
        true
    }

    /// The X11 program said whether it takes the drop, and how.
    fn xdnd_status(&mut self, d: [u32; 5]) {
        let Some(x) = self.xdnd.as_mut() else { return };
        let told = x.action_of(d[4]);
        let Some(o) = x
            .out
            .as_mut()
            .filter(|o| !o.dropped && (d[0] == o.window || d[0] == o.dest))
        else {
            return;
        };
        let accepted = d[1] & 1 == 1;
        let action = if o.version >= 2 {
            told
        } else {
            Some(DropAction::Copy)
        };
        let action = action.filter(|_| accepted);
        let changed = (o.accepted, o.action) != (accepted, action);
        o.accepted = accepted && action.is_some();
        o.action = action;
        let mime = o.mime_types.first().cloned();
        let surface = o.surface;
        if changed {
            self.drag_x11_status(surface, accepted.then_some(mime).flatten(), action);
        }
    }

    /// The X11 program has the data of a drop: the drag's source is told.
    fn xdnd_finished(&mut self, d: [u32; 5]) {
        let Some(x) = self.xdnd.as_mut() else { return };
        let Some(o) = x
            .out
            .take_if(|o| o.dropped && (d[0] == o.window || d[0] == o.dest))
        else {
            return;
        };
        let (performed, action) = if o.version >= 5 {
            (d[1] & 1 == 1, x.action_of(d[2]).or(o.action))
        } else {
            (true, o.action)
        };
        x.arm();
        self.drag_x11_finished(performed, action.filter(|_| performed));
    }

    /// The X11 program converts `XdndSelection`: its type list, or data asked of the drag's
    /// source into a pipe, read here without blocking and written to its property.
    fn xdnd_request(&mut self, r: SelectionRequestEvent) {
        let Some(x) = self.xdnd.as_mut() else { return };
        let property = if r.property == NONE {
            r.target
        } else {
            r.property
        };
        let r = SelectionRequestEvent { property, ..r };
        x.progress();
        let mime_types = x
            .out
            .as_ref()
            .map(|o| o.mime_types.clone())
            .unwrap_or_default();
        if r.target == x.atoms.TARGETS {
            let mut list = vec![x.atoms.TARGETS];
            list.extend(x.atoms_of(&mime_types).unwrap_or_default());
            let _ = x.conn.change_property32(
                PropMode::REPLACE,
                r.requestor,
                property,
                AtomEnum::ATOM,
                &list,
            );
            let _ = x.notify(&r, property);
            let _ = x.conn.flush();
            return;
        }
        let mime = x
            .mime_for(r.target, &mime_types)
            .filter(|_| x.sends.len() < MAX_SENDS);
        let Some(mime) = mime else {
            let _ = x.notify(&r, NONE);
            let _ = x.conn.flush();
            return;
        };
        let pipe = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC);
        let Ok((read, write)) = pipe else {
            let _ = x.notify(&r, NONE);
            let _ = x.conn.flush();
            return;
        };
        let _ = rustix::fs::fcntl_setfl(&read, rustix::fs::OFlags::NONBLOCK);
        let id = x.next_send;
        x.next_send += 1;
        x.sends.insert(
            id,
            Send {
                request: r,
                data: Vec::new(),
                read: false,
                incr: None,
                deadline: Instant::now() + PATIENCE,
                token: None,
            },
        );
        x.arm();
        if !self.drag_data_to(mime, write) {
            self.xdnd_give_up(id);
            return;
        }
        let source = Generic::new(read, Interest::READ, Mode::Level);
        match self
            .loop_handle
            .insert_source(source, move |_, fd, state: &mut State| {
                Ok(state.xdnd_read(id, fd.as_fd()))
            }) {
            Ok(token) => {
                if let Some(s) = self.xdnd.as_mut().and_then(|x| x.sends.get_mut(&id)) {
                    s.token = Some(token);
                }
            }
            Err(_) => self.xdnd_give_up(id),
        }
    }

    /// Data from the drag's source for transfer `id`: gathered until the source closes the pipe,
    /// then written to the requestor.
    fn xdnd_read(&mut self, id: u64, fd: std::os::fd::BorrowedFd<'_>) -> PostAction {
        let mut buf = [0u8; 64 * 1024];
        loop {
            let Some(s) = self.xdnd.as_mut().and_then(|x| x.sends.get_mut(&id)) else {
                return PostAction::Remove;
            };
            match rustix::io::read(fd, &mut buf) {
                Ok(0) => break,
                Ok(n) if s.data.len() + n <= MAX_DATA => {
                    s.data.extend_from_slice(&buf[..n]);
                    s.deadline = Instant::now() + PATIENCE;
                }
                Err(rustix::io::Errno::AGAIN) => {
                    if let Some(x) = self.xdnd.as_mut() {
                        x.progress();
                        x.arm();
                    }
                    return PostAction::Continue;
                }
                Err(rustix::io::Errno::INTR) => continue,
                Ok(_) | Err(_) => {
                    s.token = None;
                    self.xdnd_give_up(id);
                    return PostAction::Remove;
                }
            }
        }
        if let Some(s) = self.xdnd.as_mut().and_then(|x| x.sends.get_mut(&id)) {
            s.token = None;
        }
        self.xdnd_deliver(id);
        PostAction::Remove
    }

    /// Transfer `id` has all its data: one property, or the first answer of `INCR`.
    fn xdnd_deliver(&mut self, id: u64) {
        let Some(x) = self.xdnd.as_mut() else { return };
        let Some(s) = x.sends.get_mut(&id) else {
            return;
        };
        s.read = true;
        let r = s.request;
        if s.data.len() <= PIECE {
            let data = std::mem::take(&mut s.data);
            x.sends.remove(&id);
            let _ = x.conn.change_property8(
                PropMode::REPLACE,
                r.requestor,
                r.property,
                r.target,
                &data,
            );
            let _ = x.notify(&r, r.property);
            let _ = x.conn.flush();
            x.progress();
            x.arm();
            return;
        }
        s.incr = Some(0);
        s.deadline = Instant::now() + PATIENCE;
        let len = u32::try_from(s.data.len()).unwrap_or(u32::MAX);
        let mask = x
            .conn
            .get_window_attributes(r.requestor)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|a| a.your_event_mask);
        let Some(mask) = mask else {
            x.sends.remove(&id);
            let _ = x.notify(&r, NONE);
            let _ = x.conn.flush();
            x.arm();
            return;
        };
        let _ = x.conn.change_window_attributes(
            r.requestor,
            &ChangeWindowAttributesAux::new().event_mask(mask | EventMask::PROPERTY_CHANGE),
        );
        let _ = x.conn.change_property32(
            PropMode::REPLACE,
            r.requestor,
            r.property,
            x.atoms.INCR,
            &[len],
        );
        let _ = x.notify(&r, r.property);
        let _ = x.conn.flush();
    }

    /// The requestor took the last piece of transfer `id`: the next, or the empty one that ends it.
    fn xdnd_piece(&mut self, id: u64) {
        let Some(x) = self.xdnd.as_mut() else { return };
        let Some(s) = x.sends.get_mut(&id) else {
            return;
        };
        let (Some(at), true) = (s.incr, s.read) else {
            return;
        };
        let r = s.request;
        let end = (at + PIECE).min(s.data.len());
        let piece = s.data[at..end].to_vec();
        if piece.is_empty() {
            x.sends.remove(&id);
        } else {
            s.incr = Some(end);
            s.deadline = Instant::now() + PATIENCE;
        }
        let _ =
            x.conn
                .change_property8(PropMode::REPLACE, r.requestor, r.property, r.target, &piece);
        let _ = x.conn.flush();
        x.progress();
        x.arm();
    }

    /// Transfer `id` failed or ran out of time: its pipe leaves the event loop, and a requestor
    /// still waiting for the first answer is told there is nothing.
    fn xdnd_give_up(&mut self, id: u64) {
        let Some(x) = self.xdnd.as_mut() else { return };
        let Some(s) = x.sends.remove(&id) else { return };
        if !s.read {
            let _ = x.notify(&s.request, NONE);
            let _ = x.conn.flush();
        }
        x.arm();
        if let Some(token) = s.token {
            self.loop_handle.remove(token);
        }
    }
}
