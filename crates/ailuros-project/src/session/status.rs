//! What every view attached to one session shows about its project: the selected source, the
//! revision and the save state (01-project, the native authoring route).
//!
//! Each answer is typed here, from the session itself and from what the destination's write grant
//! said, so every attached view reads one answer and no view keeps a version of its own. The
//! revision a view shows is [`Session::base`]; the two answers below complete it.
//!
//! **The save state follows the grant, not the scratch copy.** The interface stages a snapshot in a
//! scratch directory through [`Session::save_revision`] and then hands the bytes to the Program
//! through the write grant. Until the Program reports the write accepted, the revision is
//! [`SaveState::Unconfirmed`], however complete the staged copy is: a refused or interrupted write
//! never reads as saved.

use std::fmt;

use super::{Receipt, Session};
use crate::RevisionId;
use crate::objects::{ObjectKey, ObjectRef};

/// The source a view shows as selected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectedSource {
    /// Nothing is selected: the project's entry, the primary design every view opens on.
    Entry(String),
    /// The staged source file that holds the selected object at this revision.
    Holds {
        /// The package path of the source.
        path: String,
        /// The selected object.
        object: ObjectRef,
    },
    /// The selected object is a scene definition or placement: it lives in the project's journal,
    /// not in a source file of its own.
    Scene(ObjectRef),
    /// The selection names nothing this revision carries. It is reported, never replaced by a
    /// source that happens to match its label.
    Lost(ObjectRef),
}

impl fmt::Display for SelectedSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SelectedSource::Entry(path) => {
                write!(f, "{path} · the project's entry · nothing is selected")
            }
            SelectedSource::Holds { path, object } => {
                write!(f, "{path} · holds the selected {}", object.key)
            }
            SelectedSource::Scene(object) => write!(
                f,
                "no source file · the selected {} lives in the project's scene journal",
                object.key
            ),
            SelectedSource::Lost(object) => write!(
                f,
                "no source · the selected {} does not resolve at this revision",
                object.key
            ),
        }
    }
}

/// What the destination's write grant has said about this project's saves, as the interface
/// heard it from the Program.
#[derive(Clone, Copy, Debug, Default)]
pub struct Published<'a> {
    /// The receipt of the last revision the destination accepted.
    pub accepted: Option<&'a Receipt>,
    /// A revision staged and handed to the destination, not accepted yet: a write still under way,
    /// one the destination refused, or one a fault interrupted.
    pub pending: Option<&'a Receipt>,
    /// The last thing the save said, quoted beside an unconfirmed revision so the reason travels
    /// with it.
    pub said: Option<&'a str>,
}

/// Whether the project's draft is safely written, as every attached view shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveState {
    /// Nothing was ever written: every source exists only in this draft.
    Unsaved {
        /// How many sources the draft holds.
        sources: usize,
    },
    /// A revision was staged and handed to the destination, which has not accepted it.
    Unconfirmed {
        /// The revision handed over.
        revision: RevisionId,
        /// The SHA-256 of the staged archive bytes.
        digest: String,
        /// What the save said last.
        said: Option<String>,
    },
    /// The revision the destination holds, or the one this draft was opened from, is exactly the
    /// draft.
    Saved {
        /// That revision.
        revision: RevisionId,
        /// The digest the destination accepted; `None` for a revision as it was opened.
        digest: Option<String>,
    },
    /// The draft has sources that differ from the revision last saved or opened.
    Edited {
        /// The revision the edits are measured from.
        revision: RevisionId,
        /// Every source added, changed or removed since, by path.
        changed: Vec<String>,
    },
    /// The destination holds a revision other than the one this draft was written or opened at.
    Diverged {
        /// The revision this draft is based on, when it has one.
        draft: Option<RevisionId>,
        /// The revision the destination last accepted.
        destination: RevisionId,
        /// The sources that differ from the draft's own revision.
        changed: Vec<String>,
    },
    /// The project keeps its prior base when adoption is blocked. A grant
    /// can still have durably accepted the new snapshot.
    Blocked {
        /// The revision written with adoption blocked.
        staged: RevisionId,
        /// The revision the project stays at, when it has one.
        held: Option<RevisionId>,
        /// Receipt of the destination for this exact project and revision.
        accepted_digest: Option<String>,
        /// Edits made since that snapshot, even while review is pending.
        changed: Vec<String>,
    },
}

impl fmt::Display for SaveState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveState::Unsaved { sources } => write!(
                f,
                "Never saved · {sources} source(s) exist only in this draft · Save revision asks \
                 where to write it"
            ),
            SaveState::Unconfirmed {
                revision,
                digest,
                said,
            } => {
                write!(
                    f,
                    "Not confirmed · revision {revision} · digest {} was handed to the destination, \
                     which has not accepted it · the draft is intact",
                    short(digest)
                )?;
                match said {
                    Some(said) => write!(f, " · {said}"),
                    None => Ok(()),
                }
            }
            SaveState::Saved {
                revision,
                digest: Some(digest),
            } => write!(
                f,
                "Saved · revision {revision} · digest {} · no unsaved edits",
                short(digest)
            ),
            SaveState::Saved {
                revision,
                digest: None,
            } => write!(f, "Saved · revision {revision} · no unsaved edits"),
            SaveState::Edited { revision, changed } => write!(
                f,
                "Unsaved edits · {} source(s) changed since revision {revision}: {}",
                changed.len(),
                changed.join(", ")
            ),
            SaveState::Diverged {
                draft,
                destination,
                changed,
            } => {
                write!(f, "Diverged · the destination holds revision {destination}")?;
                match draft {
                    Some(draft) => write!(f, " · this draft is based on revision {draft}")?,
                    None => write!(f, " · this draft has no saved revision of its own")?,
                }
                write!(
                    f,
                    " with {} source(s) changed · Check destination names what survives, and Save \
                     revision writes this draft",
                    changed.len()
                )
            }
            SaveState::Blocked { staged, held, accepted_digest, changed } => {
                write!(f, "Adoption blocked · revision {staged}")?;
                match accepted_digest {
                    Some(hash) => write!(f, " written and flushed through its grant · digest {}", short(hash))?,
                    None => write!(f, " staged · no confirmed destination receipt")?,
                }
                match held {
                    Some(held) => write!(f, " · the project stays at revision {held}")?,
                    None => write!(f, " · no revision adopted yet")?,
                }
                if changed.is_empty() {
                    write!(f, " · no later edits")
                } else {
                    write!(f, " · {} later change(s): {}", changed.len(), changed.join(", "))
                }
            }
        }
    }
}

/// The first twelve hexadecimal digits of a digest, as the Project panel shows them.
fn short(digest: &str) -> &str {
    digest.get(..12).unwrap_or(digest)
}

impl Session {
    /// The source that holds `selection` at this revision, or the entry when nothing is selected.
    ///
    /// A selection of another project, or one that no longer resolves here, is
    /// [`SelectedSource::Lost`]: a label that happens to match is not the same object.
    pub fn selected_source(&self, selection: Option<&ObjectRef>) -> SelectedSource {
        let Some(object) = selection else {
            return SelectedSource::Entry(self.entry.clone());
        };
        if object.project != self.project {
            return SelectedSource::Lost(object.clone());
        }
        match &object.key {
            ObjectKey::Definition(_) | ObjectKey::Placement(_) => {
                if self.resolve(object).is_ok() {
                    SelectedSource::Scene(object.clone())
                } else {
                    SelectedSource::Lost(object.clone())
                }
            }
            ObjectKey::Source { path } if self.staged.contains_key(path) => {
                SelectedSource::Holds {
                    path: path.clone(),
                    object: object.clone(),
                }
            }
            ObjectKey::Source { .. } => SelectedSource::Lost(object.clone()),
            key => match self.path_of(key) {
                Some(path) if self.staged.contains_key(&path) && self.resolve(object).is_ok() => {
                    SelectedSource::Holds {
                        path,
                        object: object.clone(),
                    }
                }
                _ => SelectedSource::Lost(object.clone()),
            },
        }
    }

    /// Whether this draft is safely written, judged against what the destination's grant said.
    ///
    /// A pending receipt wins: until the destination accepts a handed-over revision, nothing is
    /// called saved. A revision written with its adoption blocked advanced [`Session::exported`]
    /// and not [`Session::base`], and is said so. Otherwise the staged sources are compared with
    /// the revision this draft was last written or opened at, and that revision with the one the
    /// destination last accepted.
    pub fn save_state(&self, published: Published<'_>) -> SaveState {
        if let Some(pending) = published.pending {
            return SaveState::Unconfirmed {
                revision: RevisionId(pending.revision.clone()),
                digest: pending.sha256.clone(),
                said: published.said.map(str::to_owned),
            };
        }
        if let Some(staged) = self.exported.as_ref().filter(|e| Some(*e) != self.base.as_ref()) {
            return SaveState::Blocked {
                staged: staged.clone(),
                held: self.base.clone(),
                accepted_digest: published.accepted
                    .filter(|a| a.project == self.project.0 && a.revision == staged.0)
                    .map(|a| a.sha256.clone()),
                changed: self.unsaved(),
            };
        }
        let changed = self.unsaved();
        let accepted = published.accepted.map(|a| RevisionId(a.revision.clone()));
        match (&self.exported, accepted) {
            (None, None) => SaveState::Unsaved {
                sources: self.staged.len(),
            },
            // The destination holds a revision this session never adopted: an interrupted save
            // that `Check destination` found published, or another writer's.
            (None, Some(destination)) => SaveState::Diverged {
                draft: None,
                destination,
                changed,
            },
            (Some(draft), Some(destination)) if *draft != destination => SaveState::Diverged {
                draft: Some(draft.clone()),
                destination,
                changed,
            },
            (Some(draft), _) if changed.is_empty() => SaveState::Saved {
                revision: draft.clone(),
                digest: published.accepted.map(|a| a.sha256.clone()),
            },
            (Some(draft), _) => SaveState::Edited {
                revision: draft.clone(),
                changed,
            },
        }
    }
}
