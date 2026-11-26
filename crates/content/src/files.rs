//! Files a component reaches through the interface's own picker (`05u` #40; stage DS-42): no
//! component names a path.
//!
//! A component asks with [`World::pick_file`]. The opener the workspace tools install once
//! ([`World::set_file_picker`]) makes the picker element, an ordinary element of trusted built-in
//! code; Content tells the Stage (`ShellRequest::FilePicker`), which keeps the picker above every
//! other element and watches for the user's confirm gesture on it. The picker hands the chosen
//! paths to the Stage ([`World::file_picked`]), the Program mints the grants, and the requester
//! hears [`ShellEvent::FileGranted`] — sources to fetch and save through, none naming a path — or
//! [`ShellEvent::FileRefused`]. A picker closed without a choice ([`World::file_picker_closed`],
//! or the element removed) refuses the request here with [`CANCELLED`]: the Stage sends nothing
//! on a cancel.
//!
//! A confirm control's `hit_flags::PICK` is published only while its item is a picker with an
//! open session, whatever a component sets in its handlers: no other element, and no composition,
//! can carry it (the Stage checks again).

use crate::world::{ShellEvent, World};
use lince_wire::{FileGrant, FileMode, FileScope, ItemId, ShellRequest};
use rustc_hash::FxHashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// What a component asked of the file picker, as the opener receives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerAsk {
    pub requester: ItemId,
    /// The requester as Content names it (its item's title), for the picker to show who asks
    /// ("Code editor wants to read and write a file").
    pub name: Arc<str>,
    pub mode: FileMode,
    pub scope: FileScope,
}

/// Makes (or shows) the interface's picker element for a request and returns its item; `None`
/// when no picker can open.
pub type PickerOpener = Rc<dyn Fn(&mut World, &PickerAsk) -> Option<ItemId>>;

/// What lets the picker hand over the user's choice ([`World::file_picked_with`]): given once, to
/// whoever installs the opener ([`World::set_file_picker`]); no other code can make one, so no
/// other built-in code can send a choice in the second after a real gesture.
#[derive(Debug)]
pub struct PickerKey {
    id: u64,
}

/// The reason of a request refused because no picker could open.
pub const NO_PICKER: &str = "No file picker is available";
/// The reason of a request whose picker closed without a choice.
pub const CANCELLED: &str = "Cancelled";

/// An open picker: who asked, and whether the user chose (the Program answers then).
#[derive(Clone, Copy, Debug)]
struct Session {
    requester: ItemId,
    picked: bool,
}

/// The picker's opener and its open sessions, by picker item.
#[derive(Default)]
pub struct Files {
    opener: Option<PickerOpener>,
    /// The key the installed opener was given (0: none).
    key: u64,
    sessions: FxHashMap<ItemId, Session>,
}

impl Files {
    /// Whether `item` is a picker with an open session: only then are its `pick` controls
    /// published with `hit_flags::PICK`.
    pub fn is_open_picker(&self, item: ItemId) -> bool {
        self.sessions.contains_key(&item)
    }
}

impl World {
    /// Installs what opens the interface's picker element (the workspace tools, once), and gives
    /// the key its picker hands the user's choice over with: installing again makes earlier keys
    /// worthless.
    pub fn set_file_picker(&mut self, open: PickerOpener) -> PickerKey {
        self.files.opener = Some(open);
        self.files.key = self.files.key.wrapping_add(1).max(1);
        PickerKey { id: self.files.key }
    }

    /// Component `requester` asks the user for a file or a folder through the interface's picker
    /// (`05u` #40). The installed opener makes the picker; the Stage is told, and the requester
    /// later hears [`ShellEvent::FileGranted`] or [`ShellEvent::FileRefused`]. With no opener, an
    /// opener that returns `None`, or a requester Content does not know, the request is refused at
    /// once (heard in the next turn, never inside this call). `keep` asks that a requester pinned
    /// to the screen keep the grant across restarts. Returns the picker.
    pub fn pick_file(&mut self, requester: ItemId, mode: FileMode, scope: FileScope, keep: bool) -> Option<ItemId> {
        let name = self.items.get(&requester).map(|i| i.title.clone());
        let opened = match (name, self.files.opener.clone()) {
            (Some(name), Some(open)) => {
                let ask = PickerAsk { requester, name, mode, scope };
                open(self, &ask).map(|p| (p, ask.name))
            }
            _ => None,
        };
        let Some((picker, name)) = opened else {
            self.refuse_file(requester, NO_PICKER);
            return None;
        };
        // A picker reopened for another request: the earlier one is cancelled.
        self.picker_gone(picker);
        self.files.sessions.insert(picker, Session { requester, picked: false });
        // Its confirm controls carry `PICK` from now on.
        self.hit_dirty.insert(picker);
        self.shell.push(ShellRequest::FilePicker { picker, requester, name: name.as_ref().into(), mode, scope, keep });
        Some(picker)
    }

    /// The picker element hands over what the user chose (after the confirm gesture the Stage
    /// saw on it), with the key [`World::set_file_picker`] gave: the Stage lets it through to the
    /// Program, which answers the requester. Without the installed opener's key, or for an item
    /// that is not an open picker, nothing is sent; returns whether it was.
    pub fn file_picked_with(&mut self, key: &PickerKey, picker: ItemId, paths: Vec<PathBuf>) -> bool {
        if key.id == 0 || key.id != self.files.key {
            return false;
        }
        let Some(s) = self.files.sessions.get_mut(&picker) else {
            return false;
        };
        s.picked = true;
        self.shell.push(ShellRequest::FilePicked { picker, paths });
        true
    }

    /// The choice without the key: kept only until the workspace tools' picker hands it over with
    /// [`World::file_picked_with`] (the key from [`World::set_file_picker`]), then removed.
    pub fn file_picked(&mut self, picker: ItemId, paths: Vec<PathBuf>) {
        if let Some(s) = self.files.sessions.get_mut(&picker) {
            s.picked = true;
        }
        self.shell.push(ShellRequest::FilePicked { picker, paths });
    }

    /// The picker element closed (done or cancelled): its session ends. Without a choice the
    /// requester hears [`CANCELLED`].
    pub fn file_picker_closed(&mut self, picker: ItemId) {
        self.shell.push(ShellRequest::FilePickerClosed { picker });
        self.picker_gone(picker);
    }

    /// The session of `picker` ends (closed, removed, reopened): a request with no choice is
    /// refused as cancelled.
    pub(crate) fn picker_gone(&mut self, picker: ItemId) {
        if let Some(s) = self.files.sessions.remove(&picker) {
            self.hit_dirty.insert(picker);
            if !s.picked {
                self.refuse_file(s.requester, CANCELLED);
            }
        }
    }

    /// A refusal decided here: heard in the next turn, so a component asking from its own handler
    /// is never called back inside it.
    fn refuse_file(&mut self, item: ItemId, reason: &str) {
        let reason: Box<str> = reason.into();
        self.poster().post(move |w| w.shell_event(&ShellEvent::FileRefused { item, reason }));
    }

    /// The Program's answer, through the Stage (`UiEvent::FileGranted`).
    pub(crate) fn file_granted(&mut self, item: ItemId, grants: Vec<FileGrant>) {
        self.shell_event(&ShellEvent::FileGranted { item, grants });
    }

    /// The Program could not grant what the user chose (`UiEvent::FileRefused`).
    pub(crate) fn file_refused(&mut self, item: ItemId, reason: Box<str>) {
        self.shell_event(&ShellEvent::FileRefused { item, reason });
    }
}
