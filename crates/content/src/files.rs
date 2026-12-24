use crate::world::{ShellEvent, World};
use lince_wire::{FileGrant, FileMode, FileScope, ItemId, ShellRequest};
use rustc_hash::FxHashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerAsk {
    pub requester: ItemId,
    pub name: Arc<str>,
    pub mode: FileMode,
    pub scope: FileScope,
}

pub type PickerOpener = Rc<dyn Fn(&mut World, &PickerAsk) -> Option<ItemId>>;

#[derive(Debug)]
pub struct PickerKey {
    id: u64,
}

pub const NO_PICKER: &str = "No file picker is available";
pub const CANCELLED: &str = "Cancelled";

#[derive(Clone, Copy, Debug)]
struct Session {
    requester: ItemId,
    picked: bool,
}

#[derive(Default)]
pub struct Files {
    opener: Option<PickerOpener>,
    key: u64,
    sessions: FxHashMap<ItemId, Session>,
}

impl Files {
    pub fn is_open_picker(&self, item: ItemId) -> bool {
        self.sessions.contains_key(&item)
    }
}

impl World {
    pub fn set_file_picker(&mut self, open: PickerOpener) -> PickerKey {
        self.files.opener = Some(open);
        self.files.key = self.files.key.wrapping_add(1).max(1);
        PickerKey { id: self.files.key }
    }

    pub fn pick_file(
        &mut self,
        requester: ItemId,
        mode: FileMode,
        scope: FileScope,
        keep: bool,
    ) -> Option<ItemId> {
        let name = self.items.get(&requester).map(|i| i.title.clone());
        let opened = match (name, self.files.opener.clone()) {
            (Some(name), Some(open)) => {
                let ask = PickerAsk {
                    requester,
                    name,
                    mode,
                    scope,
                };
                open(self, &ask).map(|p| (p, ask.name))
            }
            _ => None,
        };
        let Some((picker, name)) = opened else {
            self.refuse_file(requester, NO_PICKER);
            return None;
        };
        self.picker_gone(picker);
        self.files.sessions.insert(
            picker,
            Session {
                requester,
                picked: false,
            },
        );
        self.hit_dirty.insert(picker);
        self.shell.push(ShellRequest::FilePicker {
            picker,
            requester,
            name: name.as_ref().into(),
            mode,
            scope,
            keep,
        });
        Some(picker)
    }

    pub fn file_picked_with(
        &mut self,
        key: &PickerKey,
        picker: ItemId,
        paths: Vec<PathBuf>,
    ) -> bool {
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

    pub fn file_picker_closed(&mut self, picker: ItemId) {
        self.shell.push(ShellRequest::FilePickerClosed { picker });
        self.picker_gone(picker);
    }

    pub(crate) fn picker_gone(&mut self, picker: ItemId) {
        if let Some(s) = self.files.sessions.remove(&picker) {
            self.hit_dirty.insert(picker);
            if !s.picked {
                self.refuse_file(s.requester, CANCELLED);
            }
        }
    }

    fn refuse_file(&mut self, item: ItemId, reason: &str) {
        let reason: Box<str> = reason.into();
        self.poster()
            .post(move |w| w.shell_event(&ShellEvent::FileRefused { item, reason }));
    }

    pub(crate) fn file_granted(&mut self, item: ItemId, grants: Vec<FileGrant>) {
        self.shell_event(&ShellEvent::FileGranted { item, grants });
    }

    pub(crate) fn file_refused(&mut self, item: ItemId, reason: Box<str>) {
        self.shell_event(&ShellEvent::FileRefused { item, reason });
    }
}
