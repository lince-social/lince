use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use lince_ailuros_package::manifest::Role;
use lince_journal::model::accept::Guard;
use lince_journal::model::codec::Edit as JournalEdit;
use lince_scene::doc::{DocOp, apply_all, inverses};
use lince_scene::model::Text;

use super::{Session, Staged};
use crate::check::Finding;
use crate::dependencies;
use crate::objects::{Discipline, ObjectKey, ObjectRef, Quantity, directory};
use crate::sources::{self, FamilyWriter, ModelSelection, Support};
use crate::{Error, Generation, ProjectId, RevisionId};

pub type Writer = fn(&Edit, &BTreeMap<String, Staged>) -> Result<BTreeMap<String, Vec<u8>>, Error>;

#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Sheet(lince_ecad::kicad::edit::Edit),
    Bench(crate::bench::Command),
    Binding(crate::bindings::Change),
    Model {
        occurrence: String,
        selection: ModelSelection,
    },
    Fidelity {
        scope: Vec<String>,
        policy: crate::fidelity::Policy,
    },
    Material {
        region: ObjectRef,
        revision: String,
    },
    Study(crate::study::Change),
    Dependency(dependencies::Change),
    Criterion(crate::acceptance::Change),
    Part {
        path: String,
        features: Vec<u8>,
    },
    Scene(Vec<DocOp>),
    Stock(crate::stock::Cut),
    Service {
        slot: lince_scene::ids::SlotId,
        at: u64,
        action: crate::service::Action,
    },
    Connector(crate::connectors::Change),
    Requirement(crate::requirements::Change),
    Source {
        path: String,
        bytes: Vec<u8>,
    },
    Batch(Vec<Edit>),
}

impl Edit {
    pub fn disciplines(&self) -> BTreeSet<Discipline> {
        let mut out = BTreeSet::new();
        self.collect_disciplines(&mut out);
        out
    }

    fn collect_disciplines(&self, out: &mut BTreeSet<Discipline>) {
        match self {
            Edit::Sheet(_) => {
                out.insert(Discipline::Electronics);
            }
            Edit::Bench(_) => {
                out.insert(Discipline::Bench);
            }
            Edit::Binding(_) | Edit::Model { .. } => {
                out.insert(Discipline::Assembly);
            }
            Edit::Fidelity { .. } | Edit::Study(_) => {
                out.insert(Discipline::Experiments);
            }
            Edit::Stock(_) => {
                out.insert(Discipline::Materials);
            }
            Edit::Material { region, .. } => {
                out.insert(Discipline::Materials);
                out.insert(region.discipline);
            }
            Edit::Dependency(_) | Edit::Criterion(_) | Edit::Requirement(_) => {
                out.insert(Discipline::Requirements);
            }
            Edit::Part { .. } => {
                out.insert(Discipline::Mechanical);
            }
            Edit::Scene(_) | Edit::Service { .. } | Edit::Connector(_) => {
                out.insert(Discipline::Assembly);
            }
            Edit::Source { path, .. } => {
                if let Some(discipline) = crate::objects::discipline_of(path) {
                    out.insert(discipline);
                }
            }
            Edit::Batch(edits) => {
                for edit in edits {
                    edit.collect_disciplines(out);
                }
            }
        }
    }

    pub fn is_cross_discipline(&self) -> bool {
        self.disciplines().len() > 1
    }

    pub fn field(&self) -> &'static str {
        match self {
            Edit::Sheet(_) => "sheet",
            Edit::Bench(_) => "contact",
            Edit::Binding(_) => "binding",
            Edit::Model { .. } => "model-selection",
            Edit::Fidelity { .. } => "fidelity-policy",
            Edit::Material { .. } => "material-revision",
            Edit::Study(_) => "experiment",
            Edit::Dependency(_) => "dependency",
            Edit::Criterion(_) => "criterion",
            Edit::Part { .. } => "part",
            Edit::Scene(_) => "scene",
            Edit::Stock(_) => "stock",
            Edit::Service { .. } => "service",
            Edit::Connector(_) => "connector",
            Edit::Requirement(_) => "requirement",
            Edit::Source { .. } => "source",
            Edit::Batch(_) => "batch",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub object: ObjectRef,
    pub field: &'static str,
    pub from: Option<Quantity>,
    pub to: Option<Quantity>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub base: Option<RevisionId>,
    pub generation: Generation,
    pub token: u64,
    pub targets: Vec<ObjectRef>,
    pub changes: Vec<Change>,
    pub sources: Vec<String>,
    pub stale: Vec<ObjectRef>,
    pub findings: Vec<Finding>,
    pub conflicts: Vec<Conflict>,
}

impl Preview {
    pub fn is_clean(&self) -> bool {
        self.conflicts.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Applied {
    pub generation: Generation,
    pub changed: Vec<ObjectRef>,
    pub stale: Vec<ObjectRef>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Conflict {
    Stale {
        object: ObjectRef,
        rebase: String,
    },
    Destination {
        project: ProjectId,
        revision: RevisionId,
        digest: String,
    },
    External {
        source: String,
        base_digest: String,
        found_digest: String,
    },
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Conflict::Stale { object, rebase } => {
                write!(f, "{object} moved since the preview was built: {rebase}")
            }
            Conflict::Destination {
                project,
                revision,
                digest,
            } => write!(
                f,
                "the destination holds {project} at {revision} with different content ({digest})"
            ),
            Conflict::External {
                source,
                base_digest,
                found_digest,
            } => write!(
                f,
                "{source} was opened at {base_digest} and now reads {found_digest}"
            ),
        }
    }
}

pub(super) struct PendingEdit {
    pub(super) snapshot: RevisionId,
    pub(super) scene: Vec<DocOp>,
    pub(super) edit: Edit,
    pub(super) generation: Generation,
    pub(super) bytes: BTreeMap<String, Staged>,
    pub(super) retired: Vec<String>,
    pub(super) base: BTreeMap<String, String>,
    pub(super) targets: Vec<ObjectRef>,
    pub(super) stale: Vec<ObjectRef>,
}

pub(super) struct Undoable {
    pub(super) applied: Applied,
    pub(super) before: BTreeMap<String, Option<Staged>>,
    after: BTreeMap<String, (Role, String, Option<String>)>,
    pub(super) edit: Edit,
    pub(super) scene: Vec<DocOp>,
}

impl Undoable {
    fn identity(file: &Staged) -> (Role, String, Option<String>) {
        (file.role, file.digest.clone(), file.basis.clone())
    }

    pub(super) fn holds(&self, path: &str, current: Option<&Staged>) -> bool {
        match (self.after.get(path), current) {
            (Some((role, digest, basis)), Some(file)) => {
                *role == file.role && digest == &file.digest && basis == &file.basis
            }
            (None, None) => true,
            _ => false,
        }
    }
}

pub(super) fn changes_installation(op: &DocOp) -> bool {
    match op {
        DocOp::Install { from, to, .. } => {
            from.as_ref().map(|i| (&i.unit, i.from, i.to))
                != to.as_ref().map(|i| (&i.unit, i.from, i.to))
        }
        DocOp::Service { from, to, .. } => from.earlier != to.earlier,
        DocOp::Place { placement, .. } | DocOp::Remove { was: placement, .. } => {
            placement.installed().is_some() || !placement.service.is_empty()
        }
        _ => false,
    }
}

impl Session {
    pub fn preview(&self, edit: &Edit) -> Result<Preview, Error> {
        self.preview_sources(edit, Vec::new())
    }

    pub(crate) fn preview_conversion(
        &self,
        files: BTreeMap<String, Vec<u8>>,
    ) -> Result<Preview, Error> {
        let retired = self.blank_bench_circuit().into_iter().flatten()
            .filter(|path| !files.contains_key(path))
            .collect();
        let edits = files.into_iter()
            .filter(|(path, bytes)| self.bytes_of(path) != Some(bytes.as_slice()))
            .map(|(path, bytes)| Edit::Source { path, bytes })
            .collect();
        self.preview_sources(&Edit::Batch(edits), retired)
    }

    fn preview_sources(&self, edit: &Edit, retired: Vec<String>) -> Result<Preview, Error> {
        let (mut bytes, ops) = match edit {
            Edit::Stock(cut) => {
                let path = crate::stock::PATH;
                self.may_write(path, &[FamilyWriter::Native("stock")])?;
                let log = crate::stock::Record::with_cut(self, cut.clone())?.write()?;
                let staged = Staged::new(log, self.registry.role_of(path));
                (BTreeMap::from([(path.to_owned(), staged)]), Vec::new())
            }
            Edit::Service { slot, at, action } => {
                let path = crate::service::PATH;
                self.may_write(path, &[FamilyWriter::Native("service")])?;
                let (log, ops) = self.observe(*slot, *at, action)?;
                let staged = Staged::new(log, self.registry.role_of(path));
                (BTreeMap::from([(path.to_owned(), staged)]), ops)
            }
            _ => (self.compose(edit)?, scene_ops(edit)),
        };
        if !ops.is_empty() {
            let mut copy = self.store.document().clone();
            apply_all(&mut copy, &ops).map_err(|(at, why)| {
                Error::Refused(format!(
                    "scene op {} of {} was refused by the document: {why}",
                    at + 1,
                    ops.len()
                ))
            })?;
            copy.validate().map_err(|why| {
                Error::Refused(format!("the scene edit would leave the design invalid: {why}"))
            })?;
            if let Some(log) = bytes.get(crate::service::PATH)
                .or_else(|| self.staged.get(crate::service::PATH))
            {
                crate::service::check_scene(&log.bytes, &copy)?;
            }
            if !matches!(edit, Edit::Service { .. })
                && ops.iter().any(changes_installation)
            {
                return Err(Error::Refused(
                    "a drawing cannot change an installation or its history. Use Physical units".into(),
                ));
            }
            self.may_write(crate::scene::PATH, &[FamilyWriter::Native("scene")])?;
            let role = self.registry.role_of(crate::scene::PATH);
            bytes.insert(
                crate::scene::PATH.to_owned(),
                Staged::new(crate::scene::write(&copy)?, role),
            );
        }
        for (path, next) in &bytes {
            if next.role == Role::Evidence || self.staged.get(path).is_some_and(|m|m.role==Role::Evidence) {
                return Err(Error::Refused(format!("{path} is physical evidence. Record a new observation instead.")));
            }
            crate::fmi::package::admit(self, path, &next.bytes, next.role, Some(&bytes))?;
            let Some(staged) = self.staged.get(path) else {
                continue;
            };
            let sources::Support::ReadOnly { reason } = self.registry.support(path, &staged.bytes)
            else {
                continue;
            };
            let owned = self.registry.handler(path).is_none()
                && crate::objects::discipline_of(path)
                    .is_some_and(|discipline| self.writers.contains_key(&discipline));
            if !owned {
                return Err(Error::Unsupported {
                    what: format!("an edit of {path}"),
                    reason,
                });
            }
        }
        let sources: BTreeSet<String> = bytes.keys().chain(&retired).cloned().collect();
        let mut base = BTreeMap::new();
        let mut conflicts = Vec::new();
        for path in &sources {
            if let Some(staged) = self.staged.get(path) {
                let found = super::sha256_hex(&staged.bytes);
                if found != staged.digest {
                    conflicts.push(Conflict::External {
                        source: path.clone(),
                        base_digest: staged.digest.clone(),
                        found_digest: found.clone(),
                    });
                }
                base.insert(path.clone(), staged.digest.clone());
            }
        }
        let mut targets = self.targets_of(edit)?;
        for path in &retired {
            targets.push(ObjectRef::source(&self.project, path)?);
        }
        let stale = self.stale_after_retiring(&bytes, &ops, &retired);
        let changes = targets
            .iter()
            .map(|object| Change {
                object: object.clone(),
                field: edit.field(),
                from: None,
                to: None,
            })
            .collect();
        let scope = targets.first();
        let findings = self.check(scope)?.findings;
        let token = self.next_token.get();
        self.next_token.set(token + 1);
        self.pending.borrow_mut().insert(
            token,
            PendingEdit {
                snapshot: self.preview_revision().clone(),
                edit: edit.clone(),
                scene: ops,
                generation: self.generation,
                bytes,
                retired,
                base,
                targets: targets.clone(),
                stale: stale.clone(),
            },
        );
        Ok(Preview {
            base: self.base.clone(),
            generation: self.generation,
            token,
            targets,
            changes,
            sources: sources.into_iter().collect(),
            stale,
            findings,
            conflicts,
        })
    }

    pub fn apply(&mut self, preview: Preview) -> Result<Applied, Error> {
        let Some(pending) = self.pending.borrow_mut().remove(&preview.token) else {
            return Err(Error::Refused(format!(
                "preview {} was already applied or was never issued by this session",
                preview.token
            )));
        };
        if pending.generation != self.generation {
            let rebase = self.rebase_text(&pending);
            return Err(match pending.targets.first() {
                Some(object) => Error::Conflict(Conflict::Stale {
                    object: object.clone(),
                    rebase,
                }),
                None => Error::StalePreview {
                    expected: self.generation,
                    found: pending.generation,
                    rebase,
                },
            });
        }
        for (path, base_digest) in &pending.base {
            let found = self
                .staged
                .get(path)
                .map(|staged| staged.digest.clone())
                .unwrap_or_default();
            if &found != base_digest {
                return Err(Error::Conflict(Conflict::External {
                    source: path.clone(),
                    base_digest: base_digest.clone(),
                    found_digest: found,
                }));
            }
        }
        if &pending.snapshot != self.preview_revision() {
            return Err(Error::Refused(
                "The staged sources changed after this preview. Preview the edit again.".into(),
            ));
        }
        self.publish(pending)
    }

    pub fn undo(&mut self) -> Result<Applied, Error> {
        if self.undo.last().is_some_and(|last| matches!(last.edit, Edit::Stock(_))) {
            return Err(Error::Refused("Undo cannot reverse a confirmed physical cut".into()));
        }
        if self.undo.last().is_some_and(|last| {
            matches!(last.edit, Edit::Service { .. }) || last.scene.iter().any(|op| {
                matches!(op, DocOp::Install { from, to, .. }
                    if from.as_ref().map(|i| (&i.unit, i.from)) != to.as_ref().map(|i| (&i.unit, i.from)))
            })
        }) {
            return Err(Error::Refused(
                "Undo cannot change an observed installation. Record the next physical step in Physical units".into(),
            ));
        }
        let Some(mut undoable) = self.undo.pop() else {
            return Err(Error::Refused("there is nothing to undo".to_owned()));
        };
        let applied = match self.restore(&mut undoable) {
            Ok(applied) => applied,
            Err(error) => { self.undo.push(undoable); return Err(error); }
        };
        self.redo.push(undoable);
        Ok(applied)
    }

    pub fn redo(&mut self) -> Result<Applied, Error> {
        let Some(mut undoable) = self.redo.pop() else {
            return Err(Error::Refused("there is nothing to redo".to_owned()));
        };
        let applied = match self.restore(&mut undoable) {
            Ok(applied) => applied,
            Err(error) => { self.redo.push(undoable); return Err(error); }
        };
        self.undo.push(undoable);
        Ok(applied)
    }

    pub fn writer_of(&self, family: &str) -> Result<FamilyWriter, Error> {
        let Some(known) = self
            .registry
            .families()
            .into_iter()
            .find(|known| known.id == family)
        else {
            return Err(Error::Unsupported {
                what: family.to_owned(),
                reason: "no such source family is registered".to_owned(),
            });
        };
        match sources::family_writer(family) {
            Some(FamilyWriter::Installed(discipline))
                if !self.writers.contains_key(&discipline) =>
            {
                Err(Error::Unsupported {
                    what: family.to_owned(),
                    reason: format!(
                        "{family} is written by the installed {discipline} writer and none is \
                         installed in this session, so its files are read-only"
                    ),
                })
            }
            Some(writer) => Ok(writer),
            None if known.role == Role::Derived => Err(Error::Unsupported {
                what: family.to_owned(),
                reason: format!(
                    "{family} is derived: it is regenerated from its inputs with stage_derived, \
                     never written by an edit, so to an edit its files are read-only"
                ),
            }),
            None if known.role == Role::Evidence || matches!(
                family, "acceptance-plan" | "experiment-physical-trial" | "experiment-attempt"
            ) => Err(Error::Unsupported {
                what: family.to_owned(),
                reason: format!(
                    "{family} is a recorded observation or frozen input. Its original is read-only. Record another through its own operation."
                ),
            }),
            None => Err(Error::Unsupported {
                what: family.to_owned(),
                reason: format!(
                    "nothing in this build writes {family}, so its files are read-only and kept \
                     exactly as they are"
                ),
            }),
        }
    }

    fn may_write(&self, path: &str, by: &[FamilyWriter]) -> Result<(), Error> {
        let what = || format!("an edit of {path}");
        match self.registry.family_of(path) {
            Some(family) => {
                let registered = self.writer_of(family).map_err(|why| match why {
                    Error::Unsupported { reason, .. } => Error::Unsupported {
                        what: what(),
                        reason,
                    },
                    other => other,
                })?;
                if by.contains(&registered) {
                    Ok(())
                } else {
                    Err(Error::Unsupported {
                        what: what(),
                        reason: format!(
                            "{family} is written by {registered}, which this edit does not use"
                        ),
                    })
                }
            }
            None => match crate::objects::discipline_of(path) {
                Some(discipline) if by.contains(&FamilyWriter::Installed(discipline)) => Ok(()),
                discipline => Err(Error::Unsupported {
                    what: what(),
                    reason: format!(
                        "{path} belongs to no known source family, and only an installed {} \
                         writer this edit uses may change an unfamiliar file there",
                        discipline.map_or("discipline".to_owned(), |d| d.to_string())
                    ),
                }),
            },
        }
    }

    fn unwritten(&self, edit: &Edit, disciplines: &BTreeSet<Discipline>) -> Error {
        let families: Vec<&'static str> = self
            .registry
            .families()
            .iter()
            .filter(|family| {
                matches!(
                    sources::family_writer(family.id),
                    Some(FamilyWriter::Installed(d)) if disciplines.contains(&d)
                )
            })
            .map(|family| family.id)
            .collect();
        Error::Unsupported {
            what: format!("a {} edit", edit.field()),
            reason: format!(
                "no writer is installed for {} in this session, so {} stay read-only",
                disciplines
                    .iter()
                    .map(|d| d.to_string())
                    .collect::<Vec<_>>()
                    .join(" or "),
                if families.is_empty() {
                    "its files".to_owned()
                } else {
                    families.join(", ")
                }
            ),
        }
    }

    fn publish(&mut self, pending: PendingEdit) -> Result<Applied, Error> {
        let request = Text::from(format!(
            "{}/edit/{}/{}",
            self.project.0,
            self.store.next_seq(),
            pending.edit.field()
        ));
        let ops = pending.scene;
        let undo_ops = inverses(&ops);
        let journal = JournalEdit {
            request,
            actor: None,
            ops,
        };
        let mut members = self.journal_members(
            pending
                .bytes
                .iter()
                .map(|(path, staged)| (path.as_str(), Some(staged)))
                .chain(pending.retired.iter().map(|path| (path.as_str(), None))),
        )?;
        if !pending.retired.is_empty() {
            members.sort_unstable_by_key(|&(path, _)| path);
        }
        let guard = Guard::of(&journal, self.store.seen());
        self.store
            .accept_members(&journal, &guard, &members)
            .map_err(|refusal| {
                Error::Refused(format!("the journal refused the edit: {refusal:?}"))
            })?;
        self.store.commit()?;
        let mut before = BTreeMap::new();
        let mut after = BTreeMap::new();
        for path in pending.retired {
            let previous = self.drop_staged(&path);
            before.insert(path, previous);
        }
        for (path, staged) in pending.bytes {
            after.insert(path.clone(), Undoable::identity(&staged));
            let previous = self.replace_staged(&path, staged);
            before.insert(path, previous);
        }
        if before.keys().any(|p| super::review_document(p)) {
            self.review = self.rebuild_review();
        }
        self.generation = self.generation.next();
        for target in &pending.stale {
            self.ledger.advance(target);
        }
        let applied = Applied {
            generation: self.generation,
            changed: pending.targets,
            stale: pending.stale,
        };
        self.undo.push(Undoable {
            applied: applied.clone(),
            before,
            after,
            edit: pending.edit,
            scene: undo_ops,
        });
        self.redo.clear();
        Ok(applied)
    }

    fn restore(&mut self, undoable: &mut Undoable) -> Result<Applied, Error> {
        for path in undoable.before.keys() {
            if !undoable.holds(path, self.staged.get(path)) {
                return Err(Error::Refused(format!(
                    "{path} changed outside this edit. Preserve its current revision before undoing or redoing."
                )));
            }
        }
        let members = self.journal_members(
            undoable
                .before
                .iter()
                .map(|(path, staged)| (path.as_str(), staged.as_ref())),
        )?;
        let request = Text::from(format!(
            "{}/undo/{}/{}",
            self.project.0,
            self.store.next_seq(),
            undoable.edit.field()
        ));
        let journal = JournalEdit {
            request,
            actor: None,
            ops: undoable.scene.clone(),
        };
        let guard = Guard::of(&journal, self.store.seen());
        self.store
            .accept_members(&journal, &guard, &members)
            .map_err(|refusal| {
                Error::Refused(format!("the journal refused the undo: {refusal:?}"))
            })?;
        self.store.commit()?;
        undoable.scene = inverses(&journal.ops);
        for (path, previous) in &mut undoable.before {
            *previous = match previous.take() {
                Some(staged) => {
                    if let Some((role, digest, basis)) = undoable.after.get_mut(path) {
                        *role = staged.role;
                        digest.clone_from(&staged.digest);
                        basis.clone_from(&staged.basis);
                    } else {
                        undoable
                            .after
                            .insert(path.clone(), Undoable::identity(&staged));
                    }
                    self.replace_staged(path, staged)
                }
                None => {
                    undoable.after.remove(path);
                    self.drop_staged(path)
                }
            };
        }
        if undoable.before.keys().any(|p| super::review_document(p)) {
            self.review = self.rebuild_review();
        }
        self.generation = self.generation.next();
        for target in &undoable.applied.stale {
            self.ledger.advance(target);
        }
        Ok(Applied {
            generation: self.generation,
            changed: undoable.applied.changed.clone(),
            stale: undoable.applied.stale.clone(),
        })
    }

    pub(super) fn compose(&self, edit: &Edit) -> Result<BTreeMap<String, Staged>, Error> {
        let mut out = BTreeMap::new();
        let mut kicad = Vec::new();
        collect_kicad(edit, &mut kicad);
        if !kicad.is_empty() {
            self.compose_kicad(&kicad, &mut out)?;
        }
        self.compose_into(edit, &mut out)?;
        if self.writers.contains_key(&Discipline::Bench)
            && let Some(bytes) = crate::bench::follow_renames(&self.staged, &out)?
        {
            let path = crate::bench::CONTACTS_PATH;
            self.may_write(path, &[FamilyWriter::Installed(Discipline::Bench)])?;
            let role = self.registry.role_of(path);
            out.insert(path.to_owned(), Staged::new(bytes, role));
        }
        Ok(out)
    }

    fn compose_kicad(
        &self,
        edits: &[lince_ecad::kicad::edit::Edit],
        out: &mut BTreeMap<String, Staged>,
    ) -> Result<(), Error> {
        let prefix = directory(Discipline::Electronics);
        let mut files = BTreeMap::new();
        for (path, staged) in &self.staged {
            let Some(name) = path.strip_prefix(prefix) else {
                continue;
            };
            if !is_kicad_source(name) {
                continue;
            }
            let source =
                lince_ecad::kicad::sexpr::Source::parse(name, &staged.bytes).map_err(|reason| {
                    Error::Unsupported {
                        what: path.clone(),
                        reason,
                    }
                })?;
            files.insert(name.to_owned(), source);
        }
        let written = lince_ecad::kicad::edit::apply(&mut files, edits).map_err(|reason| {
            Error::Unsupported {
                what: "the KiCad change set".to_owned(),
                reason,
            }
        })?;
        if edits.iter().any(|e| matches!(&e.change, lince_ecad::kicad::edit::Change::Hierarchy(_))) {
            use lince_ecad::kicad::{circuit::ProjectSheet, project::{ProjectFile, SheetRef}};
            let mut reopened = files.iter().filter(|(n,_)| n.ends_with(".kicad_sch"))
                .map(|(name, src)| (name.clone(),src.bytes().to_vec())).collect::<BTreeMap<_, _>>();
            for (path, source) in &self.staged {
                let Some(file) = path.strip_prefix(prefix).filter(|n| n.ends_with(".kicad_pro")) else { continue };
                reopened.insert(file.to_owned(), source.bytes.clone());
                let sheets = ProjectSheet::read(&reopened).map_err(Error::Refused)?;
                let root = sheets.at("/").ok_or_else(|| Error::Refused("Missing root sheet".into()))?;
                let mut doc = ProjectFile::parse(file, &source.bytes).map_err(Error::Refused)?;
                let mut entries = doc.sheets().map_err(Error::Refused)?;
                let previous = entries.clone();
                if entries.is_empty() {
                    entries.push(SheetRef { uuid: root.uuid().into(), name: "Root".into() });
                }
                for ch in root.sheets() {
                    if let Some(entry) = entries.iter_mut().find(|item| item.uuid == ch.uuid) {
                        entry.name.clone_from(&ch.name);
                    } else {
                        entries.push(SheetRef { uuid: ch.uuid.clone(), name: ch.name.clone() });
                    }
                }
                if entries != previous {
                    self.may_write(path, &[FamilyWriter::Native("sheet")])?;
                    doc.set_sheets(&entries);
                    let bytes = doc.write();
                    if ProjectFile::parse(file, &bytes).and_then(|d| d.sheets()).map_err(Error::Refused)? != entries {
                        return Err(Error::Refused("The project lost a sheet placement".into()));
                    }
                    out.insert(path.clone(), Staged::new(bytes, self.registry.role_of(path)));
                }
            }
        }
        for (name, bytes) in written.bytes {
            let path = format!("{prefix}{name}");
            self.may_write(&path, &[FamilyWriter::Native("sheet")])?;
            let role = self.registry.role_of(&path);
            out.insert(path, Staged::new(bytes, role));
        }
        Ok(())
    }

    fn compose_into(&self, edit: &Edit, out: &mut BTreeMap<String, Staged>) -> Result<(), Error> {
        match edit {
            Edit::Model {
                occurrence,
                selection,
            } => {
                if &selection.occurrence != occurrence {
                    return Err(Error::Refused(format!(
                        "the selection names occurrence {} but the edit names {occurrence}",
                        selection.occurrence
                    )));
                }
                let path = sources::MODEL_SELECTIONS_PATH.to_owned();
                let mut selections = match out.get(&path).or_else(|| self.staged.get(&path)) {
                    Some(staged) => sources::read_model_selections(&staged.bytes)?,
                    None => Vec::new(),
                };
                match selections
                    .iter_mut()
                    .find(|existing| &existing.occurrence == occurrence)
                {
                    Some(existing) => *existing = selection.clone(),
                    None => selections.push(selection.clone()),
                }
                let bytes = sources::write_model_selections(&selections)?;
                self.may_write(&path, &[FamilyWriter::Native("model")])?;
                out.insert(path, Staged::new(bytes, Role::Source));
                Ok(())
            }
            Edit::Dependency(change) => {
                let decisions = self.compose_decisions(change, out)?;
                for (path, bytes) in decisions {
                    self.may_write(&path, &[FamilyWriter::Native("dependency")])?;
                    out.insert(path, Staged::new(bytes, Role::Source));
                }
                Ok(())
            }
            Edit::Requirement(change) => {
                let path = crate::requirements::PATH;
                let current = out
                    .get(path)
                    .or_else(|| self.staged.get(path))
                    .map(|staged| staged.bytes.as_slice());
                let mut set = crate::requirements::Requirements::read_or_empty(current)?;
                set.apply(change)?;
                self.may_write(path, &[FamilyWriter::Native("requirement")])?;
                out.insert(path.to_owned(), Staged::new(set.write()?, Role::Source));
                Ok(())
            }
            Edit::Connector(change) => {
                let path = crate::connectors::PATH;
                let current = out
                    .get(path)
                    .or_else(|| self.staged.get(path))
                    .map(|staged| staged.bytes.as_slice());
                let mut set = crate::connectors::Connectors::read_or_empty(current)?;
                set.apply(change, self.store.document())?;
                self.may_write(path, &[FamilyWriter::Native("connectors")])?;
                let role = self.registry.role_of(path);
                out.insert(path.to_owned(), Staged::new(set.write()?, role));
                Ok(())
            }
            Edit::Source { path, bytes } => {
                crate::silicon::sharing::allow(self,path,bytes,&[]).map_err(Error::Refused)?;
                let refuse = |why: &str| Error::Refused(format!("{path}: {why}"));
                if crate::objects::discipline_of(path).is_none() {
                    return Err(refuse("not under one of the eleven version 1 directories"));
                }
                if crate::acceptance::campaign::reserved(path) {
                    return Err(refuse("preserve the original criteria and observations. Record a new comparison in Acceptance"));
                }
                if path == crate::stock::PATH {
                    return Err(refuse("record a confirmed cut in Materials"));
                }
                if path == crate::service::PATH {
                    return Err(refuse("record observed steps through Physical units"));
                }
                if path == crate::scene::PATH {
                    return Err(refuse(
                        "written from the design itself; change the design with its scene edits",
                    ));
                }
                let Some(current) = out.get(path).or_else(|| self.staged.get(path)) else {
                    return self.create_source(path, bytes, out);
                };
                if crate::material_evidence::elastic_record(path) {
                    return Err(refuse("Keep the original elastic evidence. Record a new observation under another name."));
                }
                if current.role != Role::Source {
                    return Err(refuse(
                        "derived from other members; regenerate it from its inputs instead",
                    ));
                }
                if current.bytes == *bytes {
                    return Err(refuse("unchanged; an edit that changes no byte is not published"));
                }
                if let Support::ReadOnly { reason } = self.registry.support(path, &current.bytes) {
                    return Err(Error::Unsupported { what: path.clone(), reason });
                }
                if self.registry.handler(path).is_some() {
                    self.registry.validate(path, bytes)?;
                } else if !sources::firmware_text(path, bytes) && !sources::firmware_pins(path, bytes) {
                    return Err(refuse("Firmware edits must preserve readable source text or a valid C3 pin map."));
                }
                self.kept_part_vouches(path, bytes, out)?;
                out.insert(path.clone(), Staged::new(bytes.clone(), Role::Source));
                Ok(())
            }
            Edit::Sheet(_) => Ok(()),
            Edit::Scene(_) => Ok(()),
            Edit::Stock(_) => Err(Error::Refused("confirm each cut separately".into())),
            Edit::Service { .. } => Err(Error::Refused(
                "record a physical observation separately from other edits".into(),
            )),
            Edit::Batch(edits) => {
                for one in edits {
                    self.compose_into(one, out)?;
                }
                Ok(())
            }
            other => {
                let disciplines = other.disciplines();
                let installed: Vec<Discipline> = disciplines
                    .iter()
                    .copied()
                    .filter(|discipline| self.writers.contains_key(discipline))
                    .collect();
                if installed.is_empty() {
                    return Err(self.unwritten(other, &disciplines));
                }
                let allowed: Vec<FamilyWriter> = installed
                    .iter()
                    .map(|discipline| FamilyWriter::Installed(*discipline))
                    .collect();
                let composed;
                let staged = if out.is_empty() {
                    &self.staged
                } else {
                    let mut view = self.staged.clone();
                    view.extend(out.iter().map(|(path, one)| (path.clone(), one.clone())));
                    composed = view;
                    &composed
                };
                for discipline in &installed {
                    let writer = self.writers[discipline];
                    for (path, bytes) in writer(other, staged)? {
                        self.may_write(&path, &allowed)?;
                        let role = self.registry.role_of(&path);
                        out.insert(path, Staged::new(bytes, role));
                    }
                }
                Ok(())
            }
        }
    }

    fn create_source(
        &self,
        path: &str,
        bytes: &[u8],
        out: &mut BTreeMap<String, Staged>,
    ) -> Result<(), Error> {
        let refuse = |why: String| Error::Refused(format!("{path}: {why}"));
        let normal = lince_ailuros_package::PackagePath::new(path)?;
        if normal.as_str() != path {
            return Err(refuse(format!(
                "not a package path in its normal form; the member would be named {normal}"
            )));
        }
        let Some(handler) = self.registry.handler(path) else {
            return Err(refuse(
                "not a member of this revision, and no source family claims the path, so a \
                 whole-source edit cannot create it"
                    .to_owned(),
            ));
        };
        let family = handler.family();
        if family.role != Role::Source {
            return Err(refuse(format!(
                "the {} family is {}, made from other members; it is generated, never typed",
                family.id,
                family.role.as_str()
            )));
        }
        self.registry.validate(path, bytes)?;
        if let Support::ReadOnly { reason } = self.registry.support(path, bytes) {
            return Err(Error::Unsupported {
                what: path.to_owned(),
                reason,
            });
        }
        self.kept_part_vouches(path, bytes, out)?;
        out.insert(path.to_owned(), Staged::new(bytes.to_vec(), Role::Source));
        Ok(())
    }

    fn kept_part_vouches(
        &self,
        path: &str,
        bytes: &[u8],
        out: &BTreeMap<String, Staged>,
    ) -> Result<(), Error> {
        let Ok(at) = crate::parts::place(path) else {
            return Ok(());
        };
        let folder = at.folder();
        let mut members: BTreeMap<&str, &[u8]> = BTreeMap::new();
        for (member, staged) in self.staged.iter().chain(out.iter()) {
            if member.starts_with(&folder) {
                members.insert(member.as_str(), staged.bytes.as_slice());
            }
        }
        members.insert(path, bytes);
        let attached: Vec<(&str, &[u8])> = members
            .iter()
            .filter(|(member, _)| {
                crate::parts::place(member).is_ok_and(|at| at.member.artifact().is_some())
            })
            .map(|(member, bytes)| (*member, *bytes))
            .collect();
        if attached.is_empty() {
            return Ok(());
        }
        let refuse = |what: &str, reason: String| Error::Unsupported {
            what: what.to_owned(),
            reason,
        };
        let fork = format!("{folder}{}", crate::parts::FORK);
        let closure = format!("{folder}{}", crate::parts::CLOSURE);
        let Some((state, state_bytes)) = [fork, closure]
            .into_iter()
            .find_map(|state| members.get(state.as_str()).map(|bytes| (state, *bytes)))
        else {
            return Err(refuse(
                path,
                format!(
                    "no kept part holds it: keep {folder}{} or {folder}{} first, so the file is \
                     one its part packs",
                    crate::parts::CLOSURE,
                    crate::parts::FORK
                ),
            ));
        };
        let pinned = crate::parts::pinned(&state, state_bytes).map_err(|why| refuse(path, why))?;
        for (member, member_bytes) in attached {
            crate::parts::vouched(member, &super::sha256_hex(member_bytes), &pinned)
                .map_err(|why| refuse(member, format!("{why} ({state} pins the part)")))?;
        }
        Ok(())
    }

    fn compose_decisions(
        &self,
        change: &dependencies::Change,
        prior: &BTreeMap<String, Staged>,
    ) -> Result<BTreeMap<String, Vec<u8>>, Error> {
        let inventory_path = self
            .first_under("requirements/", "dependencies.json")
            .unwrap_or_else(|| "requirements/dependencies.json".to_owned());
        let mut inventory = match prior.get(&inventory_path).or_else(||self.staged.get(&inventory_path)) {
            Some(staged) => lince_ailuros_package::Inventory::from_json(&staged.bytes)?,
            None => lince_ailuros_package::Inventory::new(Vec::new()),
        };
        let mut review = if let Some(doc) = prior.get("requirements/decisions.json") {
            let mut current = dependencies::Review::from_inventory(&inventory);
            current.restore_decisions(&doc.bytes)?;
            current
        } else {
            self.review.clone()
        };
        match change {
            dependencies::Change::Add(item) => {
                inventory.items.retain(|existing| existing.id != item.id);
                inventory.items.push((**item).clone());
                inventory.items.sort_by(|a, b| a.id.cmp(&b.id));
            }
            dependencies::Change::Remove { item } => {
                inventory.items.retain(|existing| &existing.id != item);
            }
            dependencies::Change::Record(_) | dependencies::Change::Authorize(_, _)
            | dependencies::Change::Invalidate { .. } => {}
        }
        review.apply(change.clone())?;
        if let dependencies::Change::Record(d) | dependencies::Change::Authorize(d, _) = change {
            review.pin_sources(&d.item, |p| prior.get(p).or_else(|| self.staged.get(p)));
        }
        for (path, member) in self.staged.iter().chain(prior) {
            review.bind_payload(path, &member.digest);
        }
        let mut out = BTreeMap::new();
        out.insert(inventory_path, inventory.to_json()?.into_bytes());
        out.insert(
            "requirements/decisions.json".to_owned(),
            review.decisions_document()?,
        );
        Ok(out)
    }

    fn targets_of(&self, edit: &Edit) -> Result<Vec<ObjectRef>, Error> {
        let mut out: BTreeSet<ObjectRef> = BTreeSet::new();
        self.targets_into(edit, &mut out)?;
        Ok(out.into_iter().collect())
    }

    fn targets_into(&self, edit: &Edit, out: &mut BTreeSet<ObjectRef>) -> Result<(), Error> {
        match edit {
            Edit::Model {
                occurrence,
                selection,
            } => {
                for (_, port) in &selection.ports {
                    out.insert(ObjectRef::new(
                        self.project.clone(),
                        Vec::new(),
                        Discipline::Assembly,
                        ObjectKey::Port {
                            occurrence: occurrence.clone(),
                            port: port.clone(),
                        },
                    )?);
                }
                if selection.ports.is_empty() {
                    out.insert(ObjectRef::new(
                        self.project.clone(),
                        Vec::new(),
                        Discipline::Assembly,
                        ObjectKey::Port {
                            occurrence: occurrence.clone(),
                            port: selection.variant.clone(),
                        },
                    )?);
                }
            }
            Edit::Dependency(change) => {
                let id = match change {
                    dependencies::Change::Add(item) => item.id.clone(),
                    dependencies::Change::Remove { item }
                    | dependencies::Change::Invalidate { item } => item.clone(),
                    dependencies::Change::Record(decision)
                    | dependencies::Change::Authorize(decision, _) => decision.item.clone(),
                };
                out.insert(ObjectRef::new(
                    self.project.clone(),
                    Vec::new(),
                    Discipline::Requirements,
                    ObjectKey::Dependency { id },
                )?);
            }
            Edit::Material { region, .. } => {
                out.insert(region.clone());
            }
            Edit::Stock(_) => {
                out.insert(ObjectRef::source(&self.project, crate::stock::PATH)?);
            }
            Edit::Service { slot, .. } => {
                out.insert(ObjectRef::new(
                    self.project.clone(),
                    Vec::new(),
                    Discipline::Assembly,
                    ObjectKey::Placement(*slot),
                )?);
            }
            Edit::Scene(ops) => {
                for op in ops {
                    let key = match (op.definition(), op.slot()) {
                        (Some(revision), _) => ObjectKey::Definition(revision),
                        (None, Some(slot)) => ObjectKey::Placement(slot),
                        (None, None) => continue,
                    };
                    out.insert(ObjectRef::new(
                        self.project.clone(),
                        Vec::new(),
                        Discipline::Assembly,
                        key,
                    )?);
                }
            }
            Edit::Source { path, .. } => {
                out.insert(ObjectRef::source(&self.project, path)?);
            }
            Edit::Connector(change) => {
                use crate::connectors::Change;
                let keys = match change {
                    Change::Define(connector) => vec![ObjectKey::Definition(connector.design)],
                    Change::Remove { design, .. } => vec![ObjectKey::Definition(*design)],
                    Change::Mate(mating) => vec![
                        ObjectKey::Placement(mating.occurrence),
                        ObjectKey::Placement(mating.host),
                    ],
                    Change::Unmate { occurrence, .. } => vec![ObjectKey::Placement(*occurrence)],
                    Change::Propose(proposal) => vec![ObjectKey::Placement(proposal.replaces)],
                    Change::Envelope(envelope) => vec![ObjectKey::Definition(envelope.design)],
                    Change::ClearEnvelope { design } => vec![ObjectKey::Definition(*design)],
                    Change::Budget(budget) => vec![ObjectKey::Definition(budget.design)],
                    Change::RemoveBudget { design, .. } => vec![ObjectKey::Definition(*design)],
                    Change::Adapter(adapter) => vec![ObjectKey::Definition(adapter.design)],
                    Change::RemoveAdapter { design } => vec![ObjectKey::Definition(*design)],
                    Change::Replace(replacement) => [replacement.replaced, replacement.candidate]
                        .into_iter()
                        .chain(replacement.through)
                        .map(ObjectKey::Placement)
                        .collect(),
                    Change::Restore {
                        replaced,
                        candidate,
                    } => vec![
                        ObjectKey::Placement(*replaced),
                        ObjectKey::Placement(*candidate),
                    ],
                };
                for key in keys {
                    out.insert(ObjectRef::new(
                        self.project.clone(),
                        Vec::new(),
                        Discipline::Assembly,
                        key,
                    )?);
                }
            }
            Edit::Batch(edits) => {
                for one in edits {
                    self.targets_into(one, out)?;
                }
            }
            other => {
                for discipline in other.disciplines() {
                    let prefix = directory(discipline);
                    for path in self.staged.keys().filter(|path| path.starts_with(prefix)) {
                        out.insert(ObjectRef::source(&self.project, path)?);
                    }
                }
            }
        }
        Ok(())
    }

    fn rebase_text(&self, pending: &PendingEdit) -> String {
        let moved: Vec<&str> = pending
            .base
            .iter()
            .filter(|(path, digest)| {
                self.staged.get(*path).map(|staged| &staged.digest) != Some(digest)
            })
            .map(|(path, _)| path.as_str())
            .collect();
        let scope = if pending.edit.is_cross_discipline() {
            "the edit crosses disciplines, so all of them must be re-read together"
        } else {
            "re-read the affected source and preview the edit again"
        };
        if moved.is_empty() {
            format!(
                "the draft moved from generation {} to {} since this preview was built; {scope}",
                pending.generation.0, self.generation.0
            )
        } else {
            format!(
                "{} changed since this preview read them at generation {}; {scope}",
                moved.join(", "),
                pending.generation.0
            )
        }
    }
}

fn scene_ops(edit: &Edit) -> Vec<DocOp> {
    match edit {
        Edit::Scene(ops) => ops.clone(),
        Edit::Batch(edits) => edits.iter().flat_map(scene_ops).collect(),
        _ => Vec::new(),
    }
}

fn collect_kicad(edit: &Edit, out: &mut Vec<lince_ecad::kicad::edit::Edit>) {
    match edit {
        Edit::Sheet(one) => out.push(one.clone()),
        Edit::Batch(edits) => {
            for one in edits {
                collect_kicad(one, out);
            }
        }
        _ => {}
    }
}

fn is_kicad_source(name: &str) -> bool {
    name.ends_with(".kicad_sch")
        || name.ends_with(".kicad_pcb")
        || name.ends_with(".kicad_sym")
        || name.ends_with(".kicad_mod")
        || name.ends_with("sym-lib-table")
        || name.ends_with("fp-lib-table")
}
