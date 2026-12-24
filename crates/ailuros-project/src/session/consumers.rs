use std::collections::{BTreeMap, BTreeSet};

use lince_scene::doc::{DocOp, Document, apply_all};

use super::{Session, Staged, experiment_of};
use crate::jobs::{self, JobKind, Jobs, Running};
use crate::objects::{Discipline, ObjectKey, ObjectRef};
use crate::{Error, Generation, RevisionId};

const UNRESOLVED: &str = "unresolved";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reads {
    pub sources: Vec<String>,
    pub fields: Vec<ObjectRef>,
    pub results: Vec<ObjectRef>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Evidence {
    pub target: ObjectRef,
    pub kind: JobKind,
    pub read: BTreeMap<String, String>,
    pub derived: BTreeMap<String,String>,
    pub fields: BTreeMap<ObjectRef, String>,
    pub consumes: BTreeSet<ObjectRef>,
    pub settings: serde_json::Value,
    pub revision: Option<RevisionId>,
    pub generation: Generation,
    pub sources: Option<[u8; 32]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Inspection {
    pub result: ObjectRef,
    pub evidence: Evidence,
    pub current: bool,
    pub newer: Option<ObjectRef>,
    pub moved: Vec<String>,
    pub changed_fields: Vec<ObjectRef>,
    pub stale_inputs: Vec<ObjectRef>,
    pub inputs: BTreeMap<String, Vec<u8>>,
    pub missing: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Started {
    Running(Running),
    Reused(ObjectRef),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Local {
    Reused(ObjectRef),
    Landed(jobs::Landed),
}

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
    pub fn start_local(&mut self, spec: jobs::JobSpec) -> Result<Started, Error> {
        let in_flight = self.ledger.in_flight();
        let id = (0..=u64::MAX)
            .rev()
            .find(|id| !in_flight.contains(id) && !self.runs.contains_key(id))
            .ok_or_else(|| Error::Refused("no local run id is free".to_owned()))?;
        self.run_or_reuse(spec, &Here(id))
    }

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

    pub fn track_consumer(
        &mut self,
        target: &ObjectRef,
        experiment: &str,
        reads: &Reads,
    ) -> Result<(), Error> {
        self.track_reads(target, experiment, reads, false)
    }

    pub fn track_delivery(&mut self, delivery: &ObjectRef, reads: &Reads) -> Result<(), Error> {
        let label = delivery.to_string();
        self.track_reads(delivery, &label, reads, true)
    }

    pub fn deliveries(&self) -> Vec<ObjectRef> {
        self.tracked
            .iter()
            .filter(|(_, tracked)| tracked.delivery)
            .map(|(target, _)| target.clone())
            .collect()
    }

    pub fn consumers(&self, target: &ObjectRef) -> Vec<ObjectRef> {
        self.tracked
            .iter()
            .filter(|(_, tracked)| tracked.consumes.contains(target))
            .map(|(consumer, _)| consumer.clone())
            .collect()
    }

    pub fn stale_results(&self) -> Vec<ObjectRef> {
        self.stale_in(&self.staged)
    }

    pub fn evidence(&self, result: &ObjectRef) -> Option<&Evidence> {
        self.evidence.get(result)
    }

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

    pub fn inspect_result(&self, result: &ObjectRef) -> Result<Inspection, Error> {
        let evidence = self
            .evidence
            .get(result)
            .cloned()
            .ok_or_else(|| Error::Unresolved(result.clone()))?;
        let now = self.ledger.current(&evidence.target);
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

    pub fn affected_by(&self, paths: &[String]) -> Vec<ObjectRef> {
        let touched: BTreeMap<String, Staged> = paths
            .iter()
            .filter_map(|path| Some((path.clone(), self.staged.get(path)?.clone())))
            .collect();
        self.stale_after(&touched, &[])
    }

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

    pub(super) fn field_digest_now(&self, object: &ObjectRef) -> String {
        self.field_digest(object, &BTreeMap::new(), self.store.document())
    }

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
