//! What reads what: object fields and sources to results, results to other results, results to
//! deliveries (Ailuros Authoring).
//!
//! **The graph.** Every tracked target — a result, a check, a delivery — reads three kinds of
//! input: whole source files at a digest, object fields at the digest of their value (a scene
//! record exactly; an object inside a source file no finer than its file), and other tracked
//! targets whose results it consumes ([`Session::track_consumer`],
//! [`Session::track_delivery`]). A cycle is refused when it would be made.
//!
//! **Invalidation is transitive.** A changed file or field makes stale every target that read it,
//! then every target that consumes one of those, and so on to the deliveries
//! ([`Session::stale_after`], [`Session::refresh`], [`Session::stale_results`]). A target whose
//! inputs did not change keeps its verdict and its evidence.
//!
//! **Reuse needs matching inputs.** [`Session::run_or_reuse`] returns the current result instead
//! of running again only when it was made by the same kind of job, from the same files at the same
//! digests, with the same settings, and everything it read still holds. The grant is checked
//! first, even when the result is reused.
//!
//! **Evidence keeps its revision.** Every landed result, current or superseded, keeps what it read
//! and the revision, draft generation and journal source root it ran at ([`Evidence`]). A result
//! that arrives late lands beside the newer one and never replaces it; [`Session::inspect_result`] shows
//! it against its own inputs — the exact bytes the journal kept for them — and says what moved
//! since.

use std::collections::{BTreeMap, BTreeSet};

use lince_scene::doc::{DocOp, Document, apply_all};

use super::{Session, Staged, experiment_of};
use crate::jobs::{self, JobKind, Jobs, Running};
use crate::objects::{Discipline, ObjectKey, ObjectRef};
use crate::{Error, Generation, RevisionId};

/// The digest of a field that no longer resolves: never equal to a resolved one.
const UNRESOLVED: &str = "unresolved";

/// What a tracked target reads, besides nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reads {
    /// Whole source files, by package path, read at the digest staged now.
    pub sources: Vec<String>,
    /// Object fields, read at the value they resolve to now. A result is consumed through
    /// `results`, never read as a field.
    pub fields: Vec<ObjectRef>,
    /// Tracked targets whose results this one consumes.
    pub results: Vec<ObjectRef>,
}

/// What one run read, and where it ran: kept with its result for as long as the session lives.
#[derive(Clone, Debug, PartialEq)]
pub struct Evidence {
    /// The target the result answers for.
    pub target: ObjectRef,
    /// The kind of job that made it.
    pub kind: JobKind,
    /// The frozen read set: source path -> digest.
    pub read: BTreeMap<String, String>,
    /// Producer and upstream identity for each generated input.
    pub derived: BTreeMap<String,String>,
    /// The object fields it read: object -> digest of the resolved value.
    pub fields: BTreeMap<ObjectRef, String>,
    /// The targets whose results it consumed.
    pub consumes: BTreeSet<ObjectRef>,
    /// The settings it ran with.
    pub settings: serde_json::Value,
    /// The saved revision the draft was based on when it ran.
    pub revision: Option<RevisionId>,
    /// The draft generation it ran at.
    pub generation: Generation,
    /// The journal's source root when it ran: the exact bytes of every source it could read.
    pub sources: Option<[u8; 32]>,
}

/// One result shown against its own inputs.
#[derive(Clone, Debug, PartialEq)]
pub struct Inspection {
    /// The result inspected.
    pub result: ObjectRef,
    /// What it read and where it ran.
    pub evidence: Evidence,
    /// Whether it is its target's current result.
    pub current: bool,
    /// The target's current result, when it is another one.
    pub newer: Option<ObjectRef>,
    /// The files it read whose digest differs now, or that are gone.
    pub moved: Vec<String>,
    /// The fields it read whose value differs now.
    pub changed_fields: Vec<ObjectRef>,
    /// The results it consumed that are stale now.
    pub stale_inputs: Vec<ObjectRef>,
    /// The exact bytes of every file it read, from the journal's source root of its run.
    pub inputs: BTreeMap<String, Vec<u8>>,
    /// The files it read whose exact bytes the journal does not hold: derived caches, rebuilt
    /// from their own inputs, or a run made before any source was journaled.
    pub missing: Vec<String>,
}

/// What [`Session::run_or_reuse`] did.
#[derive(Clone, Debug, PartialEq)]
pub enum Started {
    /// Dispatched: the reply lands through [`Session::deliver`].
    Running(Running),
    /// Not run: this current result was made from exactly these inputs, and they still hold.
    Reused(ObjectRef),
}

/// What [`Session::run_local`] did.
#[derive(Clone, Debug, PartialEq)]
pub enum Local {
    /// Not solved: this current result was made from exactly these inputs, and they still hold.
    Reused(ObjectRef),
    /// Solved here and landed through the ledger, exactly as a worker's reply lands.
    Landed(jobs::Landed),
}

/// The dispatcher of a run this session solves itself: it starts no process, only names the run.
///
/// Its ids count down from `u64::MAX`, skipping any in flight, so they stay apart from a worker
/// runner's ids, which count up.
struct Here(u64);

impl Jobs for Here {
    fn capabilities(&self) -> Vec<jobs::Capability> {
        Vec::new()
    }

    fn dispatch(&self, spec: &jobs::JobSpec) -> Result<Running, Error> {
        Ok(Running {
            id: self.0,
            kind: spec.kind,
            read_digest: spec.read_digest(),
        })
    }

    fn cancel(&self, _running: &Running) -> Result<(), Error> {
        Ok(())
    }
}

impl Session {
    /// Start a run this session solves itself, such as a native circuit solve.
    ///
    /// The same path as a worker's run: the grant is checked, a result made from exactly these
    /// inputs is reused, otherwise the evidence is captured and the ledger advanced, and the
    /// returned [`Started::Running`] lands through [`Session::deliver`] — current, or superseded
    /// when what it read moved meanwhile. [`Session::run_local`] is the one-call form.
    pub fn start_local(&mut self, spec: jobs::JobSpec) -> Result<Started, Error> {
        let in_flight = self.ledger.in_flight();
        let id = (0..=u64::MAX)
            .rev()
            .find(|id| !in_flight.contains(id) && !self.runs.contains_key(id))
            .ok_or_else(|| Error::Refused("no local run id is free".to_owned()))?;
        self.run_or_reuse(spec, &Here(id))
    }

    /// Solve `spec` here and land the result as a worker's result lands, so
    /// [`Session::run_or_reuse`], [`Session::inspect_result`] and [`Session::stale_after`] cover it.
    ///
    /// `solve` receives the exact bytes of every file `spec` reads, by path, and returns the
    /// outputs by name ([`jobs::JobSpec::expect`]); an error from it lands nothing and the last
    /// good result stays current. A read set that no longer matches the draft is refused before
    /// solving: the bytes handed to `solve` are always the bytes the evidence names.
    pub fn run_local(
        &mut self,
        spec: jobs::JobSpec,
        solve: impl FnOnce(&BTreeMap<String, Vec<u8>>) -> Result<BTreeMap<String, Vec<u8>>, Error>,
    ) -> Result<Local, Error> {
        let mut inputs = BTreeMap::new();
        for (path, digest) in &spec.read {
            match self.staged.get(path) {
                Some(staged) if &staged.digest == digest => {
                    inputs.insert(path.clone(), staged.bytes.clone());
                }
                Some(_) => {
                    return Err(Error::Refused(format!(
                        "{path} changed since this run's read set was taken; read it again"
                    )));
                }
                None => {
                    return Err(Error::Refused(format!("{path} is not staged")));
                }
            }
        }
        let running = match self.start_local(spec)? {
            Started::Reused(result) => return Ok(Local::Reused(result)),
            Started::Running(running) => running,
        };
        let outcome = match solve(&inputs) {
            Ok(outputs) => jobs::Outcome::Completed {
                outputs,
                diagnostics: Vec::new(),
                tool: None,
            },
            Err(error) => jobs::Outcome::Failed(error.to_string()),
        };
        self.deliver(jobs::Reply { running, outcome })
            .map(Local::Landed)
    }

    /// Track `target` as reading `reads`: files, object fields and other targets' results.
    ///
    /// Refused when a file is not staged, a field does not resolve, a field names a result, a
    /// consumed target is not tracked, or the edge would make a cycle.
    pub fn track_consumer(
        &mut self,
        target: &ObjectRef,
        experiment: &str,
        reads: &Reads,
    ) -> Result<(), Error> {
        self.track_reads(target, experiment, reads, false)
    }

    /// Track `delivery` — a handoff, an export, a release — as consuming `reads`. A delivery is
    /// made stale by any input it reads, directly or through the results it consumes.
    pub fn track_delivery(&mut self, delivery: &ObjectRef, reads: &Reads) -> Result<(), Error> {
        let label = delivery.to_string();
        self.track_reads(delivery, &label, reads, true)
    }

    /// The tracked deliveries, in reference order.
    pub fn deliveries(&self) -> Vec<ObjectRef> {
        self.tracked
            .iter()
            .filter(|(_, tracked)| tracked.delivery)
            .map(|(target, _)| target.clone())
            .collect()
    }

    /// The targets that consume `target`'s results directly, in reference order.
    pub fn consumers(&self, target: &ObjectRef) -> Vec<ObjectRef> {
        self.tracked
            .iter()
            .filter(|(_, tracked)| tracked.consumes.contains(target))
            .map(|(consumer, _)| consumer.clone())
            .collect()
    }

    /// Every tracked target that is stale against the sources staged now, transitively.
    pub fn stale_results(&self) -> Vec<ObjectRef> {
        self.stale_in(&self.staged)
    }

    /// What one landed result read and where it ran.
    pub fn evidence(&self, result: &ObjectRef) -> Option<&Evidence> {
        self.evidence.get(result)
    }

    /// Every result kept for `target`: the superseded ones first, oldest first, then the current
    /// one. Each keeps the revision it ran at.
    pub fn results_of(&self, target: &ObjectRef) -> Vec<(ObjectRef, Evidence)> {
        self.ledger
            .superseded(target)
            .into_iter()
            .chain(self.ledger.current(target))
            .filter_map(|result| {
                self.evidence
                    .get(result)
                    .map(|evidence| (result.clone(), evidence.clone()))
            })
            .collect()
    }

    /// The current result of `spec`'s target, when it was made from exactly `spec`'s inputs —
    /// kind, files and digests, settings — and everything it read still holds.
    pub fn reusable(&self, spec: &jobs::JobSpec) -> Option<ObjectRef> {
        let target = self.experiment_target(&experiment_of(spec)).ok()?;
        let result = self.ledger.current(&target)?;
        let evidence = self.evidence.get(result)?;
        (evidence.kind == spec.kind
            && evidence.read == spec.read
            && evidence.settings == spec.settings
            && self.evidence_is_current(evidence))
        .then(|| result.clone())
    }

    /// [`Session::run`], unless [`Session::reusable`] finds a result made from exactly these
    /// inputs. The capability is checked first either way: a revoked grant reuses nothing.
    pub fn run_or_reuse(
        &mut self,
        spec: jobs::JobSpec,
        runner: &dyn Jobs,
    ) -> Result<Started, Error> {
        let spec = self.with_provider(spec, runner)?;
        let plan = self.plan(&spec)?;
        if !plan.unavailable.is_empty() {
            return Err(Error::Unavailable {
                capability: spec.kind.id(),
                reason: plan.unavailable.join("; "),
            });
        }
        match self.reusable(&spec) {
            Some(result) => Ok(Started::Reused(result)),
            None => self.run(spec, runner).map(Started::Running),
        }
    }

    /// `result` against its own inputs: what it read, the exact bytes of those files as the
    /// journal kept them when it ran, what moved since and the newer result, if any.
    pub fn inspect_result(&self, result: &ObjectRef) -> Result<Inspection, Error> {
        let evidence = self
            .evidence
            .get(result)
            .cloned()
            .ok_or_else(|| Error::Unresolved(result.clone()))?;
        let now = self.ledger.current(&evidence.target);
        // A ledger head may still name the last successful run while
        // externally staged files or their producing recipes have changed.
        let current = now == Some(result) && self.evidence_is_current(&evidence);
        let newer = now.filter(|now| *now != result).cloned();
        let moved = evidence
            .read
            .iter()
            .filter(|(path, digest)| {
                self.staged.get(*path).map(|staged| &staged.digest) != Some(*digest)
            })
            .map(|(path, _)| path.clone())
            .collect();
        let changed_fields = evidence
            .fields
            .iter()
            .filter(|(object, digest)| self.field_digest_now(object) != **digest)
            .map(|(object, _)| object.clone())
            .collect();
        let stale: BTreeSet<ObjectRef> = self.stale_results().into_iter().collect();
        let stale_inputs = evidence
            .consumes
            .iter()
            .filter(|consumed| stale.contains(*consumed))
            .cloned()
            .collect();
        let files = self.store.files_of(evidence.sources.as_ref())?;
        let mut inputs = BTreeMap::new();
        let mut missing = Vec::new();
        for (path, digest) in &evidence.read {
            match files.get(path.as_str()) {
                Some(blob) => {
                    let bytes = self.store.blob(blob)?;
                    // The journal names blobs by BLAKE3 and the read set by SHA-256: the bytes
                    // are given only when they are the ones the run read.
                    if super::sha256_hex(&bytes) == *digest {
                        inputs.insert(path.clone(), bytes);
                    } else {
                        missing.push(path.clone());
                    }
                }
                None => missing.push(path.clone()),
            }
        }
        Ok(Inspection {
            result: result.clone(),
            evidence,
            current,
            newer,
            moved,
            changed_fields,
            stale_inputs,
            inputs,
            missing,
        })
    }

    /// Every tracked result and delivery that a change to any of `paths` would make stale,
    /// transitively, named before the change is adopted (Behavior, "An update to a shared family
    /// must list every affected placement and verdict before adoption"). Nothing is staged.
    pub fn affected_by(&self, paths: &[String]) -> Vec<ObjectRef> {
        let touched: BTreeMap<String, Staged> = paths
            .iter()
            .filter_map(|path| Some((path.clone(), self.staged.get(path)?.clone())))
            .collect();
        self.stale_after(&touched, &[])
    }

    /// The results a change to `bytes` and `ops` makes stale, transitively: every target that
    /// read a restaged file or a field whose value the change moves, then their consumers.
    pub(super) fn stale_after(
        &self,
        bytes: &BTreeMap<String, Staged>,
        ops: &[DocOp],
    ) -> Vec<ObjectRef> {
        self.stale_after_retiring(bytes, ops, &[])
    }

    pub(super) fn stale_after_retiring(
        &self,
        bytes: &BTreeMap<String, Staged>,
        ops: &[DocOp],
        retired: &[String],
    ) -> Vec<ObjectRef> {
        let after: Document;
        let doc = if ops.is_empty() {
            self.store.document()
        } else {
            let mut changed = self.store.document().clone();
            // A batch that does not apply is refused at apply; here it moves what it can.
            let _ = apply_all(&mut changed, ops);
            after = changed;
            &after
        };
        let direct = self
            .tracked
            .iter()
            .filter(|(_, tracked)| {
                tracked.read.keys().any(|path| bytes.contains_key(path) || retired.contains(path))
                    || tracked.fields.iter().any(|(object, digest)| {
                        if !retired.is_empty() {
                            let removed = match &object.key {
                                ObjectKey::Source { path } => retired.contains(path),
                                key => self.path_of(key).is_some_and(|p| retired.contains(&p)),
                            };
                            if removed {
                                return true;
                            }
                        }
                        self.field_affected(object, bytes, ops)
                            && self.field_digest(object, bytes, doc) != *digest
                    })
            })
            .map(|(target, _)| target.clone())
            .collect();
        self.consumers_of(direct)
    }

    /// Every tracked target stale against `members`, transitively.
    pub(super) fn stale_in(&self, members: &BTreeMap<String, Staged>) -> Vec<ObjectRef> {
        let doc = self.store.document();
        let mut direct: BTreeSet<_> = self
            .tracked
            .iter()
            .filter(|(_, tracked)| {
                tracked.read.iter().any(|(path, digest)| {
                    members.get(path).map(|staged| &staged.digest) != Some(digest)
                }) || tracked
                    .fields
                    .iter()
                    .any(|(object, digest)| self.field_digest(object, members, doc) != *digest)
            })
            .map(|(target, _)| target.clone())
            .collect();
        direct.extend(self.stale_targets(members));
        self.consumers_of(direct)
    }

    /// The tracked targets one of whose fields resolves to another value now.
    pub(super) fn fields_moved(&self) -> BTreeSet<ObjectRef> {
        self.tracked
            .iter()
            .filter(|(_, tracked)| {
                tracked
                    .fields
                    .iter()
                    .any(|(object, digest)| self.field_digest_now(object) != *digest)
            })
            .map(|(target, _)| target.clone())
            .collect()
    }

    /// `direct` and every target that consumes one of them, at any depth, in reference order.
    pub(super) fn consumers_of(&self, direct: BTreeSet<ObjectRef>) -> Vec<ObjectRef> {
        let mut stale = direct;
        loop {
            let outputs: BTreeSet<&str> = stale.iter().filter_map(|t|match &t.key {
                ObjectKey::Experiment { id } if self.staged.get(id).is_some_and(|f| f.role==lince_ailuros_package::Role::Derived) => Some(id.as_str()),
                _ => None,
            }).collect();
            let more: Vec<ObjectRef> = self
                .tracked
                .iter()
                .filter(|(target, tracked)| {
                    !stale.contains(*target)
                        && (tracked.consumes.iter().any(|consumed| stale.contains(consumed))
                            || tracked.read.keys().any(|p|outputs.contains(p.as_str())))
                })
                .map(|(target, _)| target.clone())
                .collect();
            if more.is_empty() {
                break;
            }
            stale.extend(more);
        }
        stale.into_iter().collect()
    }

    /// What a run of `spec` for `target` reads and where it runs, taken as it is dispatched.
    pub(super) fn evidence_for(&self, target: &ObjectRef, spec: &jobs::JobSpec) -> Evidence {
        let (fields, consumes) = self
            .tracked
            .get(target)
            .map(|tracked| (tracked.fields.clone(), tracked.consumes.clone()))
            .unwrap_or_default();
        Evidence {
            target: target.clone(),
            kind: spec.kind,
            read: spec.read.clone(),
            derived: self.frozen_versions(&spec.read),
            fields,
            consumes,
            settings: spec.settings.clone(),
            revision: self.base.clone(),
            generation: self.generation,
            sources: self.store.sources(),
        }
    }

    /// Whether everything `evidence` read still holds: its files, its fields and the results it
    /// consumed.
    pub(super) fn evidence_is_current(&self, evidence: &Evidence) -> bool {
        let files = evidence.read.iter().all(|(path, digest)| {
            self.require_current(path).is_ok_and(|staged| &staged.digest == digest
                && evidence.derived.get(path) == staged.basis.as_ref())
        });
        let fields = evidence
            .fields
            .iter()
            .all(|(object, digest)| self.field_digest_now(object) == *digest);
        if !files || !fields {
            return false;
        }
        if evidence.consumes.is_empty() {
            return true;
        }
        let stale: BTreeSet<ObjectRef> = self.stale_results().into_iter().collect();
        evidence
            .consumes
            .iter()
            .all(|consumed| !stale.contains(consumed))
    }

    /// The digest of `object`'s value as the session holds it now.
    pub(super) fn field_digest_now(&self, object: &ObjectRef) -> String {
        self.field_digest(object, &BTreeMap::new(), self.store.document())
    }

    /// The digest of `object`'s value with `bytes` staged over the session's sources and `doc`
    /// as the design. A scene object's is its own record: a definition, a placement, a unit's
    /// installations, so an edit of another object leaves it alone. A source's is its content
    /// digest. Any other object lives inside a source file whose family resolves it but states
    /// no whole value for it (a sheet pin's net comes from wires anywhere on the sheet), so its
    /// digest includes its file's: never finer than what can be known, which could leave a moved
    /// value unnoticed. An object that does not resolve has [`UNRESOLVED`].
    fn field_digest(
        &self,
        object: &ObjectRef,
        bytes: &BTreeMap<String, Staged>,
        doc: &Document,
    ) -> String {
        let staged = |path: &str| bytes.get(path).or_else(|| self.staged.get(path));
        let text = match &object.key {
            ObjectKey::Definition(revision) => {
                format!("definition {:?}", doc.definitions.get(revision))
            }
            ObjectKey::Placement(slot) => format!("placement {:?}", doc.placements.get(slot)),
            ObjectKey::Unit { serial } => format!("unit {:?}", doc.history_of(serial)),
            ObjectKey::Source { path } => match staged(path) {
                Some(staged) => return staged.digest.clone(),
                None => return UNRESOLVED.to_owned(),
            },
            key => {
                let resolved = self.path_of(key).and_then(|path| {
                    let staged = staged(&path)?;
                    let resolved = self
                        .registry
                        .handler(&path)?
                        .resolve(&self.project, &staged.bytes, key)
                        .ok()?;
                    Some(format!(
                        "{path} {} {} {:?} {:?}",
                        staged.digest, resolved.kind, resolved.value, resolved.links
                    ))
                });
                match resolved {
                    Some(text) => text,
                    None => return UNRESOLVED.to_owned(),
                }
            }
        };
        super::sha256_hex(text.as_bytes())
    }

    /// Whether a change to `bytes` and `ops` can move `object`'s value at all: only those are
    /// resolved again, so an unrelated edit costs nothing.
    fn field_affected(
        &self,
        object: &ObjectRef,
        bytes: &BTreeMap<String, Staged>,
        ops: &[DocOp],
    ) -> bool {
        match &object.key {
            ObjectKey::Definition(_) | ObjectKey::Placement(_) | ObjectKey::Unit { .. } => {
                !ops.is_empty()
            }
            ObjectKey::Source { path } => bytes.contains_key(path),
            key => self
                .path_of(key)
                .is_some_and(|path| bytes.contains_key(&path)),
        }
    }

    /// Whether `from` consumes `to`, directly or through other targets.
    fn consumes_transitively(&self, from: &ObjectRef, to: &ObjectRef) -> bool {
        let mut seen: BTreeSet<&ObjectRef> = BTreeSet::new();
        let mut next = vec![from];
        while let Some(target) = next.pop() {
            if target == to {
                return true;
            }
            if !seen.insert(target) {
                continue;
            }
            if let Some(tracked) = self.tracked.get(target) {
                next.extend(tracked.consumes.iter());
            }
        }
        false
    }

    /// The target of one experiment's results.
    fn experiment_target(&self, experiment: &str) -> Result<ObjectRef, Error> {
        ObjectRef::new(
            self.project.clone(),
            Vec::new(),
            Discipline::Experiments,
            ObjectKey::Experiment {
                id: experiment.to_owned(),
            },
        )
    }

    fn track_reads(
        &mut self,
        target: &ObjectRef,
        experiment: &str,
        reads: &Reads,
        delivery: bool,
    ) -> Result<(), Error> {
        if target.project != self.project {
            return Err(Error::Unresolved(target.clone()));
        }
        let mut read = BTreeMap::new();
        for path in &reads.sources {
            let staged = self.staged.get(path).ok_or_else(|| {
                Error::Refused(format!(
                    "{target} reads {path}, which this revision does not carry"
                ))
            })?;
            read.insert(path.clone(), staged.digest.clone());
        }
        let mut fields = BTreeMap::new();
        for object in &reads.fields {
            if matches!(
                object.key,
                ObjectKey::Experiment { .. } | ObjectKey::Result { .. }
            ) {
                return Err(Error::Refused(format!(
                    "{target} reads {object} as a field; a result is consumed as a result, so \
                     its staleness reaches {target}"
                )));
            }
            // It must resolve now: a field nothing resolves cannot be read.
            self.resolve(object)?;
            fields.insert(object.clone(), self.field_digest_now(object));
        }
        let mut consumes = BTreeSet::new();
        for result in &reads.results {
            if result == target {
                return Err(Error::Refused(format!("{target} cannot consume itself")));
            }
            if !self.tracked.contains_key(result) {
                return Err(Error::Refused(format!(
                    "{target} consumes {result}, which nothing tracks; track it first"
                )));
            }
            if self.consumes_transitively(result, target) {
                return Err(Error::Refused(format!(
                    "{target} consumes {result}, which already consumes {target}; a cycle has no \
                     first result"
                )));
            }
            consumes.insert(result.clone());
        }
        self.track(target, experiment, read);
        if let Some(tracked) = self.tracked.get_mut(target) {
            tracked.fields = fields;
            tracked.consumes = consumes;
            tracked.delivery = delivery;
        }
        Ok(())
    }
}
