use crate::host::Host;
use crate::stage::Stage;
use crate::stage::input::Hit;
use crate::time::{Ns, now_ns};
use lince_wire::files::{FileGrant, FileMode, FileScope, PICK_WINDOW_NS};
use lince_wire::screen::{ScreenPin, Visible, layer};
use lince_wire::{ItemId, NodeRef, UiEvent, hit_flags};
use std::path::PathBuf;

const RETURN: u32 = 0xff0d;
const KP_ENTER: u32 = 0xff8d;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileOrigin {
    Picked,
    Dropped,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileGesture {
    pub requester: ItemId,
    pub name: Box<str>,
    pub paths: Vec<PathBuf>,
    pub mode: FileMode,
    pub scope: FileScope,
    pub origin: FileOrigin,
    pub kept: bool,
}

#[derive(Debug)]
pub enum FilesCtl {
    Take {
        reply: std::sync::mpsc::Sender<Vec<FileGesture>>,
    },
    Granted {
        requester: ItemId,
        grants: Vec<FileGrant>,
    },
    Refused { requester: ItemId, reason: Box<str> },
}

#[derive(Clone, Debug)]
struct Session {
    picker: ItemId,
    requester: ItemId,
    name: Box<str>,
    mode: FileMode,
    scope: FileScope,
    keep: bool,
    confirmed: Option<Ns>,
}

#[derive(Debug, Default)]
pub(crate) struct Files {
    sessions: Vec<Session>,
    gestures: Vec<FileGesture>,
    pressed: Option<(ItemId, NodeRef)>,
    pub refused: u64,
}

impl Files {
    pub(crate) fn open(&self) -> bool {
        !self.sessions.is_empty()
    }
}

impl<H: Host> Stage<H> {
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

    pub fn close_file_picker(&mut self, picker: ItemId) {
        self.screen.files.sessions.retain(|s| s.picker != picker);
        if self.screen.files.pressed.is_some_and(|(p, _)| p == picker) {
            self.screen.files.pressed = None;
        }
        if self.screen.modal == Some(picker) {
            self.screen.modal = self.screen.files.sessions.last().map(|s| s.picker);
        }
    }

    pub(crate) fn is_picker(&self, item: ItemId) -> bool {
        self.screen.files.sessions.iter().any(|s| s.picker == item)
    }

    pub(crate) fn pick_pressed(&mut self, item: ItemId, node: NodeRef, flags: u32) {
        self.screen.files.pressed =
            (flags & hit_flags::PICK != 0 && self.is_picker(item)).then_some((item, node));
    }

    pub(crate) fn pick_released(&mut self, item: ItemId, node: NodeRef, click: bool) {
        if click && self.screen.files.pressed == Some((item, node)) {
            self.confirm_pick(item);
        }
        self.screen.files.pressed = None;
    }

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

    pub(crate) fn access_clicks(&mut self, clicks: &[(ItemId, NodeRef)]) {
        for &(item, node) in clicks {
            if self.is_picker(item) && self.is_pick_control(item, node) {
                self.confirm_pick(item);
            }
        }
    }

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

    pub fn take_file_gestures(&mut self, out: &mut Vec<FileGesture>) {
        out.append(&mut self.screen.files.gestures);
    }

    pub fn file_granted(&mut self, requester: ItemId, grants: Vec<FileGrant>) {
        self.send_ui(UiEvent::FileGranted {
            item: requester,
            grants,
        });
    }

    pub fn file_refused(&mut self, requester: ItemId, reason: Box<str>) {
        self.send_ui(UiEvent::FileRefused {
            item: requester,
            reason,
        });
    }

    pub fn item_at(&self, o: usize, pos: [f64; 2]) -> Option<ItemId> {
        match self.hit(o, pos) {
            Some(Hit::Item { item, .. }) => Some(item),
            _ => None,
        }
    }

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
