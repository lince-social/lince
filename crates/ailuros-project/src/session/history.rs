//! Earlier revisions, forks and what a selection survives.
//!
//! **One archive, one snapshot.** A `.ailuros` file carries exactly one accepted revision, so an
//! earlier revision is not inside the one that is open. [`Session::at`] serves the revisions this
//! session still holds in memory — the one it last exported and the one it is working on — and
//! says so plainly for any other, because the honest answer is *export that snapshot explicitly*
//! rather than a reconstruction nobody verified.
//!
//! **A read-only revision starts nothing.** [`ReadOnly`] exposes resolution and checks over the
//! bytes of an earlier revision and has no `apply`: a historical revision can be inspected, framed
//! and compared, and a builder who wants to change it starts a new revision from it.
//!
//! **A fork copies no authority.** [`Session::fork`] gives the design a new project identity and
//! records which revision it came from. It copies no physical unit, no installation and no grant:
//! cloning a design creates no physical stock, and two pods that share a design keep separate wear
//! and calibration histories.
//!
//! **A selection survives a reopen when its object does.** [`Session::restore_selection`] returns
//! what still resolves and what is lost. A lost reference is reported, never replaced by something
//! that merely looks like it: a recreated label cannot inherit the old model.

use std::collections::BTreeMap;

use super::{Session, Staged};
use crate::check::{Finding, Report, Severity};
use crate::objects::{ObjectKey, ObjectRef, Quantity, Resolved};
use crate::sources::{Registry, Support};
use crate::{Error, ProjectId, RevisionId};

/// Findings a read-only revision reports about its own bytes.
const SOURCE_VALID_PASSED: &str = "sources.valid.passed";
const SOURCE_VALID_FAILED: &str = "sources.valid.failed";
const SOURCE_FAMILIAR_INCONCLUSIVE: &str = "sources.familiar.inconclusive";
const SOURCE_WRITABLE_BLOCKED: &str = "sources.writable.blocked";

/// An earlier local revision, opened read-only.
///
/// It answers what its bytes say and nothing else: there is no `apply`, no job may be dispatched
/// against it, and opening it starts nothing.
pub struct ReadOnly {
    project: ProjectId,
    revision: RevisionId,
    entry: String,
    staged: BTreeMap<String, Staged>,
    registry: Registry,
}

impl ReadOnly {
    /// The project this revision belongs to.
    pub fn project(&self) -> &ProjectId {
        &self.project
    }

    /// The revision itself.
    pub fn revision(&self) -> &RevisionId {
        &self.revision
    }

    /// The primary design of this revision.
    pub fn entry(&self) -> &str {
        &self.entry
    }

    /// The sources this revision carries, by package-relative path.
    pub fn sources(&self) -> &BTreeMap<String, Staged> {
        &self.staged
    }

    /// One source's exact bytes, as this revision recorded them.
    pub fn bytes_of(&self, path: &str) -> Option<&[u8]> {
        self.staged.get(path).map(|staged| staged.bytes.as_slice())
    }

    /// Resolve a reference against this revision's bytes.
    pub fn resolve(&self, object: &ObjectRef) -> Result<Resolved, Error> {
        if object.project != self.project {
            return Err(Error::Unresolved(object.clone()));
        }
        if matches!(&object.key, ObjectKey::SheetPin { .. }) {
            return super::terminals::resolve(&self.staged, object, Some(self.revision.clone()));
        }
        if let ObjectKey::Source { path } = &object.key {
            let staged = self
                .staged
                .get(path)
                .ok_or_else(|| Error::Unresolved(object.clone()))?;
            return Ok(Resolved {
                object: object.clone(),
                revision: Some(self.revision.clone()),
                kind: object.key.kind(),
                value: Some(Quantity::displayed(
                    staged.bytes.len() as f64,
                    "B",
                    &format!("{} bytes", staged.bytes.len()),
                )),
                links: Vec::new(),
            });
        }
        let path =
            path_of(&self.staged, &object.key).ok_or_else(|| Error::Unresolved(object.clone()))?;
        let staged = self
            .staged
            .get(&path)
            .ok_or_else(|| Error::Unresolved(object.clone()))?;
        let handler = self
            .registry
            .handler(&path)
            .ok_or_else(|| Error::Unsupported {
                what: path.clone(),
                reason: "this source belongs to no known family, so it is kept intact and \
                         read-only"
                    .to_owned(),
            })?;
        let mut resolved = handler.resolve(&self.project, &staged.bytes, &object.key)?;
        resolved.revision = Some(self.revision.clone());
        Ok(resolved)
    }

    /// The checks that apply to this revision's own bytes.
    ///
    /// A historical revision reports what its sources say. It reports nothing about jobs, because
    /// no job may run against it: prior evidence stays under its original revision and is not
    /// recomputed here.
    pub fn check(&self, scope: Option<&ObjectRef>) -> Result<Report, Error> {
        let prefix = scope.map(|object| crate::objects::directory(object.discipline));
        let mut read = BTreeMap::new();
        let mut findings = Vec::new();
        let mut inspection = crate::sources::Inspection::default();
        for (path, staged) in &self.staged {
            if let Some(prefix) = prefix
                && !path.starts_with(prefix)
            {
                continue;
            }
            read.insert(path.clone(), staged.digest.clone());
            let objects = ObjectRef::source(&self.project, path)
                .ok()
                .into_iter()
                .collect::<Vec<_>>();
            let Some(handler) = self.registry.handler(path) else {
                findings.push(Finding::plain(
                    SOURCE_FAMILIAR_INCONCLUSIVE,
                    Severity::Note,
                    objects,
                    &format!("{path} belongs to no known source family and is preserved as it is"),
                ));
                continue;
            };
            let (valid, support) = inspection.check(handler, path, &staged.bytes);
            match valid {
                Ok(()) => findings.push(Finding::plain(
                    SOURCE_VALID_PASSED,
                    Severity::Note,
                    objects.clone(),
                    &format!("{path} reads as a valid {}", handler.family().id),
                )),
                Err(error) => findings.push(Finding::plain(
                    SOURCE_VALID_FAILED,
                    Severity::Error,
                    objects.clone(),
                    &format!("{path} is not a valid {}: {error}", handler.family().id),
                )),
            }
            if let Support::ReadOnly { reason } = support {
                findings.push(Finding::plain(
                    SOURCE_WRITABLE_BLOCKED,
                    Severity::Warning,
                    objects,
                    &format!("{path} is read-only: {reason}"),
                ));
            }
        }
        Ok(Report::new(read, findings))
    }
}

impl std::fmt::Debug for ReadOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadOnly")
            .field("project", &self.project)
            .field("revision", &self.revision)
            .field("sources", &self.staged.len())
            .finish()
    }
}

impl Session {
    /// The local revisions this session knows, oldest first.
    pub fn history(&self) -> Vec<RevisionId> {
        self.history.clone()
    }

    /// Open an earlier local revision read-only.
    ///
    /// An archive carries one snapshot, so only the revisions this session still holds can be
    /// opened here: the one it last exported, and the one it is working on. Any other revision is
    /// reported unavailable with the remedy — export that snapshot explicitly — rather than
    /// reconstructed from something that does not contain it.
    pub fn at(&self, revision: &RevisionId) -> Result<ReadOnly, Error> {
        let working = super::revision_of(&self.project, &self.entry, &self.staged);
        let members = if Some(revision) == self.exported.as_ref() {
            &self.exported_members
        } else if revision == &working {
            &self.staged
        } else if self.history.contains(revision) {
            return Err(Error::Unavailable {
                capability: "history.local-revision",
                reason: if self.saved.contains_key(&revision.0) {
                    format!(
                        "{revision} is an earlier snapshot of this project and is not inside the \
                         one that is open; an archive carries one snapshot, so export it \
                         explicitly (Export revision) and open that file to read it"
                    )
                } else {
                    format!(
                        "{revision} is an earlier snapshot of this project and is not inside the \
                         one that is open; an archive carries one snapshot, so export it \
                         explicitly to read it"
                    )
                },
            });
        } else {
            return Err(Error::Refused(format!(
                "{revision} is not a revision of {}",
                self.project
            )));
        };
        Ok(ReadOnly {
            project: self.project.clone(),
            revision: revision.clone(),
            entry: self.entry.clone(),
            staged: members.clone(),
            registry: Registry::standard(),
        })
    }

    /// A new project identity linked to the source revision.
    ///
    /// Copies the design and the evidence that supports it. Copies no physical unit, no
    /// installation interval and no authority: a fork creates no physical stock, and its
    /// [`Session::origin`] records exactly which revision it came from.
    ///
    /// The fork lives in a scratch home it owns and removes when it drops; [`Session::fork_in`]
    /// keeps it in a home of the caller's choosing.
    pub fn fork(&self, name: &str) -> Result<Session, Error> {
        let mut fork = self.fork_in(&super::scratch_home(name)?, name)?;
        fork.owns_home = true;
        Ok(fork)
    }

    /// [`Session::fork`], kept in `home`: a persistent draft home this session does not remove.
    ///
    /// Its `draft.json` names the source project and revision, so [`Session::recover_in`] brings
    /// the fork back with its link to where it came from.
    pub fn fork_in(&self, home: &std::path::Path, name: &str) -> Result<Session, Error> {
        if name.trim().is_empty() {
            return Err(Error::Refused("a fork needs a name".to_owned()));
        }
        if name == self.project.0 {
            return Err(Error::Refused(format!(
                "a fork needs a new identity; {name} is this project"
            )));
        }
        let origin_revision = self
            .exported
            .clone()
            .unwrap_or_else(|| super::revision_of(&self.project, &self.entry, &self.staged));
        // The design travels; its physical units do not: no installation, no earlier interval and
        // no wear reading is copied, and the fork's scene source says exactly that. A newer scene
        // this build only preserves is copied as it is, and nothing of it was read.
        let design = crate::scene::without_units(self.store.document());
        let scene = match self.staged.get(crate::scene::PATH) {
            Some(staged) if self.registry.support(crate::scene::PATH, &staged.bytes).writable() => {
                Some(crate::scene::write(&design)?)
            }
            _ => None,
        };
        let mut fork = Session::empty(
            ProjectId(name.to_owned()),
            name,
            home,
            self.limits,
            design,
        )?;
        // Drop physical records and any generated sheet or release that cites one,
        // including indirect dependants. The fork cannot claim the original lots.
        let mut excluded = std::collections::BTreeSet::from([
            crate::service::PATH.to_owned(),
            crate::stock::PATH.to_owned(),
        ]);
        loop {
            let count = excluded.len();
            for (path, staged) in &self.staged {
                if staged.inputs.iter().any(|p| excluded.contains(p)) {
                    excluded.insert(path.clone());
                }
            }
            if excluded.len() == count { break }
        }
        for (path, staged) in &self.staged {
            if excluded.contains(path) {
                continue;
            }
            fork.put_staged(path, staged.clone());
        }
        if let Some(bytes) = scene {
            let role = fork.registry.role_of(crate::scene::PATH);
            fork.put_staged(crate::scene::PATH, Staged::new(bytes, role));
        }
        fork.entry = self.entry.clone();
        fork.origin = Some((self.project.clone(), origin_revision));
        // The fork's journal starts from the design and exactly the sources it was given.
        fork.journal_staged("fork")?;
        fork.write_state()?;
        fork.review = fork.rebuild_review();
        fork.capabilities = self.capabilities.clone();
        Ok(fork)
    }

    /// The project and revision this session was forked from, if it was.
    pub fn origin(&self) -> Option<&(ProjectId, RevisionId)> {
        self.origin.as_ref()
    }
}

/// Partition a previous selection into what still resolves and what is lost.
///
/// A lost reference is returned as it was, so a view can say *this is gone* instead of quietly
/// selecting something else. Nothing is substituted: a label that happens to match is not the same
/// part.
pub fn restore_from(session: &Session, previous: &[ObjectRef]) -> (Vec<ObjectRef>, Vec<ObjectRef>) {
    let mut resolved = Vec::new();
    let mut lost = Vec::new();
    for object in previous {
        match session.resolve(object) {
            Ok(_) => resolved.push(object.clone()),
            Err(_) => lost.push(object.clone()),
        }
    }
    (resolved, lost)
}

/// The member path that owns one key, over a given member set.
fn path_of(staged: &BTreeMap<String, Staged>, key: &ObjectKey) -> Option<String> {
    let first = |prefix: &str, suffix: &str| -> Option<String> {
        staged
            .keys()
            .find(|path| path.starts_with(prefix) && crate::sources::matches_name(path, suffix))
            .cloned()
    };
    match key {
        ObjectKey::Source { path } => Some(path.clone()),
        ObjectKey::SheetPin { .. } => super::sheet_member(staged, key),
        ObjectKey::BoardPad { board, .. } => Some(board.clone()),
        ObjectKey::Contact { .. } => first("bench/", "contacts.csv"),
        ObjectKey::Conductor { .. } => first("bench/", "layout.json"),
        ObjectKey::Copper { board, .. } => Some(board.clone()),
        ObjectKey::Port { .. } => staged
            .get_key_value(crate::sources::MODEL_SELECTIONS_PATH)
            .map(|(path, _)| path.clone())
            .or_else(|| first("assembly/", "bindings.json")),
        ObjectKey::Experiment { .. } | ObjectKey::Result { .. } => first("experiments/", ".json"),
        ObjectKey::Dependency { .. } => first("requirements/", "dependencies.json"),
        ObjectKey::Criterion { .. } => first("requirements/", "requirements.json"),
        // The design revisions, placements and physical units of a revision live in its scene.
        ObjectKey::Unit { .. } | ObjectKey::Definition(_) | ObjectKey::Placement(_) => {
            first("assembly/", "scene.json")
        }
    }
}
