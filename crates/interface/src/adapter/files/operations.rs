//! File Explorer and delegated changes open the same scoped capabilities.
//! Keep entries alive between the last guard check and the actual operation.
use super::*;
use lince_editor::operations::{Entry as Selected, TrashTicket};

enum Pending {
    Create(Resolved, Arc<str>, bool),
    Move(Selected, Resolved, OpDone),
    Trash(Resolved, Selected, Arc<str>),
    Restore(Scope, TrashTicket, Arc<str>),
}

pub(crate) struct ChangePlan(Pending);

pub(crate) fn prepare_change(grants: &FileGrants, op: FileOp) -> Result<ChangePlan, String> {
    let directory = matches!(op, FileOp::NewFolder { .. });
    Ok(ChangePlan(match op {
        FileOp::NewFile { dir, name } | FileOp::NewFolder { dir, name } => {
            let made = place::join(&dir, &name);
            Pending::Create(writable(grants, &made)?, made, directory)
        }
        FileOp::Move { entry, to } => {
            let (from, target) = (writable(grants, &entry)?, writable(grants, &to)?);
            let moving = from.scope.entry(&from.path)?;
            Pending::Move(moving, target, OpDone::Moved { from: entry, to })
        }
        FileOp::Trash { entry } => {
            let at = writable(grants, &entry)?;
            let going = at.scope.entry(&at.path)?;
            Pending::Trash(at, going, Arc::from(place::root_of(&entry)))
        }
        FileOp::Restore { ticket } => {
            if !place::valid_rel(&ticket.original) || !place::valid_rel(&ticket.stored) {
                return Err("This deletion cannot be undone".into());
            }
            let at = writable(grants, &ticket.root)?;
            let stored = TrashTicket {
                original: at.scope.path.join(&*ticket.original),
                stored: at.scope.path.join(&*ticket.stored),
            };
            Pending::Restore(at.scope, stored, place::join(&ticket.root, &ticket.original))
        }
    }))
}

impl ChangePlan {
    /// Ordinary interactive file changes own their review. A delegated
    /// operation must additionally match an exact entry and vacant destination.
    pub(crate) fn reviewed(self) -> Result<(Self, Vec<String>), String> {
        let plan = match self.0 {
            Pending::Restore(scope, ticket, place) => {
                let moving = scope.review_restore(&ticket)?;
                let destination = Resolved { scope, path:ticket.original, writable:true };
                Pending::Move(moving, destination, OpDone::Restored { place })
            }
            other => other,
        };
        let identities = match &plan {
            Pending::Create(at, _, _) => vec![at.scope.vacant_identity(&at.path)?],
            Pending::Move(entry, at, _) => {
                if at.path.starts_with(&entry.path) {
                    return Err("An item cannot be moved inside itself".into());
                }
                vec![entry.review_identity()?, at.scope.vacant_identity(&at.path)?]
            }
            Pending::Trash(_, entry, _) => vec![entry.review_identity()?],
            Pending::Restore(..) => unreachable!(),
        };
        Ok((Self(plan), identities))
    }

    pub(crate) fn commit(self) -> Result<OpDone, String> {
        match self.0 {
            Pending::Create(at, place, directory) => {
                if directory { at.scope.create_directory(&at.path)?; }
                else { at.scope.create(&at.path)?; }
                Ok(OpDone::Created { place })
            }
            Pending::Move(entry, target, receipt) => {
                target.scope.move_entry(&entry, &target.path)?;
                Ok(receipt)
            }
            Pending::Trash(at, going, root) => {
                let ticket = at.scope.trash(&going)?;
                Ok(OpDone::Trashed {
                    ticket: Ticket {
                        root,
                        original: inside(&at.scope, &ticket.original)?,
                        stored: inside(&at.scope, &ticket.stored)?,
                    },
                })
            }
            Pending::Restore(scope, ticket, place) => {
                scope.restore_trash(&ticket)?;
                Ok(OpDone::Restored { place })
            }
        }
    }
}
