use std::fmt;

use super::{Receipt, Session};
use crate::RevisionId;
use crate::objects::{ObjectKey, ObjectRef};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectedSource {
    Entry(String),
    Holds {
        path: String,
        object: ObjectRef,
    },
    Scene(ObjectRef),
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

#[derive(Clone, Copy, Debug, Default)]
pub struct Published<'a> {
    pub accepted: Option<&'a Receipt>,
    pub pending: Option<&'a Receipt>,
    pub said: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveState {
    Unsaved {
        sources: usize,
    },
    Unconfirmed {
        revision: RevisionId,
        digest: String,
        said: Option<String>,
    },
    Saved {
        revision: RevisionId,
        digest: Option<String>,
    },
    Edited {
        revision: RevisionId,
        changed: Vec<String>,
    },
    Diverged {
        draft: Option<RevisionId>,
        destination: RevisionId,
        changed: Vec<String>,
    },
    Blocked {
        staged: RevisionId,
        held: Option<RevisionId>,
        accepted_digest: Option<String>,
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

fn short(digest: &str) -> &str {
    digest.get(..12).unwrap_or(digest)
}

impl Session {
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
