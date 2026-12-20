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

/// One member an unpacked working directory and this home disagree on, with both alternatives:
/// what Lince would write there and what another program left there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alternatives {
    /// The member's logical path.
    pub path: String,
    /// The three digests: as the directory's revision declared it, Lince's, and on disk now.
    pub diverged: write::Diverged,
    /// Lince's bytes; `None` where the revision being written drops the member.
    pub ours: Option<Vec<u8>>,
    /// The bytes on disk now; `None` where another program deleted the file.
    pub theirs: Option<Vec<u8>>,
    /// For a KiCad source changed by another program, the field-by-field review of the outside
    /// file against the original base (the revision the directory declared) and Lince's version
    /// ([`lince_ecad::kicad::edit::three_way`]). `None` where the member is no KiCad s-expression
    /// file, where a side is missing, or where the base is not kept in this home; then only the
    /// whole-file choice is offered.
    pub review: Option<lince_ecad::kicad::edit::Review>,
}

/// The KiCad s-expression sources a three-way review reads.
const REVIEWED: &[&str] = &[".kicad_sch", ".kicad_pcb", ".kicad_sym", ".kicad_mod", ".kicad_dru"];

/// The three-way review of one KiCad member: `base` as the directory's revision held it, `ours`
/// as Lince would write it, `theirs` as another program left it. `None` where it does not apply
/// or a side does not parse (the whole-file choice still stands).
fn three_way(
    path: &str,
    base: Option<&[u8]>,
    ours: Option<&[u8]>,
    theirs: Option<&[u8]>,
) -> Option<lince_ecad::kicad::edit::Review> {
    use lince_ecad::kicad::sexpr::Source;
    if !REVIEWED.iter().any(|ext| path.ends_with(ext)) {
        return None;
    }
    let base = Source::parse(path, base?).ok()?;
    let ours = Source::parse(path, ours?).ok()?;
    let theirs = Source::parse(path, theirs?).ok()?;
    Some(lince_ecad::kicad::edit::three_way(&base, &ours, &theirs))
}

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
    #[serde(default)]
    basis: Option<String>,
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
    /// Evidence whose role cannot be inferred from a filename, including
    /// observations made after the last export.
    #[serde(default)]
    observations: BTreeMap<String,String>,
    /// Roles chosen explicitly for source files whose default role differs.
    #[serde(default)]
    roles: BTreeMap<String, (String, Role)>,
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
                Some(saved) if saved.role == Role::Evidence => {
                    if saved.bytes != bytes {
                        return Err(Error::Refused(format!("Recorded observation {path} changed in the journal.")));
                    }
                    Role::Evidence
                }
                _ if state.observations.contains_key(&path) => {
                    if super::sha256_hex(&bytes) != state.observations[&path] {
                        return Err(Error::Refused(format!("Recovered observation {path} disagrees with its original digest.")));
                    }
                    Role::Evidence
                }
                _ => match state.roles.get(&path) {
                    Some((digest, role @ (Role::Source | Role::Reference)))
                        if digest == &super::sha256_hex(&bytes) => *role,
                    _ => session.journal_role(&path),
                },
            };
            session.put_staged(&path, Staged::new(bytes, role));
        }
        for (path, member) in &session.exported_members {
            if member.role == Role::Evidence && !session.staged.contains_key(path) {
                return Err(Error::Refused(format!("Recorded observation {path} is missing from the journal.")));
            }
        }
        session.check_observations()?;
        // A cache comes back only when every input it names is staged with the digest it had
        // at the save; one made from another cache waits for that one, so the order is the
        // dependency order, found by repeating until nothing more comes back.
        let mut waiting: Vec<(String, Staged)> = session
            .exported_members
            .iter()
            .filter(|(path, member)| member.role == Role::Derived && !session.staged.contains_key(*path))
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
        let mut dropped: Vec<String> = waiting.into_iter().map(|(path, _)| path).collect();
        for path in session.stale_derivations().into_keys() {
            session.drop_staged(&path);
            dropped.push(path);
        }
        dropped.sort();
        dropped.dedup();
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

    /// A conflict includes a new role, producer or input list under an old label.
    pub(super) fn different_member(&self, other: &super::Inventory) -> Option<String> {
        let saved = self.saved.get(&other.revision.0)?;
        if saved.entry != other.entry {
            return Some("primary design".into());
        }
        let mut files: BTreeMap<_, _> = other.files.iter().map(|f|(f.path.as_str(),f)).collect();
        for ours in &saved.members {
            let Some(theirs) = files.remove(ours.path.as_str()) else {return Some(ours.path.clone())};
            if ours.sha256 != theirs.digest || ours.role != theirs.role
                || ours.producer != theirs.producer || ours.inputs != theirs.inputs {
                return Some(ours.path.clone());
            }
        }
        files.first_key_value().map(|(p,_)|p.to_string())
    }

    /// Latest saved revision for each generated member that's no longer current.
    /// This is a link to a separate immutable revision, never a claim about this one.
    pub fn earlier_derivations(&self) -> BTreeMap<String,RevisionId> {
        let stale = self.stale_derivations();
        let mut earlier = BTreeMap::new();
        for revision in self.history.iter().rev() {
            let Some(snapshot) = self.saved.get(&revision.0) else { continue };
            for file in snapshot.members.iter().filter(|f| f.role == Role::Derived) {
                if stale.contains_key(&file.path) || self.staged.get(&file.path).is_none_or(|f|
                    f.role != Role::Derived || file.basis != f.basis
                ) {
                    earlier.entry(file.path.clone()).or_insert_with(||revision.clone());
                }
            }
        }
        earlier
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
        self.unpack_revision_keeping(revision, root, expect, &[])
    }

    /// Every member of `root` edited outside Lince that writing `revision` there would
    /// overwrite, each with both alternatives: Lince's bytes and the bytes on disk now.
    ///
    /// Writes nothing. An empty answer means [`Session::unpack_revision`] would write. A builder
    /// then keeps Lince's version ([`Session::unpack_revision_keeping`]) or takes the outside one
    /// into the draft ([`Session::take_theirs`]), member by member; nothing is merged unasked.
    pub fn unpack_conflicts(
        &self,
        revision: &RevisionId,
        root: &Path,
        expect: Expectation,
    ) -> Result<Vec<Alternatives>, Error> {
        let (snapshot, members) = self.unpack_snapshot(revision)?;
        let diverged = write::unpacked_divergence(&snapshot, root, &expect, self.limits)
            .map_err(|error| Error::Package(error.to_string()))?;
        // The original base: the revision the directory declares, when this home keeps it.
        let base = expect
            .revision
            .as_ref()
            .and_then(|held| self.saved_members(&RevisionId(held.clone())).ok())
            .unwrap_or_default();
        diverged
            .into_iter()
            .map(|diverged| {
                let path = diverged.path.as_str().to_owned();
                let theirs = match diverged.theirs {
                    Some(_) => Some(self.read_outside(root, &path)?),
                    None => None,
                };
                let ours = members.get(&path).map(|staged| staged.bytes.clone());
                let review = three_way(
                    &path,
                    base.get(&path).map(|staged| staged.bytes.as_slice()),
                    ours.as_deref(),
                    theirs.as_deref(),
                );
                Ok(Alternatives {
                    ours,
                    theirs,
                    path,
                    diverged,
                    review,
                })
            })
            .collect()
    }

    /// [`Session::unpack_revision`], writing Lince's bytes over the outside changes in `keep`,
    /// exactly as [`Session::unpack_conflicts`] showed them. A change that moved again since it
    /// was shown, or one not in `keep`, still refuses the whole write.
    pub fn unpack_revision_keeping(
        &self,
        revision: &RevisionId,
        root: &Path,
        expect: Expectation,
        keep: &[Alternatives],
    ) -> Result<(), Error> {
        let (snapshot, _) = self.unpack_snapshot(revision)?;
        let keep: Vec<write::Diverged> = keep.iter().map(|one| one.diverged.clone()).collect();
        write::write_unpacked_keeping(&snapshot, root, &expect, self.limits, &keep)
            .map_err(|error| Error::Package(error.to_string()))
    }

    /// Take the outside version of each chosen member into the draft, as one undoable edit.
    ///
    /// The bytes staged are exactly the ones shown, checked against the digest they were shown
    /// with. A member deleted outside Lince has no outside bytes to take and is refused by name:
    /// keep Lince's version, or remove the member in Lince.
    pub fn take_theirs(&mut self, chosen: &[Alternatives]) -> Result<super::Applied, Error> {
        let mut edits = Vec::with_capacity(chosen.len());
        for one in chosen {
            let (Some(bytes), Some(digest)) = (&one.theirs, &one.diverged.theirs) else {
                return Err(Error::Refused(format!(
                    "{} was deleted outside Lince, so there is no outside version to take; keep \
                     Lince's version or remove it in Lince",
                    one.path
                )));
            };
            if &super::sha256_hex(bytes) != digest {
                return Err(Error::Refused(format!(
                    "{}: the outside bytes are not the ones shown; read the conflicts again",
                    one.path
                )));
            }
            edits.push(super::Edit::Source {
                path: one.path.clone(),
                bytes: bytes.clone(),
            });
        }
        if edits.is_empty() {
            return Err(Error::Refused("no outside version was chosen".to_owned()));
        }
        let preview = self.preview(&super::Edit::Batch(edits))?;
        self.apply(preview)
    }

    /// The snapshot of one revision this home saved or opened, with its members.
    fn unpack_snapshot(
        &self,
        revision: &RevisionId,
    ) -> Result<(write::Snapshot, BTreeMap<String, Staged>), Error> {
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
        Ok((snapshot, members))
    }

    /// The bytes of one member as another program left them in `root`: never through a link,
    /// and bounded like any member.
    fn read_outside(&self, root: &Path, path: &str) -> Result<Vec<u8>, Error> {
        let at = path.split('/').fold(root.to_path_buf(), |at, part| at.join(part));
        if std::fs::symlink_metadata(&at)?.is_symlink() {
            return Err(Error::Refused(format!(
                "{path} is a link in the working directory, which is never followed"
            )));
        }
        let limit = self.limits.max_member_bytes;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(
            &mut std::io::Read::take(std::fs::File::open(&at)?, limit.saturating_add(1)),
            &mut bytes,
        )?;
        if bytes.len() as u64 > limit {
            return Err(Error::Refused(format!(
                "{path} is larger than one package member may be ({limit} bytes)"
            )));
        }
        Ok(bytes)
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
                basis: None,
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
        super::derivation::restore(&mut out)?;
        for file in &saved.members {
            if file.basis != out[&file.path].basis {
                return Err(damaged(&file.path, "do not match the saved input graph".into()));
            }
        }
        if revision.0.starts_with("rev1-")
            && &super::revision_of(&self.project, &saved.entry, &out) != revision {
            return Err(damaged("manifest.json", "do not match the saved revision".into()));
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
                basis: staged.basis.clone(),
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
        self.persist_state(None)
    }

    fn journal_role(&self, path: &str) -> Role {
        match self.exported_members.get(path).map(|m| m.role) {
            Some(role @ (Role::Source | Role::Reference)) => role,
            _ => match self.registry.role_of(path) {
                Role::Derived => Role::Source,
                role => role,
            },
        }
    }

    pub(super) fn write_role_intent(&self, path: &str, next: Option<&Staged>) -> Result<(), Error> {
        let default = self.journal_role(path);
        let needs_role = |m: &Staged| m.role != Role::Derived && (m.role == Role::Evidence || m.role != default);
        if next.is_some_and(needs_role) || self.staged.get(path).is_some_and(needs_role) {
            self.persist_state(Some((path, next)))?;
        }
        Ok(())
    }

    fn persist_state(&self, intent: Option<(&str, Option<&Staged>)>) -> Result<(), Error> {
        let mut observations: BTreeMap<String,String> = self.staged.iter()
            .filter(|(_,m)|m.role==Role::Evidence)
            .map(|(p,m)|(p.clone(),m.digest.clone())).collect();
        let mut roles: BTreeMap<String, (String, Role)> = self.staged.iter()
            .filter(|(p, m)| matches!(m.role, Role::Source | Role::Reference) && m.role != self.journal_role(p))
            .map(|(p, m)| (p.clone(), (m.digest.clone(), m.role))).collect();
        if let Some((path, next)) = intent {
            roles.remove(path);
            if let Some(m) = next {
                if m.role == Role::Evidence {
                    observations.insert(path.to_owned(),m.digest.clone());
                } else if m.role != self.journal_role(path) {
                    roles.insert(path.to_owned(), (m.digest.clone(), m.role));
                }
            }
        }
        let state = State {
            observations,
            roles,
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
