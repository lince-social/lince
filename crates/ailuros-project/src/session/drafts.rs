//! Recoverable local drafts, the exported revision beside the journal head, crash
//! reconciliation and explicit export of earlier snapshots (Ailuros Authoring).
//!
//! **A draft is the home, a snapshot is a file.** A session keeps its working state in its home:
//! the journal (the scene, and since every source change is journaled the exact bytes of every
//! source, [`super::Session::journal_sources`]) and one small state file, `draft.json`
//! (`ailuros.draft/1`), written whole and atomically. A saved snapshot is the `.ailuros` archive
//! the builder chose; nothing of the home goes into it, and nothing of it is needed to recover
//! the home. [`Session::recover_in`] reopens a home after a crash.
//!
//! **The exported revision is not the head.** The journal head moves with every accepted edit;
//! the exported revision, and the journal position it was taken at, move only when a save is
//! adopted ([`Session::head`]).
//!
//! **A save in flight is recorded before its bytes.** The revision being saved is in the state
//! before the archive is written, and its digest as soon as it is known. A draft recovered with
//! such a save refuses to save again until [`Session::reconcile`] has compared the destination's
//! digest with that pending receipt.
//!
//! **One archive, one snapshot.** Every revision this home saved or opened keeps its members as
//! journal blobs, derived caches included, so [`Session::export_revision`] can write an earlier
//! snapshot as its own archive when another builder needs it. A blob that is missing or does not
//! match its recorded digest names the revision it damages.
//!
//! **Caches are rebuilt, never trusted.** A recovered derived member comes back only when every
//! input it names still has the digest it had when its revision was saved; otherwise it is
//! dropped and named, and a run makes it again.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::write::{self, Expectation};
use lince_journal::model::store::ModelStore;
use serde::{Deserialize, Serialize};

use super::{Opened, Receipt, Session, Staged, default_capabilities};
use crate::{Error, ProjectId, RevisionId};

/// The draft state file in a session's home.
pub const STATE: &str = "draft.json";
/// Its schema.
pub const SCHEMA: &str = "ailuros.draft/1";

/// A save begun and not yet adopted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingSave {
    /// The project being saved.
    pub project: String,
    /// The revision being saved.
    pub revision: String,
    /// The archive digest, once the bytes were written; `None` when the write had not finished.
    pub sha256: Option<String>,
}

/// One member of a saved revision, kept as a journal blob.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SavedMember {
    path: String,
    role: Role,
    #[serde(default)]
    inputs: Vec<String>,
    #[serde(default)]
    producer: Option<String>,
    sha256: String,
    /// The journal blob, lowercase hexadecimal.
    blob: String,
}

/// One saved revision: its primary design and its members.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SavedRevision {
    entry: String,
    members: Vec<SavedMember>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    schema: String,
    project: String,
    display: String,
    entry: String,
    base: Option<String>,
    exported: Option<String>,
    exported_at: Option<u64>,
    history: Vec<String>,
    pending: Option<PendingSave>,
    saved: BTreeMap<String, SavedRevision>,
    /// The project and revision a fork came from; absent for a project that is no fork, and in a
    /// state written before forks kept it.
    #[serde(default)]
    origin: Option<Origin>,
}

/// The source of a fork, as the draft state keeps it.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Origin {
    project: String,
    revision: String,
}

/// Where the working journal stands beside the last exported revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    /// The journal position of the newest accepted edit.
    pub journal: u64,
    /// The revision last exported, if any.
    pub exported: Option<RevisionId>,
    /// The journal position that revision was taken at.
    pub exported_at: Option<u64>,
    /// The sources edited since that export.
    pub unsaved: Vec<String>,
}

/// What [`Session::recover_in`] found.
#[derive(Clone, Debug, PartialEq)]
pub struct Recovered {
    /// The recovered session, as an open would describe it.
    pub opened: Opened,
    /// What the journal said while reopening: damaged or skipped records, missing blobs.
    pub notices: Vec<String>,
    /// Derived caches not brought back because an input moved; a run makes them again.
    pub dropped: Vec<String>,
    /// A save that was in progress: reconcile the destination before saving again.
    pub pending: Option<PendingSave>,
}

fn hex(hash: &[u8; 32]) -> String {
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

impl Session {
    /// Reopen the draft a session kept in `home`, after a crash or a restart.
    ///
    /// The design and every source come from the home's journal, the saved revisions and any
    /// save in progress from its state file. A derived cache comes back only when its inputs are
    /// unchanged. With a save in progress, saving is refused until [`Session::reconcile`].
    pub fn recover_in(home: &Path, limits: Limits) -> Result<(Session, Recovered), Error> {
        let bytes = std::fs::read(home.join(STATE)).map_err(|e| {
            Error::Refused(format!("this home holds no recoverable draft: {e}"))
        })?;
        let state: State = serde_json::from_slice(&bytes)
            .map_err(|e| Error::Refused(format!("the draft state cannot be read: {e}")))?;
        if state.schema != SCHEMA {
            return Err(Error::Refused(format!(
                "the draft state declares {:?}; this build reads {SCHEMA}",
                state.schema
            )));
        }
        let (store, opened) = ModelStore::open_dir(home)?;
        let mut session = Session::with_store(
            ProjectId(state.project),
            &state.display,
            home,
            limits,
            store,
        );
        session.saved = state.saved;
        session.entry = state.entry;
        session.base = state.base.map(RevisionId);
        session.exported = state.exported.map(RevisionId);
        session.exported_at = state.exported_at;
        session.history = state.history.into_iter().map(RevisionId).collect();
        session.origin = state
            .origin
            .map(|origin| (ProjectId(origin.project), RevisionId(origin.revision)));

        // The members of the last export: its roles name the recovered sources, and its derived
        // caches are the ones that may come back.
        if let Some(exported) = session.exported.clone() {
            session.exported_members = session.saved_members(&exported)?;
        }
        let files: Vec<(String, Vec<u8>)> = session
            .store
            .source_files()?
            .into_iter()
            .map(|(path, blob)| Ok((path.to_string(), session.store.blob(&blob)?)))
            .collect::<Result<_, std::io::Error>>()?;
        for (path, bytes) in files {
            let role = match session.exported_members.get(&path) {
                Some(saved) if saved.role != Role::Derived => saved.role,
                _ => session.registry.role_of(&path),
            };
            session.put_staged(&path, Staged::new(bytes, role));
        }
        // A cache comes back only when every input it names is staged with the digest it had
        // at the save; one made from another cache waits for that one, so the order is the
        // dependency order, found by repeating until nothing more comes back.
        let mut waiting: Vec<(String, Staged)> = session
            .exported_members
            .iter()
            .filter(|(_, member)| member.role == Role::Derived)
            .map(|(path, member)| (path.clone(), member.clone()))
            .collect();
        loop {
            let mut kept = Vec::new();
            for (index, (_, member)) in waiting.iter().enumerate() {
                let read: Option<BTreeMap<String, String>> = member
                    .inputs
                    .iter()
                    .map(|input| {
                        let then = session.exported_members.get(input)?;
                        let now = session.staged.get(input)?;
                        (then.digest == now.digest).then(|| (input.clone(), now.digest.clone()))
                    })
                    .collect();
                if let Some(read) = read {
                    kept.push((index, read));
                }
            }
            if kept.is_empty() {
                break;
            }
            for (index, read) in kept.into_iter().rev() {
                let (path, member) = waiting.remove(index);
                session.put_staged(&path, member);
                session.track_result(&path, read)?;
            }
        }
        let dropped: Vec<String> = waiting.into_iter().map(|(path, _)| path).collect();
        let pending = state.pending;
        session.unreconciled = pending.is_some();
        session.pending_receipt = pending.as_ref().and_then(|pending| {
            pending.sha256.as_ref().map(|sha256| Receipt {
                project: pending.project.clone(),
                revision: pending.revision.clone(),
                sha256: sha256.clone(),
            })
        });
        session.pending_save = pending.clone();
        session.review = session.rebuild_review();
        session.capabilities = default_capabilities(&session.registry);
        let recovered = Recovered {
            opened: session.opened(),
            notices: opened.notices,
            dropped,
            pending,
        };
        Ok((session, recovered))
    }

    /// Where the working journal stands beside the last exported revision.
    pub fn head(&self) -> Head {
        Head {
            journal: self.store.seen(),
            exported: self.exported.clone(),
            exported_at: self.exported_at,
            unsaved: self.unsaved(),
        }
    }

    /// The home this session keeps its draft in: give it to [`Session::recover_in`].
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The save in progress, if one was begun and not adopted.
    pub fn pending_save(&self) -> Option<&PendingSave> {
        self.pending_save.as_ref()
    }

    /// The digest of every member of a revision this home saved or opened, by path.
    pub(super) fn saved_digests(&self, revision: &str) -> Option<BTreeMap<&str, &str>> {
        self.saved.get(revision).map(|saved| {
            saved
                .members
                .iter()
                .map(|member| (member.path.as_str(), member.sha256.as_str()))
                .collect()
        })
    }

    /// The revisions this home can export, oldest first as they were saved or opened.
    pub fn saved_revisions(&self) -> Vec<RevisionId> {
        self.history
            .iter()
            .filter(|revision| self.saved.contains_key(&revision.0))
            .cloned()
            .collect()
    }

    /// Write one earlier revision this home saved or opened as its own archive at `to`.
    ///
    /// An archive carries one snapshot, so this is how another builder gets an earlier one. The
    /// members are the ones that revision carried, byte for byte; a blob that is missing or
    /// does not match names the damaged revision and writes nothing.
    pub fn export_revision(
        &self,
        revision: &RevisionId,
        to: &Path,
        expect: Expectation,
    ) -> Result<Receipt, Error> {
        let entry = self
            .saved
            .get(&revision.0)
            .map(|saved| saved.entry.clone())
            .ok_or_else(|| {
                Error::Refused(format!(
                    "{revision} was not saved or opened in this home, so its members are not \
                     kept here"
                ))
            })?;
        let members = self.saved_members(revision)?;
        let snapshot = self.snapshot_with(&entry, revision, &members)?;
        write::write_snapshot(&snapshot, to, &expect, self.limits)
            .map_err(|error| Error::Package(error.to_string()))
    }

    /// Write one revision this home saved or opened into the unpacked working directory `root`,
    /// at the same logical paths, so KiCad, Cargo and other tools keep working on it.
    ///
    /// `expect` names the revision the directory holds now ([`Expectation::absent`] for a new
    /// one). A member edited outside Lince since that revision is refused by name and nothing is
    /// written; a file no manifest names is never touched ([`write::write_unpacked`]).
    pub fn unpack_revision(
        &self,
        revision: &RevisionId,
        root: &Path,
        expect: Expectation,
    ) -> Result<(), Error> {
        let entry = self
            .saved
            .get(&revision.0)
            .map(|saved| saved.entry.clone())
            .ok_or_else(|| {
                Error::Refused(format!(
                    "{revision} was not saved or opened in this home, so its members are not \
                     kept here"
                ))
            })?;
        let members = self.saved_members(revision)?;
        let snapshot = self.snapshot_with(&entry, revision, &members)?;
        write::write_unpacked(&snapshot, root, &expect, self.limits)
            .map_err(|error| Error::Package(error.to_string()))
    }

    /// The members of one saved revision, read back from the journal blobs and checked.
    fn saved_members(&self, revision: &RevisionId) -> Result<BTreeMap<String, Staged>, Error> {
        let saved = self.saved.get(&revision.0).ok_or_else(|| {
            Error::Refused(format!("{revision} is not kept in this home"))
        })?;
        let damaged = |path: &str, why: String| {
            Error::Refused(format!(
                "revision {revision} is damaged: the bytes of {path} {why}"
            ))
        };
        let mut out = BTreeMap::new();
        for member in &saved.members {
            let blob = unhex(&member.blob)
                .ok_or_else(|| damaged(&member.path, "are named by no valid blob".to_owned()))?;
            let bytes = self
                .store
                .blob(&blob)
                .map_err(|e| damaged(&member.path, format!("cannot be read: {e}")))?;
            let staged = Staged {
                digest: super::sha256_hex(&bytes),
                bytes,
                role: member.role,
                inputs: member.inputs.clone(),
                producer: member.producer.clone(),
            };
            if staged.digest != member.sha256 {
                return Err(damaged(&member.path, "do not match their recorded digest".to_owned()));
            }
            out.insert(member.path.clone(), staged);
        }
        Ok(out)
    }

    /// Keep every member of `revision` as a journal blob, so it can be exported later.
    pub(super) fn record_saved(
        &mut self,
        revision: &RevisionId,
        members: &BTreeMap<String, Staged>,
    ) -> Result<(), Error> {
        let blobs = self
            .store
            .put_blobs(members.values().map(|staged| staged.bytes.as_slice()))?;
        let mut kept = Vec::with_capacity(members.len());
        for ((path, staged), blob) in members.iter().zip(blobs) {
            kept.push(SavedMember {
                path: path.clone(),
                role: staged.role,
                inputs: staged.inputs.clone(),
                producer: staged.producer.clone(),
                sha256: staged.digest.clone(),
                blob: hex(&blob),
            });
        }
        self.saved.insert(
            revision.0.clone(),
            SavedRevision {
                entry: self.entry.clone(),
                members: kept,
            },
        );
        Ok(())
    }

    /// Refuse a save while a recovered save in progress has not been reconciled.
    pub(super) fn refuse_unreconciled(&self) -> Result<(), Error> {
        if !self.unreconciled {
            return Ok(());
        }
        let revision = self
            .pending_save
            .as_ref()
            .map(|pending| pending.revision.as_str())
            .unwrap_or("a revision");
        Err(Error::Refused(format!(
            "a save of {revision} was in progress when this draft was last open; reconcile the \
             destination's digest with it before saving again"
        )))
    }

    /// Record, durably, that `revision` is about to be written.
    pub(super) fn begin_save(&mut self, revision: &RevisionId) -> Result<(), Error> {
        self.pending_save = Some(PendingSave {
            project: self.project.0.clone(),
            revision: revision.0.clone(),
            sha256: None,
        });
        self.write_state()
    }

    /// Record, durably, the digest of the bytes just written.
    pub(super) fn wrote_save(&mut self, receipt: &Receipt) -> Result<(), Error> {
        self.pending_save = Some(PendingSave {
            project: receipt.project.clone(),
            revision: receipt.revision.clone(),
            sha256: Some(receipt.sha256.clone()),
        });
        self.write_state()
    }

    /// Record, durably, that `revision` was adopted with `members`.
    pub(super) fn adopted_save(
        &mut self,
        revision: &RevisionId,
        members: &BTreeMap<String, Staged>,
    ) -> Result<(), Error> {
        self.record_saved(revision, members)?;
        self.pending_save = None;
        self.write_state()
    }

    /// Write the draft state whole: a temporary sibling, synced, renamed over the old one.
    pub(super) fn write_state(&self) -> Result<(), Error> {
        let state = State {
            schema: SCHEMA.to_owned(),
            project: self.project.0.clone(),
            display: self.display.clone(),
            entry: self.entry.clone(),
            base: self.base.as_ref().map(|revision| revision.0.clone()),
            exported: self.exported.as_ref().map(|revision| revision.0.clone()),
            exported_at: self.exported_at,
            history: self.history.iter().map(|revision| revision.0.clone()).collect(),
            pending: self.pending_save.clone(),
            saved: self.saved.clone(),
            origin: self.origin.as_ref().map(|(project, revision)| Origin {
                project: project.0.clone(),
                revision: revision.0.clone(),
            }),
        };
        let bytes = serde_json::to_vec_pretty(&state)
            .map_err(|e| Error::Refused(format!("the draft state cannot be written: {e}")))?;
        let path = self.home.join(STATE);
        let temporary = self.home.join(format!("{STATE}.tmp"));
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, &path)?;
        // The rename is durable once the directory is; a platform that cannot open a
        // directory to sync it keeps the file's own sync.
        if let Ok(directory) = std::fs::File::open(&self.home) {
            let _ = directory.sync_all();
        }
        Ok(())
    }
}
