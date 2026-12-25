use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;

use lince_ailuros_package::Limits;
use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::write::{self, Expectation};
use lince_journal::model::sources::SourceRoot;
use lince_journal::model::store::ModelStore;
use serde::{Deserialize, Serialize};

use super::{Opened, Receipt, Session, Staged, default_capabilities};
use crate::{Error, ProjectId, RevisionId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alternatives {
    pub path: String,
    pub diverged: write::Diverged,
    pub ours: Option<Vec<u8>>,
    pub theirs: Option<Vec<u8>>,
    pub review: Option<lince_ecad::kicad::edit::Review>,
}

const REVIEWED: &[&str] = &[".kicad_sch", ".kicad_pcb", ".kicad_sym", ".kicad_mod", ".kicad_dru"];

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

pub const STATE: &str = "draft.json";
pub const SCHEMA: &str = "ailuros.draft/1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingSave {
    pub project: String,
    pub revision: String,
    pub sha256: Option<String>,
}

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
    blob: String,
}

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
    #[serde(default)]
    observations: BTreeMap<String,String>,
    #[serde(default)]
    roles: BTreeMap<String, (String, Role)>,
    #[serde(default)]
    origin: Option<Origin>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Origin {
    project: String,
    revision: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub journal: u64,
    pub exported: Option<RevisionId>,
    pub exported_at: Option<u64>,
    pub unsaved: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recovered {
    pub opened: Opened,
    pub notices: Vec<String>,
    pub dropped: Vec<String>,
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

    pub fn head(&self) -> Head {
        Head {
            journal: self.store.seen(),
            exported: self.exported.clone(),
            exported_at: self.exported_at,
            unsaved: self.unsaved(),
        }
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn pending_save(&self) -> Option<&PendingSave> {
        self.pending_save.as_ref()
    }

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

    pub fn saved_revisions(&self) -> Vec<RevisionId> {
        self.history
            .iter()
            .filter(|revision| self.saved.contains_key(&revision.0))
            .cloned()
            .collect()
    }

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

    pub fn unpack_revision(
        &self,
        revision: &RevisionId,
        root: &Path,
        expect: Expectation,
    ) -> Result<(), Error> {
        self.unpack_revision_keeping(revision, root, expect, &[])
    }

    pub fn unpack_conflicts(
        &self,
        revision: &RevisionId,
        root: &Path,
        expect: Expectation,
    ) -> Result<Vec<Alternatives>, Error> {
        let (snapshot, members) = self.unpack_snapshot(revision)?;
        let diverged = write::unpacked_divergence(&snapshot, root, &expect, self.limits)
            .map_err(|error| Error::Package(error.to_string()))?;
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

    pub(super) fn record_saved(
        &mut self,
        revision: &RevisionId,
        members: &BTreeMap<String, Staged>,
        journaled: &SourceRoot,
    ) -> Result<(), Error> {
        let mut pending = members
            .iter()
            .filter(|(path, _)| !journaled.contains_key(path.as_str()))
            .map(|(_, staged)| staged.bytes.as_slice())
            .peekable();
        let mut written = if pending.peek().is_some() {
            self.store.put_blobs(pending)?
        } else {
            Vec::new()
        }
        .into_iter();
        let mut kept = Vec::with_capacity(members.len());
        for (path, staged) in members {
            let blob = journaled
                .get(path.as_str())
                .copied()
                .or_else(|| written.next())
                .ok_or_else(|| Error::Refused(format!("Missing saved bytes for {path}")))?;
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

    pub(super) fn begin_save(&mut self, revision: &RevisionId) -> Result<(), Error> {
        self.pending_save = Some(PendingSave {
            project: self.project.0.clone(),
            revision: revision.0.clone(),
            sha256: None,
        });
        self.write_state()
    }

    pub(super) fn wrote_save(&mut self, receipt: &Receipt) -> Result<(), Error> {
        self.pending_save = Some(PendingSave {
            project: receipt.project.clone(),
            revision: receipt.revision.clone(),
            sha256: Some(receipt.sha256.clone()),
        });
        self.write_state()
    }

    pub(super) fn adopted_save(
        &mut self,
        revision: &RevisionId,
        members: &BTreeMap<String, Staged>,
    ) -> Result<(), Error> {
        self.record_saved(revision, members, &SourceRoot::new())?;
        self.pending_save = None;
        self.write_state()
    }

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
        if let Ok(directory) = std::fs::File::open(&self.home) {
            let _ = directory.sync_all();
        }
        Ok(())
    }
}
