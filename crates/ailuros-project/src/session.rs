mod board;
mod consumers;
mod derivation;
mod drafts;
mod drawings;
mod edit;
mod history;
mod impact;
pub use impact::SourceEdit;
mod implementations;
mod kicad_capture;
mod reproduction;
mod recipient;
mod save;
mod status;
mod terminals;
use terminals::sheet_member;
mod work;

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;

use lince_ailuros_package::manifest::Role;
use lince_ailuros_package::read::{self, Package};
use lince_ailuros_package::{Limits, PackagePath};
use lince_incremental::digest::Content;
use lince_incremental::{ContentHasher, Cx, Engine, Rules, Stats};
use lince_journal::model::accept::{Guard, Shared};
use lince_journal::model::chunks::DirChunks;
use lince_journal::model::codec::Edit as JournalEdit;
use lince_journal::model::overlay::{Kind, Overlay};
use lince_journal::model::sources::{self as blobs, SourceChange};
use lince_journal::model::store::ModelStore;
use lince_journal::storage::DirStorage;
use lince_scene::doc::Document;

use crate::check::{Counts, Finding, Report, Severity};
use crate::dependencies::{Phase, Review};
use crate::jobs::{self, Jobs, Ledger, Plan, Reply, Running, Tool};
use crate::objects::{Discipline, Link, ObjectKey, ObjectRef, Quantity, Resolved, directory};
use crate::sources::{Registry, Support};
use crate::{Error, Generation, ProjectId, RevisionId};

pub use board::{BoardPlan, MAX_PLACEMENTS, PlannedPlacement, Unplaced};
pub use consumers::{Evidence, Inspection, Local, Reads, Started};
pub use drafts::{Alternatives, Head, PendingSave, Recovered};
pub use edit::{Applied, Change, Conflict, Edit, Preview, Writer};
pub use history::{ReadOnly, restore_from};
pub use implementations::Implementation;
pub use kicad_capture::{Capture, Captured, CapturedKind, KICAD_DIRECTORY, LeftOut, MAX_LISTED};
pub use reproduction::{Purchased, Repeat, Reproduction, jobs_for};
pub use save::{
    Expectation, Handoff, OperationCheck, Prepared, Receipt, Recipient, Reconciled, SaveOutcome,
};
pub use status::{Published, SaveState, SelectedSource};
pub use work::{Work, WorkState};

const FACT_DOMAIN: &str = "lince-ailuros-project 2026-12-16 source fact";
const REVISION_DOMAIN: &str = "lince-ailuros-project 2026-12-16 revision";

const SOURCE_VALID_PASSED: &str = "sources.valid.passed";
const SOURCE_VALID_FAILED: &str = "sources.valid.failed";
const SOURCE_FAMILIAR_PASSED: &str = "sources.familiar.passed";
const SOURCE_FAMILIAR_INCONCLUSIVE: &str = "sources.familiar.inconclusive";
const SOURCE_WRITABLE_PASSED: &str = "sources.writable.passed";
const SOURCE_WRITABLE_BLOCKED: &str = "sources.writable.blocked";
const RESULTS_CURRENT_PASSED: &str = "results.current.passed";
const RESULTS_CURRENT_UNRUN: &str = "results.current.unrun";
const DEPENDENCIES_ADOPTION_PASSED: &str = "dependencies.adoption.passed";
const DEPENDENCIES_ADOPTION_BLOCKED: &str = "dependencies.adoption.blocked";
const CAPABILITY_PRESENT_PASSED: &str = "capability.present.passed";
const CAPABILITY_PRESENT_UNRUN: &str = "capability.present.unrun";

#[derive(Clone, Debug, PartialEq)]
pub struct Capability {
    pub id: &'static str,
    pub available: bool,
    pub reason: Option<String>,
}

impl Capability {
    pub fn available(id: &'static str) -> Capability {
        Capability {
            id,
            available: true,
            reason: None,
        }
    }

    pub fn unavailable(id: &'static str, reason: impl Into<String>) -> Capability {
        Capability {
            id,
            available: false,
            reason: Some(reason.into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Opened {
    pub project: ProjectId,
    pub base: Option<RevisionId>,
    pub generation: Generation,
    pub display: String,
    pub capabilities: Vec<Capability>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seed {
    Component,
    Sheet,
    Protoboard,
    Part,
    Assembly,
    Experiment,
}

impl Seed {
    pub fn editor(self) -> &'static str {
        match self {
            Seed::Component => "editor.kicad-symbol-library",
            Seed::Sheet => "editor.kicad-sheet",
            Seed::Protoboard => "editor.bench-layout",
            Seed::Part => "editor.mechanical-features",
            Seed::Assembly => "editor.assembly-bindings",
            Seed::Experiment => "editor.experiment-recipe",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecipientCopy {
    pub members: BTreeMap<String, Staged>,
    pub withheld: Vec<(String, String)>,
    pub broken: Vec<String>,
    pub derived_review: BTreeMap<String, String>,
    pub omitted_results: std::collections::BTreeSet<String>,
    pub refusals: Vec<String>,
    pub needs_review: Vec<String>,
    pub notices: Vec<crate::dependencies::Obligation>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    pub bytes: Vec<u8>,
    pub role: Role,
    pub inputs: Vec<String>,
    pub producer: Option<String>,
    pub digest: String,
    pub(super) basis: Option<String>,
}

impl Staged {
    pub fn new(bytes: Vec<u8>, role: Role) -> Staged {
        let digest = sha256_hex(&bytes);
        Staged {
            bytes,
            role,
            inputs: Vec::new(),
            producer: None,
            basis: None,
            digest,
        }
    }

    pub fn derived(bytes: Vec<u8>, inputs: Vec<String>, producer: String) -> Staged {
        let digest = sha256_hex(&bytes);
        Staged {
            bytes,
            role: Role::Derived,
            inputs,
            producer: Some(producer),
            basis: None,
            digest,
        }
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    lince_ailuros_package::read::sha256_hex(bytes)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Inventory {
    pub project: ProjectId,
    pub revision: RevisionId,
    pub format_version: u64,
    pub entry: String,
    pub files: Vec<Listed>,
    pub dependencies: Vec<String>,
    pub verified: bool,
    pub unavailable: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub path: String,
    pub role: Role,
    pub digest: String,
    pub inputs: Vec<String>,
    pub producer: Option<String>,
    pub family: Option<&'static str>,
}

pub struct View {
    changes: Receiver<Shared>,
    views: Arc<AtomicUsize>,
}

impl View {
    pub fn changes(&self) -> &Receiver<Shared> {
        &self.changes
    }

    pub fn release(self) {
        drop(self);
    }
}

impl Drop for View {
    fn drop(&mut self) {
        self.views.fetch_sub(1, Ordering::SeqCst);
    }
}

impl fmt::Debug for View {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("View")
            .field("views", &self.views.load(Ordering::SeqCst))
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact(pub String);

impl Content for Fact {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.str(&self.0);
    }
}

#[derive(Clone, Debug, Default)]
pub struct Facts {
    deps: BTreeMap<u32, Vec<u32>>,
}

impl Rules for Facts {
    type Input = u32;
    type Query = u32;
    type Value = Fact;

    fn compute(&self, query: u32, cx: &mut Cx<'_, Self>) -> Fact {
        let mut hasher = ContentHasher::new(FACT_DOMAIN);
        let slots = self.deps.get(&query).cloned().unwrap_or_default();
        hasher.u64(slots.len() as u64);
        for slot in slots {
            match cx.input(slot) {
                Some(Fact(digest)) => hasher.str(&digest),
                None => hasher.str(""),
            };
        }
        Fact(hasher.finish().to_hex())
    }
}

#[derive(Clone, Debug)]
struct Tracked {
    query: u32,
    read: BTreeMap<String, String>,
    derived: BTreeMap<String,String>,
    frozen: String,
    experiment: String,
    fields: BTreeMap<ObjectRef, String>,
    consumes: BTreeSet<ObjectRef>,
    delivery: bool,
}

fn fact_of(read: &BTreeMap<String, String>) -> String {
    let mut hasher = ContentHasher::new(FACT_DOMAIN);
    hasher.u64(read.len() as u64);
    for digest in read.values() {
        hasher.str(digest);
    }
    hasher.finish().to_hex()
}

pub struct Session {
    project: ProjectId,
    display: String,
    base: Option<RevisionId>,
    exported: Option<RevisionId>,
    exported_members: BTreeMap<String, Staged>,
    generation: Generation,
    capabilities: Vec<Capability>,
    job_providers: BTreeMap<jobs::JobKind, String>,
    store: ModelStore<DirStorage, DirChunks>,
    draft: Overlay,
    home: PathBuf,
    owns_home: bool,
    limits: Limits,
    registry: Registry,
    review: Review,
    staged: BTreeMap<String, Staged>,
    member_version: u64,
    preview_revision: OnceCell<RevisionId>,
    drawings: drawings::Drawings,
    entry: String,
    ledger: Ledger,
    views: Arc<AtomicUsize>,
    pending: RefCell<BTreeMap<u64, edit::PendingEdit>>,
    next_token: Cell<u64>,
    engine: Engine<Facts>,
    facts: Facts,
    slots: BTreeMap<String, u32>,
    next_slot: u32,
    tracked: BTreeMap<ObjectRef, Tracked>,
    runs: BTreeMap<u64, Evidence>,
    specs: BTreeMap<u64, jobs::JobSpec>,
    failed: BTreeMap<ObjectRef, String>,
    stopped: BTreeMap<ObjectRef, jobs::JobSpec>,
    evidence: BTreeMap<ObjectRef, Evidence>,
    undo: Vec<edit::Undoable>,
    redo: Vec<edit::Undoable>,
    pending_receipt: Option<Receipt>,
    prepared: Option<(Receipt, RevisionId, BTreeMap<String, Staged>,
        Result<(), Vec<crate::dependencies::Blocked>>)>,
    history: Vec<RevisionId>,
    origin: Option<(ProjectId, RevisionId)>,
    writers: BTreeMap<Discipline, Writer>,
    saved: BTreeMap<String, drafts::SavedRevision>,
    exported_at: Option<u64>,
    prepared_at: Option<u64>,
    pending_save: Option<PendingSave>,
    unreconciled: bool,
}

impl Session {
    pub fn new_project(name: &str, first: Seed) -> Result<(Session, Opened), Error> {
        Self::start_in(None, name, first, false)
    }

    pub fn new_project_in(
        home: &Path,
        name: &str,
        first: Seed,
    ) -> Result<(Session, Opened), Error> {
        Self::start_in(Some(home), name, first, false)
    }

    pub fn new_for_editor(
        home: Option<&Path>,
        name: &str,
        first: Seed,
    ) -> Result<(Session, Opened), Error> {
        Self::start_in(home, name, first, first == Seed::Protoboard)
    }

    pub(crate) fn blank_bench_circuit(&self) -> Option<[String; 2]> {
        if self.entry() != "bench/layout.json" {
            return None;
        }
        let name = &self.project().0;
        let sheet = format!("electronics/{name}.kicad_sch");
        let root = lince_ecad::kicad::sheet::SheetFile::parse(&sheet, self.bytes_of(&sheet)?).ok()?;
        let files = lince_ecad::kicad::sheet::blank_files_for_root(name, root.uuid()).ok()?;
        let (_, mut seed) = seed_sources(name, Seed::Protoboard).ok()?;
        seed.extend(files.into_iter().map(|(p, bytes)| (format!("electronics/{p}"), bytes)));
        let current = self.sources().iter().filter(|(p, _)| {
            p.starts_with("bench/") || p.starts_with("electronics/")
        });
        if current.count() != seed.len() || !seed.iter().all(|(path, bytes)| {
            self.sources().get(path).is_some_and(|m| m.role == Role::Source && &m.bytes == bytes)
        }) {
            return None;
        }
        Some([format!("electronics/{name}.kicad_pro"), sheet])
    }

    fn start_in(
        home: Option<&Path>,
        name: &str,
        first: Seed,
        with_circuit: bool,
    ) -> Result<(Session, Opened), Error> {
        if name.trim().is_empty() {
            return Err(Error::Refused("a project needs a name".to_owned()));
        }
        let owns_home = home.is_none();
        let dir = match home {
            Some(home) => home.to_owned(),
            None => scratch_home(name)?,
        };
        let mut session = Session::empty(
            ProjectId(name.to_owned()),
            name,
            &dir,
            Limits::DEFAULT,
            Document::new(),
        )?;
        session.owns_home = owns_home;
        let (entry, mut members) = seed_sources(name, first)?;
        if with_circuit {
            members.extend(seed_sources(name, Seed::Sheet)?.1);
        }
        for (path, bytes) in members {
            session.put_staged(&path, Staged::new(bytes, Role::Source));
        }
        session.entry = entry;
        session.capabilities = default_capabilities(&session.registry);
        session.journal_staged("new")?;
        session.write_state()?;
        let opened = session.opened();
        Ok((session, opened))
    }

    pub fn open(source: &mut dyn read::Source, limits: Limits) -> Result<(Session, Opened), Error> {
        Self::open_snapshot(None, source, limits)
    }

    pub fn open_in(
        home: &Path,
        source: &mut dyn read::Source,
        limits: Limits,
    ) -> Result<(Session, Opened), Error> {
        Self::open_snapshot(Some(home), source, limits)
    }

    fn open_snapshot(
        home: Option<&Path>,
        source: &mut dyn read::Source,
        limits: Limits,
    ) -> Result<(Session, Opened), Error> {
        let (manifest, contents) = Package::read_verified(source, limits)?;
        let project = ProjectId(manifest.project.clone());
        let revision = RevisionId(manifest.revision);
        let registry = Registry::standard();
        let document = match manifest.files.iter().zip(&contents)
            .find(|(file, _)| file.path.as_str() == crate::scene::PATH)
        {
            Some((_, bytes)) if registry.support(crate::scene::PATH, bytes).writable() => {
                crate::scene::read(bytes)?
            }
            _ => Document::new(),
        };
        let dir = match home {
            Some(home) => home.to_owned(),
            None => scratch_home(&manifest.project)?,
        };
        let mut session = Session::empty(project, &manifest.project, &dir, limits, document)?;
        session.owns_home = home.is_none();
        for (file, bytes) in manifest.files.into_iter().zip(contents) {
            let staged = Staged {
                digest: file.sha256,
                basis: None,
                bytes,
                role: file.role,
                inputs: file.inputs.unwrap_or_default().iter()
                    .map(|input| input.as_str().to_owned())
                    .collect(),
                producer: file.producer,
            };
            session.put_staged(file.path.as_str(), staged);
        }
        session.check_observations()?;
        session.entry = manifest.entry.as_str().to_owned();
        session.verify_revision(&revision)?;
        derivation::restore(&mut session.staged)?;
        session.preview_revision.take();
        session.journal_staged("open")?;
        session.base = Some(revision.clone());
        session.exported = Some(revision.clone());
        session.history = vec![revision.clone()];
        let members = session.staged.clone();
        let journaled = session.store.source_files()?;
        session.record_saved(&revision, &members, &journaled)?;
        session.exported_members = members;
        session.exported_at = Some(session.store.seen());
        session.write_state()?;
        session.review = session.rebuild_review();
        session.capabilities = default_capabilities(&session.registry);
        let derived: Vec<(String, BTreeMap<String, String>)> = session
            .staged
            .iter()
            .filter(|(_, staged)| staged.role == Role::Derived)
            .map(|(path, staged)| {
                let read = staged
                    .inputs
                    .iter()
                    .filter_map(|input| {
                        session
                            .staged
                            .get(input)
                            .map(|source| (input.clone(), source.digest.clone()))
                    })
                    .collect();
                (path.clone(), read)
            })
            .collect();
        for (path, read) in derived {
            session.track_result(&path, read)?;
        }
        let opened = session.opened();
        Ok((session, opened))
    }

    pub fn inspect(source: &mut dyn read::Source, limits: Limits) -> Result<Inventory, Error> {
        let registry = Registry::standard();
        let mut verified = true;
        let mut files = Vec::new();
        let mut unavailable = Vec::new();
        let mut inventory = None;
        let package = Package::preview(source, limits, |file, bytes, matches| {
            let path = file.path.as_str().to_owned();
            verified &= matches;
            if !matches {
                unavailable.push(format!("{path} does not match its declared digest"));
            }
            if path == "requirements/dependencies.json" {
                inventory = Some(lince_ailuros_package::Inventory::from_json(bytes));
            }
            let family = registry.family_of(&path);
            match family {
                None => unavailable.push(format!(
                    "{path} belongs to no known source family and opens read-only"
                )),
                Some(family) => {
                    if let Support::ReadOnly { reason } = registry.support(&path, bytes) {
                        unavailable.push(format!(
                            "{path} is a {family} file this build only reads: {reason}; \
                             kept intact, read-only"
                        ));
                    }
                }
            }
            files.push(Listed {
                path,
                role: file.role,
                digest: file.sha256.clone(),
                inputs: file
                    .inputs
                    .clone()
                    .unwrap_or_default()
                    .iter()
                    .map(|input| input.as_str().to_owned())
                    .collect(),
                producer: file.producer.clone(),
                family,
            });
        })?;
        let format_version = package.manifest().version;
        let mut dependencies = Vec::new();
        if let Some(inventory) = inventory {
            for item in inventory?.items {
                if !item.included {
                    unavailable.push(format!(
                        "{} {} ({}) is not included and must be supplied for: {}",
                        item.id, item.revision, item.kind, item.affects.join(", ")
                    ));
                }
                dependencies.push(item.id);
            }
        }
        Ok(Inventory {
            project: ProjectId(package.manifest().project.clone()),
            revision: RevisionId(package.manifest().revision.clone()),
            format_version,
            entry: package.entry().as_str().to_owned(),
            files,
            dependencies,
            verified,
            unavailable,
        })
    }

    pub fn verified_review(&self) -> crate::dependencies::Review {
        self.review.verified_for(self, |evidence| self.evidence_holds(evidence))
    }

    pub fn recipient_copy(&self) -> RecipientCopy {
        self.recipient_with_tools(false)
    }

    pub fn recipient_with_tools(&self, bundle: bool) -> RecipientCopy {
        use crate::dependencies::Purpose;
        let verified = self.verified_review();
        let shared = verified.for_recipient(if bundle { Purpose::Bundle } else { Purpose::Project });
        self.recipient_projection(bundle, true, &verified, shared)
    }

    fn recipient_projection(
        &self,
        bundle: bool,
        local_libraries: bool,
        verified: &Review,
        shared: crate::dependencies::Shared,
    ) -> RecipientCopy {
        let restricted = crate::silicon::sharing::Restrictions::of(self);
        let component_assets = recipient::component_restrictions(self);
        let mut copy = RecipientCopy::default();
        copy.needs_review.extend(restricted.operations);
        for (path, staged) in &self.staged {
            let mut permitted = true;
            for item in verified.withheld_by(path, &staged.digest, &shared) {
                permitted = false;
                copy.withheld.push((path.clone(), item.to_owned()));
                copy.needs_review
                    .extend(self.review.operations(item).into_iter().map(str::to_owned));
            }
            if permitted && let Some(reason) = component_assets.get(path) {
                permitted = false;
                copy.withheld.push((path.clone(), (*reason).to_owned()));
                copy.needs_review.push(format!("review component terms for {path}"));
            }
            if permitted && !local_libraries && path.starts_with("electronics/_personal/") {
                permitted = false;
                copy.withheld.push((path.clone(), "personal library".into()));
            }
            if permitted && let Some(reason) = recipient::guard(path, staged, verified, bundle) {
                permitted = false;
                copy.withheld.push((path.clone(), reason.into()));
                copy.needs_review.push(format!("review {path} before sharing"));
            }
            if permitted && crate::fmi::package::is_fmu(path)
                && !crate::fmi::package::shareable(self, path, staged) {
                permitted = false;
                let id = crate::fmi::package::id(&staged.digest);
                copy.needs_review.extend(self.review.operations(&id).into_iter().map(str::to_owned));
                copy.withheld.push((path.clone(), id));
            }
            if let Some(item) = restricted.paths.get(path) {
                if permitted {
                    copy.withheld.push((path.clone(), item.clone()));
                }
                permitted = false;
                for input in &staged.inputs {
                    if restricted.paths.contains_key(input) {
                        copy.broken.push(format!("{path} was made from withheld {input}"));
                    }
                }
            }
            if permitted && path.starts_with(crate::silicon::sharing::RELEASE) {
                let allowed = crate::silicon::sharing::allow(self, path, &staged.bytes, &staged.inputs);
                if allowed.is_err() || staged.producer.as_deref() != Some(crate::silicon::submission::RELEASE_TOOL) {
                    permitted = false;
                    copy.withheld.push((path.clone(), allowed.err().unwrap_or_else(|| "Unverified submission producer".into())));
                    copy.needs_review.push("silicon.submission".into());
                }
            }
            if permitted {
                copy.members.insert(path.clone(), staged.clone());
            }
        }
        copy.notices = shared.notices;
        if let Err(e) = copy.prepare(self, verified, &shared.excluded) {
            copy.notices.clear();
            copy.refusals.push(format!("Recipient inventory · {e}"));
        }
        for (path, staged) in &copy.members {
            for input in &staged.inputs {
                if !copy.members.contains_key(input) {
                    copy.refusals.push(format!(
                        "{path} was made from {input}, which this copy withholds"
                    ));
                }
            }
            if let Err(why) = self.registry.validate(path, &staged.bytes) {
                copy.refusals.push(format!("{path}: {why}"));
            }
        }
        copy.broken.extend(copy.refusals.iter().cloned());
        copy.needs_review.extend(shared.needs_review);
        copy.needs_review.sort();
        copy.needs_review.dedup();
        copy
    }

    fn evidence_holds(&self, evidence: &ObjectRef) -> bool {
        if evidence.project != self.project {
            return false;
        }
        match &evidence.key {
            ObjectKey::Source { path } => self.staged.contains_key(path),
            ObjectKey::Result { .. } => self.evidence.get(evidence).is_some_and(|ran| {
                self.evidence_is_current(ran) && self.ledger.current(&ran.target) == Some(evidence)
            }),
            ObjectKey::Dependency { id } => self.review.items().contains(&id.as_str()),
            _ => self.resolve(evidence).is_ok(),
        }
    }

    pub fn read_only_members(&self) -> Vec<(String, String)> {
        self.staged
            .iter()
            .filter(|(path, _)| self.registry.handler(path).is_some())
            .filter_map(|(path, staged)| match self.registry.support(path, &staged.bytes) {
                Support::ReadOnly { reason } => Some((path.clone(), reason)),
                Support::Writable => None,
            })
            .collect()
    }

    pub fn conflict_with(&self, other: &Inventory) -> Option<Conflict> {
        if other.project != self.project {
            return None;
        }
        let differing = self.different_member(other)?;
        Some(Conflict::Destination {
            project: other.project.clone(),
            revision: other.revision.clone(),
            digest: format!("{differing} differs"),
        })
    }

    pub fn project(&self) -> &ProjectId {
        &self.project
    }

    pub fn base(&self) -> Option<&RevisionId> {
        self.base.as_ref()
    }

    pub fn exported(&self) -> Option<&RevisionId> {
        self.exported.as_ref()
    }

    pub fn generation(&self) -> Generation {
        self.generation
    }

    pub fn capabilities(&self) -> &[Capability] {
        &self.capabilities
    }

    pub fn set_capabilities(&mut self, capabilities: Vec<Capability>) {
        self.capabilities = capabilities;
        self.job_providers.clear();
    }

    pub fn offer(&mut self, jobs: &dyn Jobs) {
        for capability in jobs.capabilities() {
            if let Some(kind) = jobs::KINDS.into_iter().find(|kind| kind.id() == capability.id) {
                if let Some(key) = jobs.provider_key(kind) {
                    self.job_providers.insert(kind, key);
                } else {
                    self.job_providers.remove(&kind);
                }
            }
            match self
                .capabilities
                .iter_mut()
                .find(|existing| existing.id == capability.id)
            {
                Some(existing) => *existing = capability,
                None => self.capabilities.push(capability),
            }
        }
    }

    fn provider_changed(&self, spec: &jobs::JobSpec) -> bool {
        spec.settings.get("_provider").and_then(serde_json::Value::as_str)
            != self.job_providers.get(&spec.kind).map(String::as_str)
    }

    pub fn refresh_access(&mut self, runner: &dyn Jobs) -> Vec<(Running, Result<(), Error>)> {
        self.offer(runner);
        let withdrawn: Vec<_> = self.specs.iter()
            .filter(|(_, spec)| !self.has(spec.kind.id()) || self.provider_changed(spec))
            .map(|(&id, spec)| Running {
                id,
                kind: spec.kind,
                read_digest: spec.read_digest(),
            })
            .collect();
        withdrawn.into_iter().map(|running| {
            let stopped = self.stop_with(&running, runner);
            (running, stopped)
        }).collect()
    }

    pub fn has(&self, id: &str) -> bool {
        self.capabilities
            .iter()
            .any(|capability| capability.id == id && capability.available)
    }

    pub fn display(&self) -> &str {
        &self.display
    }

    pub fn opened(&self) -> Opened {
        Opened {
            project: self.project.clone(),
            base: self.base.clone(),
            generation: self.generation,
            display: self.display.clone(),
            capabilities: self.capabilities.clone(),
        }
    }

    pub fn attach(&mut self) -> View {
        self.views.fetch_add(1, Ordering::SeqCst);
        View {
            changes: self.store.subscribe(),
            views: Arc::clone(&self.views),
        }
    }

    pub fn views(&self) -> usize {
        self.views.load(Ordering::SeqCst)
    }

    pub fn traced_paths(&self) -> Vec<(String, crate::power::PathGraph)> {
        crate::power::saved::traced(self)
    }

    pub fn member_version(&self) -> u64 {
        self.member_version
    }

    pub fn sources(&self) -> &BTreeMap<String, Staged> {
        &self.staged
    }

    pub fn bytes_of(&self, path: &str) -> Option<&[u8]> {
        self.staged.get(path).map(|staged| staged.bytes.as_slice())
    }

    pub fn scene(&self) -> &Document {
        self.store.document()
    }

    pub fn requirements(&self) -> Result<crate::requirements::Requirements, Error> {
        crate::requirements::Requirements::read_or_empty(self.bytes_of(crate::requirements::PATH))
    }

    pub fn requirement_review(&self) -> Result<crate::requirements::Review, Error> {
        use crate::requirements::{Finding as Open, TraceKind};
        let set = self.requirements()?;
        let mut result = set.review(
            |object| self.resolve(object).is_ok(),
            |path| self.staged.contains_key(path),
        );
        for r in set.requirements.iter().filter(|r| r.method.needs_trial()) {
            let paths = r.evidence.iter().map(|e| e.path.as_str())
                .chain(r.traces.iter().filter(|t| t.kind == TraceKind::Trial)
                    .filter_map(|t| t.object.path())).collect::<BTreeSet<_>>();
            for path in paths {
                let Some(member) = self.staged.get(path) else { continue };
                if member.role == Role::Derived || !path.starts_with("evidence/") {
                    result.unknowns.push(Open {
                        requirement: r.id.clone(),
                        what: format!("{path} leaves the physical {} open", r.method.label()),
                    });
                }
            }
        }
        Ok(result)
    }

    pub fn entry(&self) -> &str {
        &self.entry
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    pub fn review(&self) -> &Review {
        &self.review
    }

    pub fn review_mut(&mut self) -> &mut Review {
        &mut self.review
    }

    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    pub fn read_set(&self) -> BTreeMap<String, String> {
        self.staged
            .iter()
            .map(|(path, staged)| (path.clone(), staged.digest.clone()))
            .collect()
    }

    pub fn matches_read_set(&self, expected: &BTreeMap<String, String>) -> bool {
        self.staged.len() == expected.len()
            && self.staged.iter().map(|(path, member)| (path, &member.digest)).eq(expected)
    }

    pub fn read_set_of(&self, discipline: Discipline) -> BTreeMap<String, String> {
        let prefix = directory(discipline);
        self.staged
            .iter()
            .filter(|(path, _)| path.starts_with(prefix))
            .map(|(path, staged)| (path.clone(), staged.digest.clone()))
            .collect()
    }

    pub fn resolve(&self, object: &ObjectRef) -> Result<Resolved, Error> {
        if object.project != self.project {
            return Err(Error::Unresolved(object.clone()));
        }
        match &object.key {
            ObjectKey::SheetPin { .. } => terminals::resolve(&self.staged, object, self.base.clone()),
            ObjectKey::Definition(revision) => {
                if !self.store.document().definitions.contains_key(revision) {
                    return Err(Error::Unresolved(object.clone()));
                }
                Ok(self.scene_resolved(object))
            }
            ObjectKey::Placement(slot) => {
                if !self.store.document().placements.contains_key(slot) {
                    return Err(Error::Unresolved(object.clone()));
                }
                Ok(self.scene_resolved(object))
            }
            ObjectKey::Unit { serial } => {
                let document = self.store.document();
                if document.history_of(serial).is_empty() {
                    return Err(Error::Unresolved(object.clone()));
                }
                let mut resolved = self.scene_resolved(object);
                resolved.links.push(match document.installed_at(serial) {
                    Some(slot) => Link::To {
                        relation: "installed at",
                        object: ObjectRef::new(
                            self.project.clone(),
                            Vec::new(),
                            Discipline::Assembly,
                            ObjectKey::Placement(slot),
                        )?,
                    },
                    None => Link::Missing {
                        relation: "installed at",
                        reason: format!("{serial} is installed nowhere now; its history is kept"),
                        editor: "assembly-scene",
                    },
                });
                Ok(resolved)
            }
            ObjectKey::Source { path } => {
                let staged = self
                    .staged
                    .get(path)
                    .ok_or_else(|| Error::Unresolved(object.clone()))?;
                let mut links = Vec::new();
                match self.registry.handler(path) {
                    Some(handler) => links.push(Link::To {
                        relation: "family",
                        object: ObjectRef::new(
                            self.project.clone(),
                            Vec::new(),
                            object.discipline,
                            ObjectKey::Source {
                                path: handler.family().directory.to_owned(),
                            },
                        )?,
                    }),
                    None => links.push(Link::Missing {
                        relation: "editor",
                        reason: format!(
                            "{path} belongs to no known source family, so it is kept intact and \
                             read-only"
                        ),
                        editor: "none",
                    }),
                }
                Ok(Resolved {
                    object: object.clone(),
                    revision: self.base.clone(),
                    kind: object.key.kind(),
                    value: Some(Quantity::displayed(
                        staged.bytes.len() as f64,
                        "B",
                        &format!("{} bytes", staged.bytes.len()),
                    )),
                    links,
                })
            }
            ObjectKey::Result { experiment, digest } => {
                let tracked = self
                    .tracked
                    .iter()
                    .find(|(_, tracked)| &tracked.experiment == experiment);
                let Some((target, _)) = tracked else {
                    return Err(Error::Unresolved(object.clone()));
                };
                let current = self.ledger.current(target);
                let is_current = current.is_some_and(|result| match &result.key {
                    ObjectKey::Result {
                        digest: current, ..
                    } => current == digest,
                    _ => false,
                });
                Ok(Resolved {
                    object: object.clone(),
                    revision: self.base.clone(),
                    kind: object.key.kind(),
                    value: None,
                    links: vec![if is_current {
                        Link::To {
                            relation: "inputs",
                            object: target.clone(),
                        }
                    } else {
                        Link::Missing {
                            relation: "current",
                            reason: format!(
                                "this result answered for inputs {digest}, which are no longer the \
                                 current ones; it stays inspectable against them"
                            ),
                            editor: "experiment-recipe",
                        }
                    }],
                })
            }
            key => {
                let path = self
                    .path_of(key)
                    .ok_or_else(|| Error::Unresolved(object.clone()))?;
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
                let mut resolved = handler.resolve(&self.project, &staged.bytes, key)?;
                resolved.revision = self.base.clone();
                Ok(resolved)
            }
        }
    }

    pub fn restore_selection(&self, previous: &[ObjectRef]) -> (Vec<ObjectRef>, Vec<ObjectRef>) {
        restore_from(self, previous)
    }

    pub fn check(&self, scope: Option<&ObjectRef>) -> Result<Report, Error> {
        let read = match scope {
            Some(object) => self.read_set_of(object.discipline),
            None => self.read_set(),
        };
        let mut findings = Vec::new();
        let mut inspection = crate::sources::Inspection::default();
        for (path, staged) in &self.staged {
            if !read.contains_key(path) {
                continue;
            }
            let object = ObjectRef::source(&self.project, path).ok();
            let objects = object.clone().into_iter().collect::<Vec<_>>();
            match self.registry.handler(path) {
                None => findings.push(Finding::plain(
                    SOURCE_FAMILIAR_INCONCLUSIVE,
                    Severity::Note,
                    objects.clone(),
                    &format!(
                        "{path} belongs to no known source family: its bytes are kept exactly as \
                         they arrived and survive an unrelated edit"
                    ),
                )),
                Some(handler) => {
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
                    findings.push(Finding::plain(
                        SOURCE_FAMILIAR_PASSED,
                        Severity::Note,
                        objects.clone(),
                        &format!("{path} is read by the {} family", handler.family().id),
                    ));
                    match support {
                        Support::Writable => findings.push(Finding::plain(
                            SOURCE_WRITABLE_PASSED,
                            Severity::Note,
                            objects.clone(),
                            &format!("{path} admits the edits its family expresses"),
                        )),
                        Support::ReadOnly { reason } => findings.push(Finding::plain(
                            SOURCE_WRITABLE_BLOCKED,
                            Severity::Warning,
                            objects.clone(),
                            &format!("{path} is read-only: {reason}"),
                        )),
                    }
                }
            }
        }
        for (target, tracked) in &self.tracked {
            if scope.is_some_and(|object| object.discipline != target.discipline) {
                continue;
            }
            match self.ledger.current(target) {
                Some(result) => findings.push(Finding {
                    id: RESULTS_CURRENT_PASSED,
                    severity: Severity::Note,
                    objects: vec![target.clone()],
                    expected: None,
                    observed: None,
                    evidence: vec![result.clone()],
                    text: format!("{} has a result for the current inputs", tracked.experiment),
                }),
                None => findings.push(Finding {
                    id: RESULTS_CURRENT_UNRUN,
                    severity: Severity::Warning,
                    objects: vec![target.clone()],
                    expected: None,
                    observed: None,
                    evidence: self
                        .ledger
                        .superseded(target)
                        .into_iter()
                        .cloned()
                        .collect(),
                    text: format!(
                        "{} has not run for the current revision; any earlier result stays \
                         inspectable against its own inputs",
                        tracked.experiment
                    ),
                }),
            }
        }
        for reason in crate::logic::open_choices(self) {
            findings.push(Finding::plain("logic.required.blocked", Severity::Error, Vec::new(), &reason));
        }
        match self.verified_review().adoptable(Phase::Custom) {
            Ok(()) => findings.push(Finding::plain(
                DEPENDENCIES_ADOPTION_PASSED,
                Severity::Note,
                Vec::new(),
                "every declared dependency carries a recorded decision",
            )),
            Err(blocked) => {
                for one in blocked {
                    let object = ObjectRef::new(
                        self.project.clone(),
                        Vec::new(),
                        Discipline::Requirements,
                        ObjectKey::Dependency {
                            id: one.item.clone(),
                        },
                    )
                    .ok();
                    findings.push(Finding {
                        id: DEPENDENCIES_ADOPTION_BLOCKED,
                        severity: Severity::Error,
                        objects: object.into_iter().collect(),
                        expected: None,
                        observed: None,
                        evidence: Vec::new(),
                        text: one.to_string(),
                    });
                }
            }
        }
        for capability in &self.capabilities {
            if capability.available {
                findings.push(Finding::plain(
                    CAPABILITY_PRESENT_PASSED,
                    Severity::Note,
                    Vec::new(),
                    capability.id,
                ));
            } else {
                findings.push(Finding::plain(
                    CAPABILITY_PRESENT_UNRUN,
                    Severity::Warning,
                    Vec::new(),
                    &format!(
                        "{} is unavailable: {}",
                        capability.id,
                        capability.reason.as_deref().unwrap_or("no reason recorded")
                    ),
                ));
            }
        }
        Ok(Report::new(read, findings))
    }

    pub fn counts_for(&self, operation: &str) -> Result<Counts, Error> {
        Ok(self.check(None)?.counts_for(operation))
    }

    pub fn plan(&self, spec: &jobs::JobSpec) -> Result<Plan, Error> {
        let mut unavailable = Vec::new();
        if let Err(error) = jobs::check_inputs(spec) {
            unavailable.push(error.to_string());
        }
        for path in spec.read.keys() {
            match self.staged.get(path) {
                None => unavailable.push(format!("{path} is not staged in this revision")),
                Some(staged) if Some(&staged.digest) != spec.read.get(path) => {
                    unavailable.push(format!(
                        "{path} has changed since the read set was frozen; freeze it again"
                    ));
                }
                Some(_) => {}
            }
        }
        match self
            .capabilities
            .iter()
            .find(|capability| capability.id == spec.kind.id())
        {
            Some(capability) if !capability.available => unavailable.push(format!(
                "{} is unavailable: {}",
                capability.id,
                capability.reason.as_deref().unwrap_or("no reason recorded")
            )),
            Some(_) => {}
            None => unavailable.push(format!(
                "{} is not offered by any configured runner",
                spec.kind.id()
            )),
        }
        Ok(Plan {
            kind: spec.kind,
            model: spec.kind.model().to_owned(),
            inputs: spec.read.keys().cloned().collect(),
            tool: spec.kind.tool().map(|id| Tool {
                id,
                version: None,
                provider: None,
                self_tested: false,
            }),
            outputs: spec.expect.clone(),
            limits: spec.limits,
            unavailable,
        })
    }

    fn with_provider(
        &self,
        mut spec: jobs::JobSpec,
        runner: &dyn Jobs,
    ) -> Result<jobs::JobSpec, Error> {
        let key = runner.provider_key(spec.kind);
        let previous = spec.settings.get("_provider").and_then(serde_json::Value::as_str);
        if self.job_providers.get(&spec.kind) != key.as_ref()
            || (previous.is_some() && previous != key.as_deref())
        {
            return Err(Error::Unavailable {
                capability: spec.kind.id(),
                reason: "The selected provider changed. Request a new run.".into(),
            });
        }
        if let Some(key) = key {
            let settings = spec.settings.as_object_mut()
                .ok_or_else(|| Error::Refused("A provider needs named settings".into()))?;
            settings.insert("_provider".into(), key.into());
        }
        Ok(spec)
    }

    pub fn pending_spec(&self, running: &Running) -> Option<&jobs::JobSpec> {
        self.specs.get(&running.id).filter(|spec| {
            spec.kind == running.kind && spec.read_digest() == running.read_digest
        })
    }

    pub fn run(&mut self, spec: jobs::JobSpec, runner: &dyn Jobs) -> Result<Running, Error> {
        let spec = self.with_provider(spec, runner)?;
        jobs::check_inputs(&spec)?;
        let plan = self.plan(&spec)?;
        if !plan.unavailable.is_empty() {
            return Err(Error::Unavailable {
                capability: spec.kind.id(),
                reason: plan.unavailable.join("; "),
            });
        }
        let experiment = experiment_of(&spec);
        let target = ObjectRef::new(
            self.project.clone(),
            Vec::new(),
            Discipline::Experiments,
            ObjectKey::Experiment {
                id: experiment.clone(),
            },
        )?;
        self.track(&target, &experiment, spec.read.clone());
        let evidence = self.evidence_for(&target, &spec);
        let running = runner.dispatch(&spec)?;
        if running.kind != spec.kind || running.read_digest != spec.read_digest() {
            runner.cancel(&running)?;
            return Err(Error::Refused("The runner did not freeze the requested job and inputs.".into()));
        }
        if self.specs.contains_key(&running.id) {
            return Err(Error::Refused(format!("Run {} is already in flight.", running.id)));
        }
        self.failed.remove(&target);
        self.stopped.remove(&target);
        self.ledger.advance(&target);
        self.ledger
            .start(&running, &target, &experiment, &spec);
        self.runs.insert(running.id, evidence);
        self.specs.insert(running.id, spec);
        Ok(running)
    }

    pub fn stop(&mut self, running: &Running) -> Result<(), Error> {
        self.ledger.forget(running);
        self.stopped_run(running);
        Ok(())
    }

    fn stopped_run(&mut self, running: &Running) {
        let evidence = self.runs.remove(&running.id);
        if let (Some(evidence), Some(spec)) = (evidence, self.specs.remove(&running.id)) {
            self.stopped.insert(evidence.target, spec);
        }
    }

    pub fn stop_with(&mut self, running: &Running, runner: &dyn Jobs) -> Result<(), Error> {
        let cancelled = runner.cancel(running);
        self.ledger.forget(running);
        self.stopped_run(running);
        cancelled
    }

    pub fn deliver(&mut self, reply: Reply) -> Result<jobs::Landed, Error> {
        let pending = self.specs.get(&reply.running.id);
        if pending.is_some() && self.pending_spec(&reply.running).is_none() {
            return Ok(jobs::Landed::Stale {
                reason: "The reply differs from the pending job or its frozen inputs.".into(),
            });
        }
        let changed = pending.is_some_and(|spec| self.provider_changed(spec));
        if !self.has(reply.running.kind.id()) || changed {
            self.ledger.forget(&reply.running);
            self.runs.remove(&reply.running.id);
            self.specs.remove(&reply.running.id);
            return Err(Error::Unavailable {
                capability: reply.running.kind.id(),
                reason: if changed {
                    "The provider changed before adoption. Nothing was published.".into()
                } else {
                    "the capability was revoked between completion and adoption, so nothing was published".into()
                },
            });
        }
        let evidence = self.runs.remove(&reply.running.id);
        let spec = self.specs.remove(&reply.running.id);
        let now_current = match &evidence {
            Some(evidence) => self.evidence_is_current(evidence),
            None => self.inputs_are_current(&reply.running.read_digest),
        };
        let ended = work::Ended::of(&reply.outcome);
        let landed = self.ledger.land(reply, now_current);
        if let Some(evidence) = &evidence {
            self.note_outcome(&evidence.target, &landed, ended, spec);
        }
        if let (
            Some(evidence),
            jobs::Landed::Current { result } | jobs::Landed::Superseded { result, .. },
        ) = (evidence, &landed)
        {
            self.evidence.insert(result.clone(), evidence);
        }
        Ok(landed)
    }

    fn inputs_are_current(&self, read_digest: &str) -> bool {
        self.tracked.values().any(|tracked| {
            jobs::read_digest(&tracked.read) == read_digest
                && tracked.read.iter().all(|(path, digest)| {
                    self.staged.get(path).map(|staged| &staged.digest) == Some(digest)
                })
        })
    }

    fn track(&mut self, target: &ObjectRef, experiment: &str, read: BTreeMap<String, String>) {
        let query = self.query_of(target);
        let slots: Vec<u32> = read.keys().map(|path| self.slot_of(path)).collect();
        self.facts.deps.insert(query, slots);
        for (path, digest) in &read {
            let slot = self.slot_of(path);
            self.engine.set(slot, Fact(digest.clone()));
        }
        let frozen = fact_of(&read);
        let (fields, consumes, delivery) = match self.tracked.get(target) {
            Some(tracked) => (
                tracked
                    .fields
                    .keys()
                    .map(|object| (object.clone(), self.field_digest_now(object)))
                    .collect(),
                tracked.consumes.clone(),
                tracked.delivery,
            ),
            None => (BTreeMap::new(), BTreeSet::new(), false),
        };
        let derived = self.frozen_versions(&read);
        self.tracked.insert(
            target.clone(),
            Tracked {
                query,
                derived,
                read,
                frozen,
                experiment: experiment.to_owned(),
                fields,
                consumes,
                delivery,
            },
        );
    }

    pub fn refresh(&mut self) -> Vec<ObjectRef> {
        for (path, staged) in &self.staged {
            if let Some(slot) = self.slots.get(path) {
                self.engine.set(*slot, Fact(staged.digest.clone()));
            }
        }
        let targets: Vec<(ObjectRef, u32, String)> = self
            .tracked
            .iter()
            .map(|(target, tracked)| (target.clone(), tracked.query, tracked.frozen.clone()))
            .collect();
        let mut stale = Vec::new();
        for (target, query, frozen) in targets {
            let current = self.engine.get(&self.facts, query);
            debug_assert_eq!(
                current.0,
                self.reconstruct_query(query),
                "the memoised read-set digest disagrees with a cache-free rebuild"
            );
            if current.0 != frozen {
                stale.push(target);
            }
        }
        let mut direct: BTreeSet<ObjectRef> = stale.into_iter().collect();
        direct.extend(self.fields_moved());
        direct.extend(self.stale_targets(&self.staged));
        self.consumers_of(direct)
    }

    pub fn take_stats(&mut self) -> Stats {
        self.engine.take_stats()
    }

    pub fn reconstruct(&self, target: &ObjectRef) -> Option<String> {
        let tracked = self.tracked.get(target)?;
        Some(self.reconstruct_query(tracked.query))
    }

    fn reconstruct_query(&self, query: u32) -> String {
        let mut hasher = ContentHasher::new(FACT_DOMAIN);
        let slots = self.facts.deps.get(&query).cloned().unwrap_or_default();
        hasher.u64(slots.len() as u64);
        for slot in slots {
            let digest = self
                .slots
                .iter()
                .find(|(_, candidate)| **candidate == slot)
                .and_then(|(path, _)| self.staged.get(path))
                .map(|staged| staged.digest.clone())
                .unwrap_or_default();
            hasher.str(&digest);
        }
        hasher.finish().to_hex()
    }

    pub fn save_draft(&self, path: &Path) -> Result<(), Error> {
        self.draft.save(path).map_err(Error::from)
    }

    pub fn recover_draft(&mut self, path: &Path) -> Result<(), Error> {
        let draft = Overlay::load(path, &self.store)?;
        if draft.queue().iter().flat_map(|q| &q.edit.ops).any(edit::changes_installation) {
            return Err(Error::Refused(
                "A recovered drawing cannot change an installation. Record the observation in Physical units.".into(),
            ));
        }
        if !draft.queue().is_empty() && let Some(log) = self.bytes_of(crate::service::PATH) {
            crate::service::check_scene(log, draft.document())?;
        }
        self.draft = draft;
        Ok(())
    }

    pub fn draft_is_empty(&self) -> bool {
        self.draft.is_empty()
    }

    pub fn stage_source(&mut self, path: &str, bytes: Vec<u8>, role: Role) -> Result<(), Error> {
        if role == Role::Derived {
            return Err(Error::Refused("A generated file must name its producer and actual inputs.".into()));
        }
        crate::acceptance::campaign::admit(self,path,&bytes,role)?;
        crate::fmi::package::admit(self, path, &bytes, role, None)?;
        crate::silicon::sharing::allow(self,path,&bytes,&[]).map_err(Error::Refused)?;
        if path == crate::stock::PATH {
            return Err(Error::Refused("record a confirmed cut in Materials".into()));
        }
        if self.protects_observation(path) {
            return Err(Error::Refused(
                "record observed steps through Physical units".into(),
            ));
        }
        let path = PackagePath::new(path)?;
        let path = path.as_str().to_owned();
        if crate::objects::discipline_of(&path).is_none() {
            return Err(Error::Refused(format!(
                "{path} is not under one of the eleven version 1 directories"
            )));
        }
        if self.staged.get(&path).is_some_and(|f|f.role == Role::Evidence || role == Role::Evidence) {
            return Err(Error::Refused(format!("{path} is already occupied. Preserve the observation and choose a new name.")));
        }
        let staged = Staged::new(bytes, role);
        let changes = self.source_changes(std::iter::once((path.as_str(), Some(&staged))))?;
        self.write_role_intent(&path, Some(&staged))?;
        self.journal_changes("stage", &changes)?;
        self.put_staged(&path, staged);
        if review_document(&path) {
            self.review = self.rebuild_review();
        }
        Ok(())
    }

    pub fn stage_derived(
        &mut self,
        path: &str,
        bytes: Vec<u8>,
        inputs: Vec<String>,
        producer: String,
    ) -> Result<(), Error> {
        if self.protects_observation(path) || crate::acceptance::campaign::reserved(path) {
            return Err(Error::Refused(
                "a physical observation cannot be derived".into(),
            ));
        }
        let path = PackagePath::new(path)?;
        let path = path.as_str().to_owned();
        if crate::objects::discipline_of(&path).is_none() {
            return Err(Error::Refused(format!(
                "{path} is not under one of the eleven version 1 directories"
            )));
        }
        if self.staged.get(&path).is_some_and(|old| old.role != Role::Derived) {
            return Err(Error::Refused(format!("Preserve the original member at {path}. Choose a separate generated path.")));
        }
        if inputs.is_empty() || producer.trim().is_empty() {
            return Err(Error::Refused(format!(
                "{path} is derived, so it must name its actual inputs and the tool that produced it"
            )));
        }
        for input in &inputs {
            if !self.staged.contains_key(input) {
                return Err(Error::Refused(format!(
                    "{path} names the input {input}, which this revision does not carry"
                )));
            }
        }
        if path.starts_with(crate::silicon::sharing::RELEASE)
            && (producer != crate::silicon::submission::RELEASE_TOOL || self.bytes_of(&path).is_some())
        {
            return Err(Error::Refused("Use a fresh independent qualification for a silicon submission.".into()));
        }
        crate::fmi::package::admit(self, &path, &bytes, Role::Derived, None)?;
        crate::silicon::sharing::allow(self,&path,&bytes,&inputs).map_err(Error::Refused)?;
        if let Some(handler) = self.registry.handler(&path)
            && handler.family().role == Role::Derived
        {
            handler.validate(&path, &bytes)?;
            let roles: Vec<(&str, Role)> = inputs
                .iter()
                .filter_map(|input| {
                    self.staged
                        .get(input)
                        .map(|staged| (input.as_str(), staged.role))
                })
                .collect();
            crate::exchange::check_inputs(&path, &roles)?;
        }
        let read: BTreeMap<String, String> = inputs
            .iter()
            .filter_map(|input| {
                self.staged
                    .get(input)
                    .map(|source| (input.clone(), source.digest.clone()))
            })
            .collect();
        let next = self.pin_result(&path, Staged::derived(bytes, inputs, producer))?;
        self.track_result(&path, read)?;
        self.put_staged(&path, next);
        Ok(())
    }

    pub fn reload_review(&mut self) -> Result<(), Error> {
        self.review = self.rebuild_review();
        Ok(())
    }

    pub fn unstage_source(&mut self, path: &str) -> Option<Staged> {
        if self.protects_observation(path) || crate::acceptance::campaign::reserved(path)
            || self.staged.get(path).is_some_and(|m| m.role == Role::Evidence) {
            return None;
        }
        self.staged.get(path)?;
        let changes = self.source_changes(std::iter::once((path, None))).ok()?;
        self.write_role_intent(path, None).ok()?;
        self.journal_changes("unstage", &changes).ok()?;
        let removed = self.drop_staged(path)?;
        if review_document(path) {
            self.review = self.rebuild_review();
        }
        Some(removed)
    }

    pub fn track_result(
        &mut self,
        experiment: &str,
        read: BTreeMap<String, String>,
    ) -> Result<ObjectRef, Error> {
        let target = ObjectRef::new(
            self.project.clone(),
            Vec::new(),
            Discipline::Experiments,
            ObjectKey::Experiment {
                id: experiment.to_owned(),
            },
        )?;
        self.track(&target, experiment, read);
        Ok(target)
    }

    pub fn tracked_results(&self) -> Vec<&ObjectRef> {
        self.tracked.keys().collect()
    }

    pub fn install_writer(&mut self, discipline: Discipline, writer: Writer) {
        self.writers.insert(discipline, writer);
    }

    fn empty(
        project: ProjectId,
        display: &str,
        home: &Path,
        limits: Limits,
        document: Document,
    ) -> Result<Session, Error> {
        std::fs::create_dir_all(home)?;
        let store = ModelStore::create_dir(home, document)?;
        Ok(Session::with_store(project, display, home, limits, store))
    }

    fn with_store(
        project: ProjectId,
        display: &str,
        home: &Path,
        limits: Limits,
        store: ModelStore<DirStorage, DirChunks>,
    ) -> Session {
        let draft = Overlay::hold(&store, Kind::Draft, None);
        let ledger = Ledger::new(project.clone());
        Session {
            project,
            display: display.to_owned(),
            base: None,
            exported: None,
            exported_members: BTreeMap::new(),
            generation: Generation::START,
            capabilities: Vec::new(),
            job_providers: BTreeMap::new(),
            store,
            draft,
            home: home.to_path_buf(),
            owns_home: false,
            limits,
            registry: Registry::standard(),
            review: Review::new(),
            staged: BTreeMap::new(),
            member_version: 0,
            preview_revision: OnceCell::new(),
            drawings: drawings::Drawings::default(),
            entry: String::new(),
            ledger,
            views: Arc::new(AtomicUsize::new(0)),
            pending: RefCell::new(BTreeMap::new()),
            next_token: Cell::new(1),
            engine: Engine::new(),
            facts: Facts::default(),
            slots: BTreeMap::new(),
            next_slot: 0,
            tracked: BTreeMap::new(),
            runs: BTreeMap::new(),
            specs: BTreeMap::new(),
            failed: BTreeMap::new(),
            stopped: BTreeMap::new(),
            evidence: BTreeMap::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            pending_receipt: None,
            prepared: None,
            history: Vec::new(),
            origin: None,
            writers: BTreeMap::new(),
            saved: BTreeMap::new(),
            exported_at: None,
            prepared_at: None,
            pending_save: None,
            unreconciled: false,
        }
    }

    fn preview_revision(&self) -> &RevisionId {
        self.preview_revision
            .get_or_init(|| revision_of(&self.project, &self.entry, &self.staged))
    }

    fn put_staged(&mut self, path: &str, staged: Staged) {
        self.replace_staged(path, staged);
    }

    fn replace_staged(&mut self, path: &str, staged: Staged) -> Option<Staged> {
        let slot = self.slot_of(path);
        self.engine.set(slot, Fact(staged.digest.clone()));
        self.review.bind_payload(path, &staged.digest);
        let previous = self.staged.insert(path.to_owned(), staged);
        self.preview_revision.take();
        self.drawings.changed(path);
        self.member_version = self.member_version.wrapping_add(1);
        previous
    }

    pub(super) fn source_changes<'a>(
        &self,
        members: impl Iterator<Item = (&'a str, Option<&'a Staged>)>,
    ) -> Result<Vec<SourceChange>, Error> {
        let root = self.store.source_files()?;
        Ok(blobs::differences(&root, self.journal_members(members)?))
    }

    fn journal_members<'a>(
        &self,
        members: impl Iterator<Item = (&'a str, Option<&'a Staged>)>,
    ) -> Result<Vec<(&'a str, Option<&'a [u8]>)>, Error> {
        members.map(|(path, member)| {
            if self.staged.get(path).is_some_and(|old| {
                old.role == Role::Evidence && Some(old) != member
            }) {
                return Err(Error::Refused(format!("{path} is immutable physical evidence.")));
            }
            let bytes = member.filter(|s| s.role != Role::Derived).map(|s| s.bytes.as_slice());
            Ok((path, bytes))
        }).collect()
    }

    pub(super) fn journal_staged(&mut self, why: &str) -> Result<(), Error> {
        let root = self.store.source_files()?;
        let gone: Vec<String> = root
            .keys()
            .filter(|path| !self.staged.contains_key(&***path))
            .map(|path| path.to_string())
            .collect();
        let members = self.journal_members(
            self.staged
                .iter()
                .map(|(path, staged)| (path.as_str(), Some(staged)))
                .chain(gone.iter().map(|path| (path.as_str(), None))),
        )?;
        self.journal_changes(why, &blobs::differences(&root, members))
    }

    fn journal_changes(&mut self, why: &str, changes: &[SourceChange]) -> Result<(), Error> {
        if changes.is_empty() {
            return Ok(());
        }
        let journal = JournalEdit {
            request: lince_scene::model::Text::from(format!(
                "{}/{why}/{}",
                self.project.0,
                self.store.next_seq()
            )),
            actor: None,
            ops: Vec::new(),
        };
        let guard = Guard::of(&journal, self.store.seen());
        self.store
            .accept_sourced(&journal, &guard, changes)
            .map_err(|refusal| {
                Error::Refused(format!("the journal refused the sources: {refusal}"))
            })?;
        Ok(())
    }

    pub fn journal_sources(&self) -> Result<BTreeMap<String, Vec<u8>>, Error> {
        let mut out = BTreeMap::new();
        for (path, blob) in self.store.source_files()? {
            out.insert(path.to_string(), self.store.blob(&blob)?);
        }
        Ok(out)
    }

    fn drop_staged(&mut self, path: &str) -> Option<Staged> {
        if let Some(slot) = self.slots.get(path).copied() {
            self.engine.set(slot, Fact(String::new()));
        }
        let previous = self.staged.remove(path)?;
        self.preview_revision.take();
        self.drawings.changed(path);
        self.member_version = self.member_version.wrapping_add(1);
        Some(previous)
    }

    fn slot_of(&mut self, path: &str) -> u32 {
        if let Some(slot) = self.slots.get(path) {
            return *slot;
        }
        let slot = self.next_slot;
        self.next_slot += 1;
        self.slots.insert(path.to_owned(), slot);
        slot
    }

    fn query_of(&mut self, target: &ObjectRef) -> u32 {
        if let Some(tracked) = self.tracked.get(target) {
            return tracked.query;
        }
        let query = self.next_slot;
        self.next_slot += 1;
        query
    }

    fn path_of(&self, key: &ObjectKey) -> Option<String> {
        match key {
            ObjectKey::Source { path } => Some(path.clone()),
            ObjectKey::SheetPin { .. } => self.sheet_member(key),
            ObjectKey::BoardPad { board, .. } => Some(board.clone()),
            ObjectKey::Contact { .. } => self.first_under("bench/", "contacts.csv"),
            ObjectKey::Conductor { .. } => self.first_under("bench/", "layout.json"),
            ObjectKey::Copper { board, .. } => Some(board.clone()),
            ObjectKey::Port { .. } => self.staged
                .get_key_value(crate::sources::MODEL_SELECTIONS_PATH)
                .map(|(path, _)| path.clone())
                .or_else(|| self.first_under("assembly/", "bindings.json")),
            ObjectKey::Experiment { .. } | ObjectKey::Result { .. } => {
                self.first_under("experiments/", ".json")
            }
            ObjectKey::Dependency { .. } => self.first_under("requirements/", "dependencies.json"),
            ObjectKey::Criterion { .. } => self.first_under("requirements/", "requirements.json"),
            ObjectKey::Definition(_) | ObjectKey::Placement(_) | ObjectKey::Unit { .. } => None,
        }
    }

    pub fn sheet_member(&self, key: &ObjectKey) -> Option<String> {
        sheet_member(&self.staged, key)
    }

    fn first_under(&self, prefix: &str, suffix: &str) -> Option<String> {
        self.staged
            .keys()
            .find(|path| path.starts_with(prefix) && crate::sources::matches_name(path, suffix))
            .cloned()
    }

    fn scene_resolved(&self, object: &ObjectRef) -> Resolved {
        Resolved {
            object: object.clone(),
            revision: self.base.clone(),
            kind: object.key.kind(),
            value: None,
            links: Vec::new(),
        }
    }

    fn rebuild_review(&self) -> Review {
        let Some(path) = self.first_under("requirements/", "dependencies.json") else {
            return Review::new();
        };
        let Some(staged) = self.staged.get(&path) else {
            return Review::new();
        };
        let mut review = match lince_ailuros_package::Inventory::from_json(&staged.bytes) {
            Ok(inventory) => Review::from_inventory(&inventory),
            Err(_) => return Review::new(),
        };
        for (path, member) in &self.staged {
            review.bind_payload(path, &member.digest);
        }
        if let Some(decisions) = self.first_under("requirements/", "decisions.json")
            && let Some(staged) = self.staged.get(&decisions)
        {
            let mut restored = review.clone();
            if restored.restore_decisions(&staged.bytes).is_ok() {
                review = restored;
            }
        }
        review
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.owns_home {
            let _ = std::fs::remove_dir_all(&self.home);
        }
    }
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("project", &self.project)
            .field("base", &self.base)
            .field("exported", &self.exported)
            .field("generation", &self.generation)
            .field("sources", &self.staged.len())
            .field("views", &self.views())
            .finish()
    }
}

fn experiment_of(spec: &jobs::JobSpec) -> String {
    spec.settings
        .get("experiment")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| spec.kind.id().to_owned())
}

fn review_document(path: &str) -> bool {
    crate::sources::DEPENDENCY_INVENTORY.claims(path).is_some()
        || crate::sources::REQUIREMENT_DECISIONS.claims(path).is_some()
}

fn scratch_home(name: &str) -> Result<PathBuf, Error> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let safe: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let unique = NEXT.fetch_add(1, Ordering::SeqCst);
    let home = std::env::temp_dir().join(format!(
        "lince-ailuros-{}-{}-{unique}",
        std::process::id(),
        safe
    ));
    std::fs::create_dir_all(&home)?;
    Ok(home)
}

fn default_capabilities(registry: &Registry) -> Vec<Capability> {
    let mut capabilities: Vec<Capability> = registry
        .families()
        .into_iter()
        .map(|family| Capability {
            id: editor_capability(family.id),
            available: true,
            reason: None,
        })
        .collect();
    capabilities.extend(jobs::NoJobs.capabilities());
    capabilities.sort_by(|a, b| a.id.cmp(b.id));
    capabilities.dedup_by(|a, b| a.id == b.id);
    capabilities
}

fn editor_capability(family: &'static str) -> &'static str {
    match family {
        "kicad-project" => "editor.kicad-project",
        "kicad-sheet" => "editor.kicad-sheet",
        "kicad-board" => "editor.kicad-board",
        "kicad-symbol-library" => "editor.kicad-symbol-library",
        "kicad-footprint" => "editor.kicad-footprint",
        "kicad-library-table" => "editor.kicad-library-table",
        "bench-layout" => "editor.bench-layout",
        "bench-contacts" => "editor.bench-contacts",
        "bench-devices" => "editor.bench-devices",
        "firmware-installation" => "editor.firmware-installation",
        "firmware-enrollment" => "editor.firmware-enrollment",
        "assembly-bindings" => "editor.assembly-bindings",
        "assembly-model-selections" => "editor.assembly-model-selections",
        "logic-source" | "fpga-choice" | "fpga-programming" => "editor.logic-source",
        "assembly-scene" => "editor.assembly-scene",
        "assembly-connectors" => "editor.assembly-connectors",
        "assembly-removals" => "editor.assembly-removals",
        "mechanical-opening" => "editor.mechanical-opening",
        "ecad-schema1" => "editor.ecad-schema1",
        "mechanical-step-import" => "editor.mechanical-step-import",
        "mechanical-step-export" => "editor.mechanical-step-export",
        "mechanical-3mf-build" => "editor.mechanical-3mf-build",
        "mechanical-solid-record" => "editor.mechanical-solid-record",
        "kept-part" => "editor.kept-part",
        "requirement-set" => "editor.requirement-set",
        "kept-part-file" => "editor.kept-part-file",
        "experiment-recipe" => "editor.experiment-recipe",
        "dependency-inventory" => "editor.dependency-inventory",
        "material-set" => "editor.material-set",
        "material-evidence" => "editor.material-evidence",
        "mechanical-features" => "editor.mechanical-features",
        "bench-power" => "editor.bench-power",
        "bench-cables" => "editor.bench-cables",
        "experiment-rating-checks" => "editor.experiment-rating-checks",
        "release-ipc2581" => "editor.release-ipc2581",
        "release-record" | "release-solid" => "editor.release-record",
        "release-drawing" => "editor.release-drawing",
        "requirement-decisions" => "editor.requirement-decisions",
        "system" => "editor.system",
        _ => "editor.unknown",
    }
}

fn seed_sources(name: &str, first: Seed) -> Result<(String, BTreeMap<String, Vec<u8>>), Error> {
    let mut members = BTreeMap::new();
    let entry = match first {
        Seed::Sheet | Seed::Component => {
            let mut ids = lince_ecad::kicad::Identities::fresh();
            let files =
                lince_ecad::kicad::sheet::blank_files(name, &mut ids).map_err(|detail| {
                    Error::Refused(format!("the blank sheet is invalid: {detail}"))
                })?;
            for (relative, bytes) in files {
                members.insert(format!("electronics/{relative}"), bytes);
            }
            format!("electronics/{name}.kicad_pro")
        }
        Seed::Protoboard => {
            let entry = "bench/layout.json".to_owned();
            members.insert(
                entry.clone(),
                crate::bench::LayoutDoc::new(name, PROTOBOARD_PITCH_NM).write()?,
            );
            members.insert(
                "bench/contacts.csv".to_owned(),
                format!("{}\n", crate::sources::CONTACTS_HEADER.join(",")).into_bytes(),
            );
            entry
        }
        Seed::Part => {
            let entry = format!("mechanical/{name}.json");
            members.insert(
                entry.clone(),
                blank_json("ailuros.features/1", "features", name).into_bytes(),
            );
            entry
        }
        Seed::Assembly => {
            let entry = "assembly/bindings.json".to_owned();
            members.insert(
                entry.clone(),
                blank_json("ailuros.bindings/1", "bindings", name).into_bytes(),
            );
            entry
        }
        Seed::Experiment => {
            let entry = format!("experiments/{name}.json");
            members.insert(
                entry.clone(),
                blank_json("ailuros.experiment/1", "probes", name).into_bytes(),
            );
            entry
        }
    };
    if !members.contains_key(&entry) {
        return Err(Error::Refused(format!(
            "the {first:?} seed produced no {entry}"
        )));
    }
    Ok((entry, members))
}

const PROTOBOARD_PITCH_NM: i64 = 2_540_000;

fn blank_json(schema: &str, list: &str, name: &str) -> String {
    format!("{{\n  \"schema\": \"{schema}\",\n  \"name\": \"{name}\",\n  \"{list}\": []\n}}\n")
}

pub fn revision_of(
    project: &ProjectId,
    entry: &str,
    members: &BTreeMap<String, Staged>,
) -> RevisionId {
    revision_except(project, entry, members, None)
}

pub fn revision_except(
    project: &ProjectId, entry: &str, members: &BTreeMap<String, Staged>, result: Option<&str>,
) -> RevisionId {
    let mut hasher = ContentHasher::new(REVISION_DOMAIN);
    let count = members.len() - usize::from(result.is_some_and(|path| members.contains_key(path)));
    hasher.str(&project.0).str(entry).u64(count as u64);
    for (path, staged) in members {
        if Some(path.as_str()) == result {
            continue;
        }
        hasher
            .str(path)
            .str(&staged.digest)
            .str(staged.role.as_str())
            .str(staged.producer.as_deref().unwrap_or(""))
            .u64(staged.inputs.len() as u64);
        for input in &staged.inputs {
            hasher.str(input);
        }
    }
    RevisionId(format!("rev1-{}", &hasher.finish().to_hex()[..32]))
}
