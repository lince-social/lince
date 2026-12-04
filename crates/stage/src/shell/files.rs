//! The interface's file picker, the Stage's side (`05u` #40; `lince_wire::files`; DS-42): no
//! component names a path. A component asks Content for a picker; Content opens the picker element
//! (trusted built-in code, an ordinary element) and tells the Stage with
//! `ShellRequest::FilePicker`. The Stage is the gesture gate:
//!
//! - **Nothing covers the picker.** While its session is open the picker lies in the screen layer
//!   of the output that shows the requester, above every other element but the call UI (layers
//!   above `layer::CALL` are clamped to it), opaque to the pointer over its whole box, and it takes
//!   the keys. So no composition can draw over its Open button or take a press meant for it.
//! - **A choice needs a gesture on the picker.** A click released on one of the picker's
//!   `hit_flags::PICK` regions (its Open or Save button, its entries), or `Return` pressed while it
//!   takes the keys, opens a window of [`PICK_WINDOW_NS`] in which one `ShellRequest::FilePicked`
//!   is honoured. Anything else is ignored.
//! - **The Program mints.** An honoured choice becomes a [`FileGesture`] for the Program
//!   ([`Stage::take_file_gestures`]); it mints the grants (`engine::file_grants`) and answers with
//!   [`Stage::file_granted`] or [`Stage::file_refused`], which reach the requester as
//!   `UiEvent::FileGranted` / `FileRefused`. The path never reaches the requester.
//!
//! The session carries what the picker shows of who asks and for what (the requester's name as
//! Content's registry gives it, the mode and the scope). A pinned requester that asked to keep its
//! grant has it kept across restarts (the Program's part).

use crate::host::Host;
use crate::stage::Stage;
use crate::stage::input::Hit;
use crate::time::{Ns, now_ns};
use lince_wire::files::{FileGrant, FileMode, FileScope, PICK_WINDOW_NS};
use lince_wire::screen::{ScreenPin, Visible, layer};
use lince_wire::{ItemId, NodeRef, UiEvent, hit_flags};
use std::path::PathBuf;

/// The keysyms of `Return` and the keypad's `Enter`.
const RETURN: u32 = 0xff0d;
const KP_ENTER: u32 = 0xff8d;

/// The gesture a choice came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileOrigin {
    /// Confirmed in the interface's own picker.
    Picked,
    /// Dropped onto the canvas (the Program's own path, reading only).
    Dropped,
}

/// A choice the user made by a gesture no component can fake: the Program mints a grant for each
/// path and answers the requester ([`Stage::take_file_gestures`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FileGesture {
    /// The component that asked: it hears `UiEvent::FileGranted` or `FileRefused`.
    pub requester: ItemId,
    /// Its name as Content's registry gives it, for the Program's record of the grant.
    pub name: Box<str>,
    /// What the picker reported; the Program canonicalises each.
    pub paths: Vec<PathBuf>,
    pub mode: FileMode,
    pub scope: FileScope,
    pub origin: FileOrigin,
    /// The requester asked to keep the grant across restarts and is pinned to the screen.
    pub kept: bool,
}

/// What tests and synthetic drivers do in the Program's place (`StageCtl::Files`).
#[derive(Debug)]
pub enum FilesCtl {
    /// [`Stage::take_file_gestures`].
    Take {
        reply: std::sync::mpsc::Sender<Vec<FileGesture>>,
    },
    /// [`Stage::file_granted`].
    Granted {
        requester: ItemId,
        grants: Vec<FileGrant>,
    },
    /// [`Stage::file_refused`].
    Refused { requester: ItemId, reason: Box<str> },
}

/// An open picker.
#[derive(Clone, Debug)]
struct Session {
    picker: ItemId,
    requester: ItemId,
    name: Box<str>,
    mode: FileMode,
    scope: FileScope,
    keep: bool,
    /// When the newest confirm gesture on the picker came, not yet spent.
    confirmed: Option<Ns>,
}

/// The pickers open and the choices waiting for the Program.
#[derive(Debug, Default)]
pub(crate) struct Files {
    sessions: Vec<Session>,
    gestures: Vec<FileGesture>,
    /// A press on a `PICK` region of an open picker, until its release: (picker, control).
    pressed: Option<(ItemId, NodeRef)>,
    /// Choices refused for want of a gesture.
    pub refused: u64,
}

impl Files {
    /// Whether a picker is open.
    pub(crate) fn open(&self) -> bool {
        !self.sessions.is_empty()
    }
}

impl<H: Host> Stage<H> {
    /// `ShellRequest::FilePicker`: picker element `picker` opened for component `requester`. It is
    /// shown in the screen layer of the output that shows the requester, above every other element
    /// but the call UI, and takes the keys, until its session ends.
    pub fn open_file_picker(
        &mut self,
        picker: ItemId,
        requester: ItemId,
        name: Box<str>,
        mode: FileMode,
        scope: FileScope,
        keep: bool,
    ) {
        let (Some(row), Some(asking)) = (self.item_row(picker), self.item_row(requester)) else {
            self.counters.requests_ignored += 1;
            return;
        };
        self.screen.files.sessions.retain(|s| s.picker != picker);
        self.screen.files.sessions.push(Session {
            picker,
            requester,
            name,
            mode,
            scope,
            keep,
            confirmed: None,
        });
        if self.row_pin(row).is_none() {
            self.pin_row(
                row,
                Some(ScreenPin {
                    anchor: [0.5, 0.5],
                    offset: [0.0, 0.0],
                    scale: 1.0,
                }),
            );
        }
        let s = self.screen_for(asking);
        if self.shell.placements.workspace[row as usize] != s {
            self.move_row_to_workspace(row, s);
        }
        self.place_at_layer(row, layer::PICKER);
        self.set_row_visible(row, Visible::Shown(true));
        self.keep_pickers_on_top();
        self.screen.modal = Some(picker);
    }

    /// `ShellRequest::FilePickerClosed`: the session ends; the picker no longer takes the keys and
    /// stacks by its layer again.
    pub fn close_file_picker(&mut self, picker: ItemId) {
        self.screen.files.sessions.retain(|s| s.picker != picker);
        if self.screen.files.pressed.is_some_and(|(p, _)| p == picker) {
            self.screen.files.pressed = None;
        }
        if self.screen.modal == Some(picker) {
            self.screen.modal = self.screen.files.sessions.last().map(|s| s.picker);
        }
    }

    /// Whether `item` is an open picker.
    pub(crate) fn is_picker(&self, item: ItemId) -> bool {
        self.screen.files.sessions.iter().any(|s| s.picker == item)
    }

    /// A press on a native control: one on a `PICK` region of an open picker waits for its
    /// release.
    pub(crate) fn pick_pressed(&mut self, item: ItemId, node: NodeRef, flags: u32) {
        self.screen.files.pressed =
            (flags & hit_flags::PICK != 0 && self.is_picker(item)).then_some((item, node));
    }

    /// The release of a press on a native control: a click (`click`) on the `PICK` control the
    /// press went to is a confirm gesture.
    pub(crate) fn pick_released(&mut self, item: ItemId, node: NodeRef, click: bool) {
        if click && self.screen.files.pressed == Some((item, node)) {
            self.confirm_pick(item);
        }
        self.screen.files.pressed = None;
    }

    /// A key routed to native item `item`: `Return` or the keypad's `Enter` pressed (not a repeat)
    /// while an open picker takes the keys is a confirm gesture.
    pub(crate) fn pick_key(
        &mut self,
        item: Option<ItemId>,
        keysym: u32,
        pressed: bool,
        repeat: bool,
    ) {
        if pressed
            && !repeat
            && (keysym == RETURN || keysym == KP_ENTER)
            && let Some(item) = item
            && self.is_picker(item)
        {
            self.confirm_pick(item);
        }
    }

    /// Clicks of assistive technology Content's core ran (`Txn::access`, DS-47): one on a
    /// `hit_flags::PICK` control of an open picker is a confirm gesture, as a click released on it
    /// is. Applied before the transaction's shell requests, so the picker's choice in the same
    /// transaction is honoured; the 1 s window and once per gesture hold as for the pointer.
    pub(crate) fn access_clicks(&mut self, clicks: &[(ItemId, NodeRef)]) {
        for &(item, node) in clicks {
            if self.is_picker(item) && self.is_pick_control(item, node) {
                self.confirm_pick(item);
            }
        }
    }

    /// Whether `node` of `item` is a `PICK` control in its newest hit map or in the one its output
    /// shows (the assistive tree follows Content's newest state; the screen may lag a frame).
    fn is_pick_control(&self, item: ItemId, node: NodeRef) -> bool {
        let Some(it) = self.items.get(item as usize) else {
            return false;
        };
        let picks = |m: &lince_wire::HitMap| {
            m.regions()
                .iter()
                .any(|r| r.target == node && r.flags & hit_flags::PICK != 0)
        };
        let shown = self
            .item_row(item)
            .and_then(|r| self.output_of_workspace(self.shell.placements.workspace[r as usize]))
            .and_then(|o| self.outputs.get(o))
            .and_then(|out| it.hits.for_flipped(out.flipped_turn));
        it.hits.newest().is_some_and(|m| picks(m)) || shown.is_some_and(|m| picks(m))
    }

    fn confirm_pick(&mut self, picker: ItemId) {
        let now = now_ns();
        if let Some(s) = self
            .screen
            .files
            .sessions
            .iter_mut()
            .find(|s| s.picker == picker)
        {
            s.confirmed = Some(now);
        }
    }

    /// `ShellRequest::FilePicked`: honoured within [`PICK_WINDOW_NS`] of a confirm gesture on the
    /// picker, once per gesture; the choice then waits for the Program.
    pub fn file_picked(&mut self, picker: ItemId, paths: Vec<PathBuf>) {
        let now = now_ns();
        let Some(s) = self
            .screen
            .files
            .sessions
            .iter_mut()
            .find(|s| s.picker == picker)
        else {
            self.screen.files.refused += 1;
            return;
        };
        let fresh = s
            .confirmed
            .take()
            .is_some_and(|t| now.saturating_sub(t) <= PICK_WINDOW_NS);
        if !fresh || paths.is_empty() {
            self.screen.files.refused += 1;
            return;
        }
        let s = s.clone();
        let kept = s.keep
            && self
                .item_row(s.requester)
                .is_some_and(|r| self.row_pin(r).is_some());
        self.screen.files.gestures.push(FileGesture {
            requester: s.requester,
            name: s.name,
            paths,
            mode: s.mode,
            scope: s.scope,
            origin: FileOrigin::Picked,
            kept,
        });
    }

    /// The choices the user made since the last call, for the Program: it mints a grant for each
    /// path and answers with [`Stage::file_granted`] or [`Stage::file_refused`].
    pub fn take_file_gestures(&mut self, out: &mut Vec<FileGesture>) {
        out.append(&mut self.screen.files.gestures);
    }

    /// The Program minted `grants` for component `requester`: Content hears
    /// `UiEvent::FileGranted`, in order with the input that led to it.
    pub fn file_granted(&mut self, requester: ItemId, grants: Vec<FileGrant>) {
        self.send_ui(UiEvent::FileGranted {
            item: requester,
            grants,
        });
    }

    /// The Program could not grant what the user chose for `requester` (unreadable, not a file,
    /// not a folder): Content hears `UiEvent::FileRefused`.
    pub fn file_refused(&mut self, requester: ItemId, reason: Box<str>) {
        self.send_ui(UiEvent::FileRefused {
            item: requester,
            reason,
        });
    }

    /// The topmost native element at device point `pos` of output `o`: where a drop onto the
    /// canvas lands, when it lands on an element (the code editor).
    pub fn item_at(&self, o: usize, pos: [f64; 2]) -> Option<ItemId> {
        match self.hit(o, pos) {
            Some(Hit::Item { item, .. }) => Some(item),
            _ => None,
        }
    }

    /// Every open picker above every other element of its screen but the call UI: one pass over
    /// its screen's stacking order each turn while a picker is open (other elements may be
    /// restacked, pinned or declared above it meanwhile), nothing otherwise.
    pub(crate) fn keep_pickers_on_top(&mut self) {
        for k in 0..self.screen.files.sessions.len() {
            let Some(row) = self.item_row(self.screen.files.sessions[k].picker) else {
                continue;
            };
            let ws = self.shell.placements.workspace[row as usize] as usize;
            let Some(w) = self.shell.workspaces.get(ws) else {
                continue;
            };
            let below: usize = w
                .z_list
                .iter()
                .filter(|&&r| r != row && self.row_layer(r) < layer::CALL)
                .count();
            if self.shell.placements.z_rank[row as usize] as usize != below {
                self.shell.place_in_stack(row, below);
                let h = self.shell.placements.half_ext[row as usize];
                self.damage_row(
                    row,
                    &crate::geom::Rect::from_xywh(0.0, 0.0, 2.0 * h[0], 2.0 * h[1]),
                );
            }
        }
    }

    /// `StageCtl::Files`: the Program's part, played by a test or a driver.
    pub(crate) fn on_files_ctl(&mut self, ctl: FilesCtl) {
        match ctl {
            FilesCtl::Take { reply } => {
                let mut out = Vec::new();
                self.take_file_gestures(&mut out);
                let _ = reply.send(out);
            }
            FilesCtl::Granted { requester, grants } => self.file_granted(requester, grants),
            FilesCtl::Refused { requester, reason } => self.file_refused(requester, reason),
        }
    }
}
