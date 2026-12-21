//! The typed changes, what previewing one answers, and how applying one lands.
//!
//! **One edit, one guarded journal edit.** [`Session::apply`] stages the new immutable bytes
//! first, then publishes the new references and the scene edit together through one
//! `lince_journal` guarded edit. A [`Edit::Batch`] of cross-discipline changes is that same single
//! edit, so a cross-discipline change is all-or-nothing: either every discipline's bytes are
//! staged and the edit is accepted, or nothing moved.
//!
//! **A preview is a promise about a generation.** [`Session::preview`] computes the affected
//! sources, the checks, the conflicts and the results the edit would make stale, and issues a
//! token. [`Session::apply`] takes the preview back and refuses it if the draft generation has
//! moved since — with [`Conflict::Stale`] and a `rebase` string that names what to re-read, never
//! with a bare failure. The token also makes a preview single-use: applying the same preview twice
//! is refused, because the second application would be an edit nobody previewed.
//!
//! **Who writes the scene.** [`Edit::Scene`] carries `lince_scene` document ops — definitions,
//! placements, installations, a unit's history — as the `ops` of the same one guarded journal
//! edit. At preview they are applied to a copy of the document as a unit, the copy is validated
//! whole, and `assembly/scene.json` ([`crate::scene`]) is encoded from it and restaged in the same
//! edit: the file is always the design the journal holds. An edit that would leave the design
//! invalid, or hold something version 1 cannot encode, is refused before anything is issued.
//! Undo publishes their inverses and restores the file the same way.
//!
//! **Who writes the bytes.** The session writes three families itself: the KiCad sources, through
//! `lince_ecad::kicad::edit::apply`, which rewrites every affected file, reopens it, re-parses it
//! and compares terminals, bindings, layers, coordinates, orientations and rules against the
//! intent before anything is committed; the model selections; and the dependency inventory with
//! its decisions. Every other discipline owns the transformation of its own source and registers
//! it with [`Session::install_writer`]. With no writer registered, an edit of that discipline
//! restages no bytes at all and still reports every object it affects: the session never invents
//! bytes for a format it does not own, and never claims a source changed when it cannot say how.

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

/// How a discipline turns its own typed edit into new source bytes.
///
/// A function pointer rather than a trait object so that installing one needs no generic
/// parameter on [`Session`]: the discipline's module owns the types its edit carries, and the
/// session only needs the bytes back.
pub type Writer = fn(&Edit, &BTreeMap<String, Staged>) -> Result<BTreeMap<String, Vec<u8>>, Error>;

/// The typed changes.
///
/// One enum, exhaustive for what the editors support. A variant that an editor cannot write is
/// absent, not silently ignored.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// A supported change to one KiCad source.
    Sheet(lince_ecad::kicad::edit::Edit),
    /// A workbench command: occupy a hole, move a lead, bend a jumper.
    Bench(crate::bench::Command),
    /// A change to an occurrence and port binding.
    Binding(crate::bindings::Change),
    /// The model one occurrence selects, with its ports and typed overrides.
    Model {
        /// The occurrence, by its stable binding id.
        occurrence: String,
        /// The selection to record for it.
        selection: ModelSelection,
    },
    /// A simulation detail policy over a scope of placement paths.
    Fidelity {
        /// The placement paths the policy applies to.
        scope: Vec<String>,
        /// The policy itself.
        policy: crate::fidelity::Policy,
    },
    /// The material revision assigned to one region.
    Material {
        /// The region the assignment covers.
        region: ObjectRef,
        /// The material revision to assign.
        revision: String,
    },
    /// A change to an experiment recipe.
    Study(crate::study::Change),
    /// A change to the dependency inventory or to a decision recorded against it.
    Dependency(dependencies::Change),
    /// A change to a requirement's acceptance criterion.
    Criterion(crate::acceptance::Change),
    /// A part's ordered features under `mechanical/`, written by the installed Mechanical writer.
    Part {
        /// The part's source, `mechanical/<name>.json`.
        path: String,
        /// Its whole new feature history (`ailuros.features/1`).
        features: Vec<u8>,
    },
    /// Scene document ops — a definition, a placement, an installed unit and its history —
    /// published as the ops of the one guarded journal edit, with `assembly/scene.json`
    /// restaged from the design they leave.
    Scene(Vec<DocOp>),
    /// A builder confirmed the actual measured cut, independently of its forecast.
    Stock(crate::stock::Cut),
    /// One observed service step. A drawing or a batch cannot publish one incidentally.
    Service {
        slot: lince_scene::ids::SlotId,
        at: u64,
        action: crate::service::Action,
    },
    /// A connector of a design, a mating of a placement or a kept replacement trial
    /// (`assembly/connectors.json`, [`crate::connectors`]).
    Connector(crate::connectors::Change),
    /// A requirement attached, traced, untraced or given evidence
    /// (`requirements/requirements.json`, [`crate::requirements`]).
    Requirement(crate::requirements::Change),
    /// The whole new text of one source member, as an editor of text (the IDE) saves it:
    /// restaged exactly, previewed, applied, undone and redone like every other edit. A new
    /// member is created only where a registered family claims the path, holds it as a source
    /// and reads the bytes; undo removes it again. An unclaimed new path, a derived or read-only
    /// member, the scene's own file and bytes its family refuses are refused by name.
    Source {
        /// The member's package path; its discipline is its leading directory.
        path: String,
        /// Its whole new content.
        bytes: Vec<u8>,
    },
    /// A batch applied as one guarded journal edit, all or nothing.
    Batch(Vec<Edit>),
}

impl Edit {
    /// The disciplines this edit writes to.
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

    /// Whether this edit crosses discipline boundaries, which is what makes its adoption
    /// all-or-nothing.
    pub fn is_cross_discipline(&self) -> bool {
        self.disciplines().len() > 1
    }

    /// The field name this edit writes, for [`Change::field`].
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

/// One typed field change, as the Inspector shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// The object whose field changes.
    pub object: ObjectRef,
    /// The field name.
    pub field: &'static str,
    /// The value before, with its unit.
    pub from: Option<Quantity>,
    /// The value after, with its unit.
    pub to: Option<Quantity>,
}

/// What previewing an edit answers, and the token [`Session::apply`] must match.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    /// The saved revision the draft is based on.
    pub base: Option<RevisionId>,
    /// The draft generation this preview was built at.
    pub generation: Generation,
    /// The token `apply` must match. Issued per preview and consumed once: the generation alone
    /// cannot tell two previews of the same generation apart, and applying a preview twice would
    /// be an edit nobody previewed.
    pub token: u64,
    /// The objects this edit targets.
    pub targets: Vec<ObjectRef>,
    /// The typed changes it makes.
    pub changes: Vec<Change>,
    /// The sources whose bytes this edit restages.
    pub sources: Vec<String>,
    /// The results this edit makes stale, transitively.
    pub stale: Vec<ObjectRef>,
    /// The checks that apply to what it touches.
    pub findings: Vec<Finding>,
    /// Why it may not apply as it stands.
    pub conflicts: Vec<Conflict>,
}

impl Preview {
    /// Whether this preview can be applied as it stands.
    pub fn is_clean(&self) -> bool {
        self.conflicts.is_empty()
    }
}

/// What applying an edit changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Applied {
    /// The draft generation after the edit.
    pub generation: Generation,
    /// The objects whose fields changed.
    pub changed: Vec<ObjectRef>,
    /// The results this edit made stale, transitively.
    pub stale: Vec<ObjectRef>,
}

/// Why an edit or a save may not proceed.
#[derive(Clone, Debug, PartialEq)]
pub enum Conflict {
    /// The preview read a field another edit has written since.
    Stale {
        /// The object whose field moved.
        object: ObjectRef,
        /// What to re-read before previewing again.
        rebase: String,
    },
    /// The destination holds the same project and revision with different content.
    Destination {
        /// The project both hold.
        project: ProjectId,
        /// The revision both claim.
        revision: RevisionId,
        /// The digest actually found at the destination.
        digest: String,
    },
    /// Another program changed a source on disk since it was opened.
    External {
        /// The source that moved.
        source: String,
        /// The digest it was opened at.
        base_digest: String,
        /// The digest it carries now.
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

/// What the session holds between a preview and its application.
pub(super) struct PendingEdit {
    /// Direct staging and imported files can change the read set without
    /// issuing a drawing edit. Bind the preview to the same source graph.
    pub(super) snapshot: RevisionId,
    /// The exact ops previewed, including the intervals derived from an observation.
    pub(super) scene: Vec<DocOp>,
    /// The edit itself, kept so `apply` publishes exactly what was previewed.
    pub(super) edit: Edit,
    /// The generation it was built at.
    pub(super) generation: Generation,
    /// The sources it restages, with their new bytes.
    pub(super) bytes: BTreeMap<String, Staged>,
    /// The untouched editor seed replaced by this conversion, if renamed.
    pub(super) retired: Vec<String>,
    /// The digest each affected source carried when the preview read it.
    pub(super) base: BTreeMap<String, String>,
    /// The objects it targets.
    pub(super) targets: Vec<ObjectRef>,
    /// The results it makes stale.
    pub(super) stale: Vec<ObjectRef>,
}

/// What undoing one applied edit restores.
pub(super) struct Undoable {
    /// What the edit reported when it applied.
    pub(super) applied: Applied,
    /// The previous staged bytes of every source it touched; `None` for one it created.
    pub(super) before: BTreeMap<String, Option<Staged>>,
    /// Guard historical comparisons against a later direct replacement.
    after: BTreeMap<String, (Role, String, Option<String>)>,
    /// The edit itself, so redo republishes the same thing.
    pub(super) edit: Edit,
    /// The scene ops the next undo or redo publishes: the inverses of what last applied.
    pub(super) scene: Vec<DocOp>,
}

impl Undoable {
    fn identity(file: &Staged) -> (Role, String, Option<String>) {
        (file.role, file.digest.clone(), file.basis.clone())
    }

    pub(super) fn holds(&self, path: &str, current: Option<&Staged>) -> bool {
        self.after.get(path) == current.map(Self::identity).as_ref()
    }
}

/// Shared by direct drawings and queued edits recovered from disk.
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
    /// Preview an edit.
    ///
    /// Returns the affected sources, checks and conflicts, and a token that
    /// [`Session::apply`] must match. Nothing is published and nothing is staged: the bytes are
    /// computed and held aside until the matching `apply`.
    pub fn preview(&self, edit: &Edit) -> Result<Preview, Error> {
        self.preview_sources(edit, Vec::new())
    }

    /// Only a fresh schema 1 conversion can retire the editor's exact
    /// blank project. A same-name conversion writes those paths in place.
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
        // The scene ops are checked against a copy of the document, as one unit: an op the
        // document refuses is named here, before anything is issued. The design as the edit
        // leaves it must be valid whole and encodable, and its source is restaged with it.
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
            // Guard even an unobserved placement, including a Place inside a batch.
            // Calibration, wear and ratings can still be edited independently.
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
        // A source this installation can only preserve is never rewritten by an edit, whichever
        // writer produced the bytes. That is a file a known family declares read-only — a newer
        // version, an unknown schema, an unsupported construct — and an unfamiliar file whose own
        // discipline has no editor installed here. The boundary is named, not crossed. The one
        // exception is an unfamiliar file whose whole new text an editor of text supplies
        // (`Edit::Source`): nothing here rewrites bytes it does not understand.
        let whole = whole_sources(edit);
        for (path, next) in &bytes {
            if next.role == Role::Evidence || self.staged.get(path).is_some_and(|m|m.role==Role::Evidence) {
                return Err(Error::Refused(format!("{path} is physical evidence. Record a new observation instead.")));
            }
            crate::fmi::package::admit(self, path, &next.bytes, next.role, Some(&bytes))?;
            let Some(staged) = self.staged.get(path) else {
                continue;
            };
            if whole.contains(path.as_str()) && self.registry.handler(path).is_none() {
                continue;
            }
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
        // Exactly the sources this edit restages, and nothing else: an edit of the board must not
        // be allowed to claim the sheet changed merely because they share a directory.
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
                snapshot: super::revision_of(&self.project, &self.entry, &self.staged),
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

    /// Apply a matching preview as ONE guarded journal edit.
    ///
    /// A stale preview is refused with how to rebase it. A cross-discipline batch is all or
    /// nothing: the bytes of every discipline are staged together and the one guarded edit either
    /// lands or does not.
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
        if pending.snapshot != super::revision_of(&self.project, &self.entry, &self.staged) {
            return Err(Error::Refused(
                "The staged sources changed after this preview. Preview the edit again.".into(),
            ));
        }
        self.publish(pending)
    }

    /// Undo the complete edit: restore every source it touched and publish one guarded edit.
    pub fn undo(&mut self) -> Result<Applied, Error> {
        if self.undo.last().is_some_and(|last| matches!(last.edit, Edit::Stock(_))) {
            return Err(Error::Refused("Undo cannot reverse a confirmed physical cut".into()));
        }
        // Keep the boundary on the stack. Repeated Undo cannot reach a pre-exchange scene.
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

    /// Redo the complete edit that was last undone.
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

    /// The writer registered for one family, in this session.
    ///
    /// A family whose writer is a discipline's installed writer is writable only once that
    /// writer is installed; a family nothing in this build writes is never writable. Either way
    /// the refusal names the family and why its files stay exactly as they are.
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

    /// Refuse new bytes for `path` unless one of `by` is the writer registered for its family,
    /// or, for a path no family claims, the installed writer of the path's own discipline.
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

    /// The refusal for an edit no installed writer can write, naming the families that stay
    /// read-only.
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

    /// Stage the pending bytes and publish one guarded journal edit.
    fn publish(&mut self, pending: PendingEdit) -> Result<Applied, Error> {
        // A recovered draft can restart the in-memory generation. Journal
        // request IDs must stay unique across that boundary (including undo).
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
        // The scene ops and the bytes of every source they restage, in one journal record.
        let mut members = self.journal_members(
            pending
                .bytes
                .iter()
                .map(|(path, staged)| (path.as_str(), Some(staged)))
                .chain(pending.retired.iter().map(|path| (path.as_str(), None))),
        )?;
        // The journal requires one strictly ordered change set. A retired
        // sheet can sort before, between or after the replacement files.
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

    /// Restore the staged bytes an undoable recorded, as one guarded journal edit.
    ///
    /// The swap is two-way: what the sources held before this call becomes what the next call
    /// restores, so undo and redo alternate over the same record and each replays the complete
    /// edit rather than reapplying one half of it.
    fn restore(&mut self, undoable: &mut Undoable) -> Result<Applied, Error> {
        for path in undoable.before.keys() {
            if !undoable.holds(path, self.staged.get(path)) {
                return Err(Error::Refused(format!(
                    "{path} changed outside this edit. Preserve its current revision before undoing or redoing."
                )));
            }
        }
        // The journal takes the scene ops and the restored files first; nothing is restaged and
        // the undo record is unchanged if it refuses them.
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
        // The scene ops that undo what last applied; their own inverses redo it next time.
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
        // Swap only after the journal has committed. The next guard must see
        // the exact restored state, including absence when undoing a creation.
        undoable.after.clear();
        for (path, previous) in &mut undoable.before {
            *previous = match previous.take() {
                Some(staged) => {
                    undoable.after.insert(path.clone(), Undoable::identity(&staged));
                    self.replace_staged(path, staged)
                }
                None => self.drop_staged(path),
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

    /// The new bytes of every source this edit restages.
    ///
    /// All or nothing: if any part of a batch cannot be composed, nothing is. Every KiCad edit in
    /// the whole tree is gathered first and staged in one call, because the codec compares a
    /// multi-file change set against its intent as a unit and refuses the whole set on any
    /// mismatch — staging them one at a time would let a later edit overwrite an earlier one.
    pub(super) fn compose(&self, edit: &Edit) -> Result<BTreeMap<String, Staged>, Error> {
        let mut out = BTreeMap::new();
        let mut kicad = Vec::new();
        collect_kicad(edit, &mut kicad);
        if !kicad.is_empty() {
            self.compose_kicad(&kicad, &mut out)?;
        }
        self.compose_into(edit, &mut out)?;
        // A renamed sheet reference renames its rows of the contact table in the same edit, by
        // symbol UUID (`bench::follow_renames`), wherever the bench's writer is installed.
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

    /// Stage one KiCad change set through the codec, keyed back to package-relative paths.
    ///
    /// The codec addresses files by their name inside the KiCad project; a package addresses them
    /// under `electronics/`. The mapping is this function and nowhere else.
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
                // An earlier change of the same batch is built on, not overwritten.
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
                // An earlier change of the same batch is built on, not overwritten.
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
                // An earlier change of the same batch is built on, not overwritten.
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
                // The scene's file is written from the design's own ops; text cannot move it.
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
                // A family that claims the path keeps a file it cannot write as it arrived, and
                // takes only bytes it reads.
                if self.registry.handler(path).is_some() {
                    if let Support::ReadOnly { reason } =
                        self.registry.support(path, &current.bytes)
                    {
                        return Err(Error::Unsupported {
                            what: path.clone(),
                            reason,
                        });
                    }
                    self.registry.validate(path, bytes)?;
                }
                self.kept_part_vouches(path, bytes, out)?;
                out.insert(path.clone(), Staged::new(bytes.clone(), Role::Source));
                Ok(())
            }
            // Already staged as one change set by [`Session::compose_kicad`].
            Edit::Sheet(_) => Ok(()),
            // The scene's ops travel in the journal edit itself; its source is encoded at preview
            // from the design they leave, once for the whole tree.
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
            // Every other variant carries a discipline's own typed change. The discipline owns the
            // transformation of its own source and registers it with
            // [`Session::install_writer`]. With no writer installed the edit is refused, naming
            // the families that stay read-only: the session will not claim a source changed when
            // it cannot say how, and will not publish an edit that changes no byte.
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
                // Any installed writer of a discipline this edit spans may produce the bytes of
                // a family registered to one of those disciplines, and nothing else.
                let allowed: Vec<FamilyWriter> = installed
                    .iter()
                    .map(|discipline| FamilyWriter::Installed(*discipline))
                    .collect();
                // A writer reads the sources as the earlier parts of this edit leave them, so two
                // changes of one file in one batch compose instead of the later one dropping the
                // earlier.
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

    /// A whole-source edit of a path this revision does not carry yet: a new member.
    ///
    /// It is created only where this build knows what the file is — a registered family claims
    /// the path, holds it as a source, reads the bytes and can write them — and the path is in
    /// the package's own normal form, so the member's name is exactly the one the archive keeps.
    /// An unclaimed path stays refused: an editor of text never invents a member no reader owns.
    /// Undo removes the member again, because what it held before the edit was nothing.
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

    /// A kept part stays whole: each 3D or SPICE file in its folder is one its part's pinned
    /// closure packs. The part's fork (else its closure), as this edit leaves the folder, must
    /// record each attached file's SHA-256 for that kind of artifact ([`crate::parts::vouched`]),
    /// so adding a file nothing vouches for is refused, and so is a new closure or fork that no
    /// longer packs a file already kept. Any path outside `electronics/parts/` passes untouched.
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
        // The folder as this edit leaves it: kept members, then this edit's, then this file.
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

    /// The inventory and decision bytes one dependency change produces.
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
        // Preserve all decisions from earlier edits in the same transaction,
        // including changes to permissions and invalidation edges.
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

    /// The objects an edit targets.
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
                        // A canvas link or a calibration belongs to the document, not an object.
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

    /// What to re-read before previewing again.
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

/// Every scene op in the tree, in order: the ops of the one journal edit.
/// The paths an edit replaces as whole text, through every batch.
fn whole_sources(edit: &Edit) -> BTreeSet<&str> {
    match edit {
        Edit::Source { path, .. } => BTreeSet::from([path.as_str()]),
        Edit::Batch(edits) => edits.iter().flat_map(whole_sources).collect(),
        _ => BTreeSet::new(),
    }
}

fn scene_ops(edit: &Edit) -> Vec<DocOp> {
    match edit {
        Edit::Scene(ops) => ops.clone(),
        Edit::Batch(edits) => edits.iter().flat_map(scene_ops).collect(),
        _ => Vec::new(),
    }
}

/// Gather every KiCad edit in the tree, in order.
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

/// Whether one project-relative name is an s-expression source the KiCad codec parses.
///
/// `.kicad_pro` is JSON and is edited through its own reader, so it is deliberately absent.
fn is_kicad_source(name: &str) -> bool {
    name.ends_with(".kicad_sch")
        || name.ends_with(".kicad_pcb")
        || name.ends_with(".kicad_sym")
        || name.ends_with(".kicad_mod")
        || name.ends_with("sym-lib-table")
        || name.ends_with("fp-lib-table")
}
