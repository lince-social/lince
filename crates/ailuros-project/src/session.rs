//! One session per opened project and working branch.
//!
//! A session holds the journal store of the typed design, the live working draft over it, the
//! immutable staged source bytes of every discipline, the source-family registry, the Openness
//! review and the job ledger. Multiple views observe one session ([`Session::attach`]); closing a
//! view releases its subscriptions and never deletes project data.
//!
//! **A view costs nothing.** [`View`] holds a subscription receiver and a reference count, and
//! nothing else: opening another view adds no project import, no solver, no worker and no device
//! lease of its own. [`Session::views`] is that count, so a test can assert it rather than trust
//! it. Dropping a view releases the subscription; dropping the last one leaves the project exactly
//! as it was.
//!
//! **Three identities, never one.** [`Session::base`] is the saved revision the draft sits on,
//! [`Session::exported`] is the last revision durably written to a destination, and
//! [`Session::generation`] counts accepted edits of the draft. They move independently: a save
//! whose adoption is blocked advances `exported` and not `base`, which is what lets a builder keep
//! editing a design that cannot yet be adopted.
//!
//! **Opening executes nothing.** [`Session::inspect`] answers version, inventory, dependencies and
//! integrity without opening; [`Session::open`] rebuilds every cache from the snapshot's sources
//! alone, so a transferred file needs neither the originating journal nor its caches. No command,
//! plugin, build script or model runs on open, and no grant over real hardware comes with a
//! snapshot.
//!
//! **Where the journal lives.** The store needs a directory and this crate never names the
//! *project's* path — the caller resolves that grant. So a session keeps its journal and chunks in
//! a process-local home: [`Session::new_project`] and [`Session::open`] create one under the
//! system temporary directory and remove it when the session drops, and
//! [`Session::new_project_in`] and [`Session::open_in`] take an explicit home from a caller that
//! has one. Neither is the project file.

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

use std::cell::{Cell, RefCell};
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
use sha2::{Digest as _, Sha256};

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

/// The domain of the incremental facts this session memoises.
const FACT_DOMAIN: &str = "lince-ailuros-project 2026-12-16 source fact";
/// The domain of a revision identity derived from content.
const REVISION_DOMAIN: &str = "lince-ailuros-project 2026-12-16 revision";

/// Findings this module's checks emit. The status is the last component of each id; see
/// [`crate::check`] for why it is encoded there and not decided later.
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

/// A capability the session can offer, and why it is unavailable.
///
/// An unavailable capability is a missing provider, isolation or device, never a wrong answer. A
/// reason is required whenever `available` is false, because "unavailable" with no reason is the
/// same as no answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Capability {
    /// The capability id, such as `job.ngspice` or `editor.kicad-sheet`.
    pub id: &'static str,
    /// Whether it can be used here and now.
    pub available: bool,
    /// Why it cannot, when it cannot.
    pub reason: Option<String>,
}

impl Capability {
    /// An available capability.
    pub fn available(id: &'static str) -> Capability {
        Capability {
            id,
            available: true,
            reason: None,
        }
    }

    /// An unavailable capability with its reason.
    pub fn unavailable(id: &'static str, reason: impl Into<String>) -> Capability {
        Capability {
            id,
            available: false,
            reason: Some(reason.into()),
        }
    }
}

/// What a view is told when it attaches.
#[derive(Clone, Debug, PartialEq)]
pub struct Opened {
    /// The project identity.
    pub project: ProjectId,
    /// The saved revision this draft is based on; `None` for a new project.
    pub base: Option<RevisionId>,
    /// The draft generation.
    pub generation: Generation,
    /// A display name and an opaque handle; never a path.
    pub display: String,
    /// What this session can and cannot do.
    pub capabilities: Vec<Capability>,
}

/// What a new project starts with. Exactly one source, valid and empty.
///
/// A blank design is never populated with example parts; examples are offered as deliberate
/// copies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seed {
    /// A component definition in the local library.
    Component,
    /// A KiCad project with one valid root sheet, project-local library tables and no board.
    Sheet,
    /// A protoboard layout and its empty contact table.
    Protoboard,
    /// A mechanical part: one empty feature list.
    Part,
    /// An assembly: one empty occurrence list.
    Assembly,
    /// An experiment recipe with no stimuli and no probes.
    Experiment,
}

impl Seed {
    /// The capability id of the editor this seed opens.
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

/// A recipient copy rebuilt from permitted assets ([`Session::recipient_copy`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecipientCopy {
    /// The permitted payloads and the inventory describing this recipient copy.
    pub members: BTreeMap<String, Staged>,
    /// What is withheld, with the item whose terms keep it back.
    pub withheld: Vec<(String, String)>,
    /// References that no longer hold in the copy, each named.
    pub broken: Vec<String>,
    /// Output -> direct input that kept it out of the copy, including indirect effects.
    pub derived_review: BTreeMap<String, String>,
    /// Completed study fields the author deliberately omitted, with their compact records.
    pub omitted_results: std::collections::BTreeSet<String>,
    /// Conditions preventing the filtered package from being written.
    pub refusals: Vec<String>,
    /// The operations that depended on a withheld item and need review.
    pub needs_review: Vec<String>,
    /// The notices that travel with what ships.
    pub notices: Vec<crate::dependencies::Obligation>,
}

/// One staged source: the exact bytes, how they arose and what they were made from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    /// The exact bytes, carried through an unrelated edit unchanged.
    pub bytes: Vec<u8>,
    /// How these bytes arose.
    pub role: Role,
    /// The actual input paths, for a derived member.
    pub inputs: Vec<String>,
    /// The producing tool and version, for a derived member.
    pub producer: Option<String>,
    /// Lowercase hexadecimal SHA-256 over `bytes`.
    pub digest: String,
    /// Frozen identity of a generated member and its upstream graph.
    pub(super) basis: Option<String>,
}

impl Staged {
    /// Stage bytes with a role, computing their digest.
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

    /// Stage generated bytes with their actual inputs and producing tool.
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

/// Lowercase hexadecimal SHA-256, the only spelling a version 1 manifest digest uses.
///
/// The archive digest is verified independently with SHA-256 over the exact transferred bytes;
/// the content identifiers used locally are BLAKE3 ([`lince_incremental::Digest`]). Neither digest
/// grants access.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// What one inspection of a snapshot answers, without opening it and without executing anything.
#[derive(Clone, Debug, PartialEq)]
pub struct Inventory {
    /// The stable project identifier.
    pub project: ProjectId,
    /// The immutable revision identifier.
    pub revision: RevisionId,
    /// The container contract version.
    pub format_version: u64,
    /// The primary design.
    pub entry: String,
    /// Every declared member, ordered by path.
    pub files: Vec<Listed>,
    /// The dependency item ids this revision declares.
    pub dependencies: Vec<String>,
    /// Whether every member's bytes matched its declared digest.
    pub verified: bool,
    /// Capabilities this snapshot needs that this build cannot offer.
    pub unavailable: Vec<String>,
}

/// One member as Project contents previews it: path, role, origin, digest and missing capability.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    /// The package-relative path.
    pub path: String,
    /// How the bytes arose.
    pub role: Role,
    /// Lowercase hexadecimal SHA-256 as declared.
    pub digest: String,
    /// The actual input paths, for a derived member.
    pub inputs: Vec<String>,
    /// The producing tool and version, for a derived member.
    pub producer: Option<String>,
    /// The source family that claims this path; `None` keeps it intact and read-only.
    pub family: Option<&'static str>,
}

/// One attached view of a session.
///
/// It holds a subscription receiver and a reference count, and nothing else. Dropping it releases
/// the subscription; it never deletes project data. [`View::release`] is the explicit form of the
/// same thing, for a caller that would rather say so than rely on scope.
pub struct View {
    changes: Receiver<Shared>,
    views: Arc<AtomicUsize>,
}

impl View {
    /// The change set of every edit acknowledged from now on, in log order.
    pub fn changes(&self) -> &Receiver<Shared> {
        &self.changes
    }

    /// Release this view's subscription. The project is untouched.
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

/// One memoised fact about the staged sources: a content digest in a named domain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact(pub String);

impl Content for Fact {
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.str(&self.0);
    }
}

/// The cheap dependent values the session memoises: for each tracked result, the digest of exactly
/// the sources it read.
///
/// This is what makes an unrelated edit cost nothing. A result's query reads only its own inputs,
/// so changing a source no result reads re-runs nothing, and changing one source re-runs only the
/// results that read it. [`Session::take_stats`] reports what actually ran.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// query id -> the input slots it reads, in order.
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

/// What the session remembers about one tracked result.
#[derive(Clone, Debug)]
struct Tracked {
    /// The incremental query that reproduces its read-set digest.
    query: u32,
    /// The frozen read set it ran against: source path -> digest.
    read: BTreeMap<String, String>,
    /// Producer and complete input graph for generated reads.
    derived: BTreeMap<String,String>,
    /// The fact digest of that frozen read set, which is what a later refresh compares against.
    frozen: String,
    /// The experiment it belongs to.
    experiment: String,
    /// The object fields it read: object -> digest of its resolved value when frozen.
    fields: BTreeMap<ObjectRef, String>,
    /// The tracked targets whose results it consumes: when one goes stale, so does this.
    consumes: BTreeSet<ObjectRef>,
    /// A delivery (a handoff, an export, a release) rather than a result.
    delivery: bool,
}

/// The fact digest of one frozen read set.
///
/// Computed exactly as [`Facts::compute`] does — the same domain, the same count, the same sorted
/// order — so a freshly tracked result is never reported stale, and one whose inputs moved always
/// is.
fn fact_of(read: &BTreeMap<String, String>) -> String {
    let mut hasher = ContentHasher::new(FACT_DOMAIN);
    hasher.u64(read.len() as u64);
    for digest in read.values() {
        hasher.str(digest);
    }
    hasher.finish().to_hex()
}

/// One opened project and working branch.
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
    /// What each dispatched run read, by run id, until its reply lands.
    runs: BTreeMap<u64, Evidence>,
    /// The spec each dispatched run was started with, by run id, so a stopped run can resume.
    specs: BTreeMap<u64, jobs::JobSpec>,
    /// Why a target's newest finished run failed, until a result lands for it.
    failed: BTreeMap<ObjectRef, String>,
    /// The spec of a target's newest run that was stopped, until it is resumed or a result lands.
    stopped: BTreeMap<ObjectRef, jobs::JobSpec>,
    /// What each landed result read and the revision it ran at, kept for as long as the
    /// session lives, current or superseded.
    evidence: BTreeMap<ObjectRef, Evidence>,
    undo: Vec<edit::Undoable>,
    redo: Vec<edit::Undoable>,
    pending_receipt: Option<Receipt>,
    /// The snapshot [`Session::prepare_revision`] last wrote and nothing has adopted yet: its
    /// receipt, its revision and the members it holds.
    prepared: Option<(Receipt, RevisionId, BTreeMap<String, Staged>,
        Result<(), Vec<crate::dependencies::Blocked>>)>,
    history: Vec<RevisionId>,
    origin: Option<(ProjectId, RevisionId)>,
    writers: BTreeMap<Discipline, Writer>,
    /// Every revision this home saved or opened: its members, kept as journal blobs, so an
    /// earlier snapshot can be exported explicitly ([`Session::export_revision`]).
    saved: BTreeMap<String, drafts::SavedRevision>,
    /// The journal position the last exported revision was taken at.
    exported_at: Option<u64>,
    /// The journal position the last prepared snapshot was taken at.
    prepared_at: Option<u64>,
    /// A save begun and not yet adopted, as the draft state records it.
    pending_save: Option<PendingSave>,
    /// A recovered draft whose save was in progress: no save until [`Session::reconcile`].
    unreconciled: bool,
}

impl Session {
    /// Start an empty project.
    ///
    /// Seeds one valid, empty source for the chosen first editor and nothing else. A blank sheet
    /// is a complete, valid KiCad project — project file, one root sheet, project-local library
    /// tables, no board — *before any component exists*, which is what makes the first save a real
    /// revision rather than a placeholder.
    pub fn new_project(name: &str, first: Seed) -> Result<(Session, Opened), Error> {
        Self::start_in(None, name, first, false)
    }

    /// [`Session::new_project`] with an explicit journal home the caller owns.
    pub fn new_project_in(
        home: &Path,
        name: &str,
        first: Seed,
    ) -> Result<(Session, Opened), Error> {
        Self::start_in(Some(home), name, first, false)
    }

    /// Start in the requested editor. A new protoboard needs its own
    /// circuit for seat and wire edits. Keep the layout as the entry point
    /// and put all the empty members in the first journal root together.
    /// Importers use the single-source constructor above, since their
    /// incoming KiCad project already supplies the sheet and libraries.
    pub fn new_for_editor(
        home: Option<&Path>,
        name: &str,
        first: Seed,
    ) -> Result<(Session, Opened), Error> {
        Self::start_in(home, name, first, first == Seed::Protoboard)
    }

    /// An empty editor seed is disposable only on a pristine protoboard.
    /// Recreate it with its actual UUID. Even a comment in one library,
    /// a changed project setting or one extra member protects the project.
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
        // The first sources are the journal's first source root, beside the empty design.
        session.journal_staged("new")?;
        session.write_state()?;
        let opened = session.opened();
        Ok((session, opened))
    }

    /// Open an accepted snapshot through an already-granted reader.
    ///
    /// The caller resolves the grant; this crate never names a path. Every cache is rebuilt from
    /// the snapshot's own sources, so neither the originating journal nor its caches are required,
    /// and nothing in the snapshot is executed.
    ///
    /// The reader is `&mut` because streaming a member advances it
    /// ([`lince_ailuros_package::read::Source::open`]).
    pub fn open(source: &mut dyn read::Source, limits: Limits) -> Result<(Session, Opened), Error> {
        let probe = Package::load(source, limits)?;
        let name = probe.manifest().project.clone();
        let home = scratch_home(&name)?;
        Session::open_in(&home, source, limits).map(|(mut session, opened)| {
            session.owns_home = true;
            (session, opened)
        })
    }

    /// [`Session::open`] with an explicit journal home the caller owns.
    pub fn open_in(
        home: &Path,
        source: &mut dyn read::Source,
        limits: Limits,
    ) -> Result<(Session, Opened), Error> {
        let package = Package::validate(source, limits)?;
        let manifest = package.manifest().clone();
        let project = ProjectId(manifest.project.clone());
        let revision = RevisionId(manifest.revision.clone());
        let mut members = Vec::with_capacity(package.files().len());
        for file in package.files() {
            let path = file.path.as_str().to_owned();
            let bytes = read_member(source, &path)?;
            if sha256_hex(&bytes) != file.sha256 {
                return Err(Error::Refused(format!("{path} changed after package validation.")));
            }
            members.push((file, path, bytes));
        }
        // The scene design comes back from its own source before anything else opens: a version
        // 1 file is read whole and validated, and a newer one is kept exactly as it arrived,
        // read-only, with the design left empty rather than half read.
        let registry = Registry::standard();
        let document = match members
            .iter()
            .find(|(_, path, _)| path == crate::scene::PATH)
        {
            Some((_, _, bytes)) if registry.support(crate::scene::PATH, bytes).writable() => {
                crate::scene::read(bytes)?
            }
            _ => Document::new(),
        };
        let mut session = Session::empty(project, &manifest.project, home, limits, document)?;
        for (file, path, bytes) in members {
            let staged = Staged {
                digest: file.sha256.clone(),
                basis: None,
                bytes,
                role: file.role,
                inputs: file
                    .inputs
                    .clone()
                    .unwrap_or_default()
                    .iter()
                    .map(|input| input.as_str().to_owned())
                    .collect(),
                producer: file.producer.clone(),
            };
            session.put_staged(&path, staged);
        }
        session.check_observations()?;
        session.entry = package.entry().as_str().to_owned();
        session.verify_revision(&revision)?;
        derivation::restore(&mut session.staged)?;
        // The snapshot's sources become the journal's source root beside the design read from
        // them, so the journal holds one set of sources and every cache below is rebuilt from it.
        session.journal_staged("open")?;
        session.base = Some(revision.clone());
        session.exported = Some(revision.clone());
        session.exported_members = session.staged.clone();
        session.history = vec![revision.clone()];
        // The opened snapshot is a saved revision of this home: kept, so it can be exported
        // again after later saves, and named in the recoverable draft state.
        let members = session.staged.clone();
        session.record_saved(&revision, &members)?;
        session.exported_at = Some(session.store.seen());
        session.write_state()?;
        session.review = session.rebuild_review();
        session.capabilities = default_capabilities(&session.registry);
        // Every cache is rebuilt from the snapshot's own sources: each derived member declares the
        // inputs it was made from, so the dependency graph comes back without the originating
        // journal or any of its caches.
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

    /// Inspect the inventory, version, dependencies and integrity of a snapshot WITHOUT opening it
    /// and without executing anything.
    pub fn inspect(source: &mut dyn read::Source, limits: Limits) -> Result<Inventory, Error> {
        let format_version = read::inspect_version(source)?;
        let package = Package::load(source, limits)?;
        let verified = package.verify(source).is_ok();
        let registry = Registry::standard();
        let mut files = Vec::with_capacity(package.files().len());
        let mut unavailable = Vec::new();
        for file in package.files() {
            let path = file.path.as_str().to_owned();
            let family = registry.family_of(&path);
            match family {
                None => unavailable.push(format!(
                    "{path} belongs to no known source family and opens read-only"
                )),
                // A file of a known family that this build only reads — an older or newer
                // version — opens and is kept byte for byte, and its editing is reported
                // unavailable with the reason, not offered and then refused.
                Some(family) => match read_member(source, &path) {
                    Ok(bytes) => {
                        if let Support::ReadOnly { reason } = registry.support(&path, &bytes) {
                            unavailable.push(format!(
                                "{path} is a {family} file this build only reads: {reason}; \
                                 kept intact, read-only"
                            ));
                        }
                    }
                    Err(error) => unavailable.push(format!("{path} could not be read: {error}")),
                },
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
        }
        let dependencies = match inventory_path(package.files()) {
            Some(path) => {
                let bytes = read_member(source, path.as_str())?;
                let items = lince_ailuros_package::Inventory::from_json(&bytes)?.items;
                // Every dependency whose bytes do not travel must still be supplied before the
                // operations it affects can run; inspection of everything else stays available.
                for item in items.iter().filter(|item| !item.included) {
                    unavailable.push(format!(
                        "{} {} ({}) is not included and must be supplied for: {}",
                        item.id,
                        item.revision,
                        item.kind,
                        item.affects.join(", ")
                    ));
                }
                items.iter().map(|item| item.id.clone()).collect()
            }
            None => Vec::new(),
        };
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

    /// The dependency review as adoption and release may count it: a decision's evidence counts
    /// only while it holds now — a source this draft carries, a result that is the current one
    /// for its target and still holds everything it read, another declared item, or an object
    /// that resolves. A reference to a missing file or to a stale or superseded result is not a
    /// verified alternative, so the operation it would unblock stays blocked and is named.
    pub fn verified_review(&self) -> crate::dependencies::Review {
        self.review.verified_for(self, |evidence| self.evidence_holds(evidence))
    }

    /// The recipient copy rebuilt from permitted assets, with its references validated again
    /// (Openness, "Rebuild a recipient copy from permitted assets and validate its references
    /// again"). A changed payload or one the review excludes is withheld, naming
    /// its item; every remaining member is validated by its own family again, and a derived
    /// member whose input was withheld is named as broken rather than shipped as if whole. The
    /// author's own staged sources are untouched.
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
            // verified_for compares all source pins to the same current input graph.
            ObjectKey::Source { path } => self.staged.contains_key(path),
            ObjectKey::Result { .. } => self.evidence.get(evidence).is_some_and(|ran| {
                self.evidence_is_current(ran) && self.ledger.current(&ran.target) == Some(evidence)
            }),
            ObjectKey::Dependency { id } => self.review.items().contains(&id.as_str()),
            _ => self.resolve(evidence).is_ok(),
        }
    }

    /// Every staged member a registered family claims but whose bytes this build only reads,
    /// with the reason: an older or newer version, kept byte for byte and not edited here.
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

    /// Whether an inspected snapshot claims a revision this session holds but carries other
    /// content.
    ///
    /// Two archives with the same project and revision and different bytes are a conflict, never
    /// a newer version of each other. The session judges every revision whose members it holds:
    /// the one it opened or last exported, and every earlier one this home saved or opened. It
    /// answers `None` for any other.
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

    /// The project identity.
    pub fn project(&self) -> &ProjectId {
        &self.project
    }

    /// The saved revision this draft is based on; `None` for a new project.
    pub fn base(&self) -> Option<&RevisionId> {
        self.base.as_ref()
    }

    /// The last revision durably written to a destination.
    ///
    /// Kept separate from the working journal head on purpose: a save whose adoption was blocked
    /// advances this and not [`Session::base`], and after a crash
    /// [`Session::reconcile`] compares this against what actually survives before retrying.
    pub fn exported(&self) -> Option<&RevisionId> {
        self.exported.as_ref()
    }

    /// The draft generation: bumped on every accepted edit.
    pub fn generation(&self) -> Generation {
        self.generation
    }

    /// What this session can and cannot do.
    pub fn capabilities(&self) -> &[Capability] {
        &self.capabilities
    }

    /// Replace the capability report, which the interface composes from its granted providers.
    pub fn set_capabilities(&mut self, capabilities: Vec<Capability>) {
        self.capabilities = capabilities;
        self.job_providers.clear();
    }

    /// Merge a runner's capability report into this session's.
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

    /// Reconcile the jobs that froze a grant with the runner's new offer.
    /// Withdrawn work loses its place in the ledger immediately. Even if
    /// the old installation is selected again before a late reply, that
    /// reply cannot publish. Unaffected jobs keep their leases.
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

    /// Whether one capability is available here.
    pub fn has(&self, id: &str) -> bool {
        self.capabilities
            .iter()
            .any(|capability| capability.id == id && capability.available)
    }

    /// The display name and opaque handle a view is given. Never a path.
    pub fn display(&self) -> &str {
        &self.display
    }

    /// What a view is told when it attaches.
    pub fn opened(&self) -> Opened {
        Opened {
            project: self.project.clone(),
            base: self.base.clone(),
            generation: self.generation,
            display: self.display.clone(),
            capabilities: self.capabilities.clone(),
        }
    }

    /// Attach another view.
    ///
    /// It adds a subscription and nothing else: no project import, no solver, no worker and no
    /// device lease. [`Session::views`] counts the attached views.
    pub fn attach(&mut self) -> View {
        self.views.fetch_add(1, Ordering::SeqCst);
        View {
            changes: self.store.subscribe(),
            views: Arc::clone(&self.views),
        }
    }

    /// How many views are attached right now.
    pub fn views(&self) -> usize {
        self.views.load(Ordering::SeqCst)
    }

    /// Every traced supply/return path kept as a staged source, by package path; each segment
    /// keeps its own revision.
    pub fn traced_paths(&self) -> Vec<(String, crate::power::PathGraph)> {
        crate::power::saved::traced(self)
    }

    /// Local invalidation token for views of this session's staged members.
    /// Includes direct staging and removals outside the edit journal. Never
    /// compare across sessions or use in a saved revision or evidence record.
    pub fn member_version(&self) -> u64 {
        self.member_version
    }

    /// The staged sources, by package-relative path.
    pub fn sources(&self) -> &BTreeMap<String, Staged> {
        &self.staged
    }

    /// One staged source's exact bytes.
    pub fn bytes_of(&self, path: &str) -> Option<&[u8]> {
        self.staged.get(path).map(|staged| staged.bytes.as_slice())
    }

    /// The scene design this working branch holds: definitions, placements in this configuration
    /// and the physical units installed at them, as the journal's document. It is what
    /// `assembly/scene.json` encodes ([`crate::scene`]).
    pub fn scene(&self) -> &Document {
        self.store.document()
    }

    /// The requirements this working branch holds (`requirements/requirements.json`), none
    /// before the first is attached.
    pub fn requirements(&self) -> Result<crate::requirements::Requirements, Error> {
        crate::requirements::Requirements::read_or_empty(self.bytes_of(crate::requirements::PATH))
    }

    /// The requirements' unknowns and conflicts against this working branch: a trace holds when
    /// its object resolves here, and evidence when its member is staged here.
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

    /// The primary design of this working branch.
    pub fn entry(&self) -> &str {
        &self.entry
    }

    /// The source-family registry this session resolves selections through.
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// The Openness review of this working branch.
    pub fn review(&self) -> &Review {
        &self.review
    }

    /// The Openness review, for recording a decision.
    pub fn review_mut(&mut self) -> &mut Review {
        &mut self.review
    }

    /// Where results land and what keeps a late one from replacing a newer one.
    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    /// The frozen read set of every staged source: path -> digest.
    pub fn read_set(&self) -> BTreeMap<String, String> {
        self.staged
            .iter()
            .map(|(path, staged)| (path.clone(), staged.digest.clone()))
            .collect()
    }

    /// The frozen read set restricted to one discipline's directory.
    pub fn read_set_of(&self, discipline: Discipline) -> BTreeMap<String, String> {
        let prefix = directory(discipline);
        self.staged
            .iter()
            .filter(|(path, _)| path.starts_with(prefix))
            .map(|(path, staged)| (path.clone(), staged.digest.clone()))
            .collect()
    }

    /// Resolve a reference at the viewed revision.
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
            // A serialized unit resolves when the design holds any interval of it, current or
            // earlier: its history is the unit's, wherever it stands now. It links to the
            // placement it is installed at now, or says it is installed nowhere.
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
                // A source reference names a file of this revision: resolving it answers that the
                // revision carries it, how big it is, and which editor owns it. It is the one key
                // every discipline shares, so it is answered here rather than per family.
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

    /// Restore a selection after a reopen, when its object still resolves.
    ///
    /// Returns `(resolved, lost)`. A lost reference is reported, never silently replaced: a label
    /// that happens to match is not the same part.
    pub fn restore_selection(&self, previous: &[ObjectRef]) -> (Vec<ObjectRef>, Vec<ObjectRef>) {
        restore_from(self, previous)
    }

    /// Run the checks that apply to the selection over a frozen read set.
    ///
    /// Distinguishes a failed check, a missing capability and a job that has never run: a stale
    /// result is reported [`crate::check::Status::Unrun`] for the current revision, an absent
    /// provider is
    /// reported as the capability it needs, and only a measured difference is a failure.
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

    /// The counts for one operation across the whole session.
    pub fn counts_for(&self, operation: &str) -> Result<Counts, Error> {
        Ok(self.check(None)?.counts_for(operation))
    }

    /// Describe a job before starting it: model, inputs, tool, expected outputs and limits.
    ///
    /// Starting is a separate, explicit step. A non-empty [`Plan::unavailable`] means the job
    /// cannot run here, and each string names one missing capability — an over-expanded input set
    /// among them, with the excess paths listed.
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

    /// The exact question still awaiting this runner's reply. A resumed
    /// study must be handled by its original comparison, on the same read set.
    pub fn pending_spec(&self, running: &Running) -> Option<&jobs::JobSpec> {
        self.specs.get(&running.id).filter(|spec| {
            spec.kind == running.kind && spec.read_digest() == running.read_digest
        })
    }

    /// Start a job against immutable staged inputs.
    ///
    /// Refuses an over-expanded input set and an unavailable capability *before* dispatch, so no
    /// process is ever asked to do something this session already knows it cannot do.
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
        // The newest run is what the target's work now waits for: an earlier stop or failure is
        // no longer its newest word.
        self.failed.remove(&target);
        self.stopped.remove(&target);
        // Each run of a target is a newer request than every run before it: only the newest
        // started may land current, so an earlier one arriving late never replaces it.
        self.ledger.advance(&target);
        self.ledger
            .start(&running, &target, &experiment, &spec);
        self.runs.insert(running.id, evidence);
        self.specs.insert(running.id, spec);
        Ok(running)
    }

    /// Release this session's claim on a run.
    ///
    /// The session never spawned the process, so it cannot kill it: cancellation reaches the child
    /// through the [`Jobs`] that dispatched it ([`Session::stop_with`]). This drops the ledger's
    /// pending entry, so a reply that arrives afterwards adopts nothing and the last good result
    /// stays current.
    pub fn stop(&mut self, running: &Running) -> Result<(), Error> {
        self.ledger.forget(running);
        self.stopped_run(running);
        Ok(())
    }

    /// Drop a stopped run's claim and keep its spec, so [`Session::resume`] can start it again.
    fn stopped_run(&mut self, running: &Running) {
        let evidence = self.runs.remove(&running.id);
        if let (Some(evidence), Some(spec)) = (evidence, self.specs.remove(&running.id)) {
            self.stopped.insert(evidence.target, spec);
        }
    }

    /// [`Session::stop`] and cancel the run through the runner that dispatched it.
    ///
    /// The lease is returned whether or not the child had already finished, and nothing partial is
    /// published either way.
    pub fn stop_with(&mut self, running: &Running, runner: &dyn Jobs) -> Result<(), Error> {
        let cancelled = runner.cancel(running);
        self.ledger.forget(running);
        self.stopped_run(running);
        cancelled
    }

    /// Attach a reply to its own inputs.
    ///
    /// A late result can never replace a newer one: the reply is offered against the generation
    /// its inputs had when it started, and a superseded generation lands
    /// [`jobs::Landed::Superseded`] — inspectable, and changing no newer verdict.
    pub fn deliver(&mut self, reply: Reply) -> Result<jobs::Landed, Error> {
        let pending = self.specs.get(&reply.running.id);
        if pending.is_some() && self.pending_spec(&reply.running).is_none() {
            return Ok(jobs::Landed::Stale {
                reason: "The reply differs from the pending job or its frozen inputs.".into(),
            });
        }
        let changed = pending.is_some_and(|spec| self.provider_changed(spec));
        if !self.has(reply.running.kind.id()) || changed {
            // Access is rechecked at publication, not only at execution: a grant revoked between
            // completion and adoption must not adopt. The lease is returned and the last good
            // result stays current.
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
        // Current only while everything it read still holds: its files, the object fields it
        // read and every result it consumed.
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

    /// Whether a frozen read set digest still matches what this revision stages.
    ///
    /// A reply is current only when some tracked target froze exactly this read set *and* every
    /// path in it still carries the digest it was frozen at. One changed byte is enough to make
    /// the answer no, which is what sends a late reply to the older lane.
    fn inputs_are_current(&self, read_digest: &str) -> bool {
        self.tracked.values().any(|tracked| {
            jobs::read_digest(&tracked.read) == read_digest
                && tracked.read.iter().all(|(path, digest)| {
                    self.staged.get(path).map(|staged| &staged.digest) == Some(digest)
                })
        })
    }

    /// Track one result target and the sources it reads, so an edit can say what it makes stale.
    fn track(&mut self, target: &ObjectRef, experiment: &str, read: BTreeMap<String, String>) {
        let query = self.query_of(target);
        let slots: Vec<u32> = read.keys().map(|path| self.slot_of(path)).collect();
        self.facts.deps.insert(query, slots);
        for (path, digest) in &read {
            let slot = self.slot_of(path);
            self.engine.set(slot, Fact(digest.clone()));
        }
        let frozen = fact_of(&read);
        // What it consumes and which fields it reads stay; the fields are frozen again at the
        // values read now.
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

    /// Recompute the tracked read-set digests and report which results went stale.
    ///
    /// Only the queries whose inputs moved run; [`Session::take_stats`] is what proves it. Compare
    /// one against [`Session::reconstruct`], which computes the same digest with no cache at all.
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
        // A field it read moved, or a result it consumed went stale: stale too, transitively.
        let mut direct: BTreeSet<ObjectRef> = stale.into_iter().collect();
        direct.extend(self.fields_moved());
        direct.extend(self.stale_targets(&self.staged));
        self.consumers_of(direct)
    }

    /// What ran since the last call: ran, unchanged, reused, recalled, hits and marked.
    pub fn take_stats(&mut self) -> Stats {
        self.engine.take_stats()
    }

    /// The read-set digest of one tracked result, computed with no cache at all.
    ///
    /// The cache-free reconstruction at the same revision that [`Session::refresh`] must agree
    /// with.
    pub fn reconstruct(&self, target: &ObjectRef) -> Option<String> {
        let tracked = self.tracked.get(target)?;
        Some(self.reconstruct_query(tracked.query))
    }

    /// [`Session::reconstruct`] by query id.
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

    /// Save the working draft so it outlasts the process, separately from any saved snapshot.
    ///
    /// A recoverable local draft is distinct from an accepted revision: this writes the draft
    /// whole, and [`Session::recover_draft`] holds the store's current document again with the
    /// draft over it.
    pub fn save_draft(&self, path: &Path) -> Result<(), Error> {
        self.draft.save(path).map_err(Error::from)
    }

    /// Recover a draft saved by [`Session::save_draft`], over this session's current document.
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

    /// Whether the working draft holds unpublished edits.
    pub fn draft_is_empty(&self) -> bool {
        self.draft.is_empty()
    }

    /// Stage one source directly, for a caller building a project's first revision or restoring
    /// one.
    ///
    /// An edit of an existing revision goes through [`Session::preview`] and [`Session::apply`],
    /// which publish one guarded journal edit. This is the other case: adding the first
    /// `bench/contacts.csv` to a project that had only a sheet, or putting a snapshot's members
    /// back after a reopen. The path must lie under one of the eleven version 1 directories, and
    /// the bytes are kept exactly as given.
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
        // The journal names the new bytes first; a refusal stages nothing.
        let changes = self.source_changes(std::iter::once((path.as_str(), Some(&staged))))?;
        // Record the evidence role before the journal can publish the bytes.
        // A crash between the two leaves no observation to claim.
        self.write_role_intent(&path, Some(&staged))?;
        self.journal_changes("stage", &changes)?;
        self.put_staged(&path, staged);
        if review_document(&path) {
            self.review = self.rebuild_review();
        }
        Ok(())
    }

    /// Stage one generated source with its actual input paths and producing tool.
    ///
    /// A `derived` member must name what it was made from and what made it, which is also how a
    /// reopened snapshot rebuilds its dependency graph without any of the original caches.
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
        // A family that is itself derived reads its bytes and its inputs before they are staged:
        // a STEP export or a 3MF build must read, and must name the mechanical source it was
        // made from ([`crate::exchange::check_inputs`]).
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

    /// Rebuild the Openness review from the staged dependency inventory.
    ///
    /// Call it after the inventory member changes outside the edit path, such as when a project's
    /// first `requirements/dependencies.json` is staged.
    pub fn reload_review(&mut self) -> Result<(), Error> {
        self.review = self.rebuild_review();
        Ok(())
    }

    /// Remove one staged source, for a caller restoring a revision that no longer carries it.
    pub fn unstage_source(&mut self, path: &str) -> Option<Staged> {
        // An older drawing cannot erase the observations that keep a unit out of service.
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

    /// Track one result target and the exact sources it read.
    ///
    /// This is what makes a later edit able to say which results it makes stale and which it
    /// leaves alone. [`Session::run`] calls it for the job it is about to dispatch, and
    /// [`Session::open`] calls it for every `derived` member of the snapshot, which is how a
    /// reopened project knows its dependency graph without the originating caches.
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

    /// The result targets this session tracks, in reference order.
    pub fn tracked_results(&self) -> Vec<&ObjectRef> {
        self.tracked.keys().collect()
    }

    /// Install the writer a discipline's own module uses to turn its typed edit into source bytes.
    ///
    /// The session stages bytes and publishes them as one guarded edit; it does not know how to
    /// rewrite a layout or a recipe, and it must not pretend to. A discipline registers its writer
    /// here. Each family is registered against the one writer that writes it
    /// ([`crate::sources::family_writer`]); without this discipline's writer an edit of it is
    /// refused, naming the families that stay read-only, and an installed writer may only return
    /// files of its own discipline's families.
    pub fn install_writer(&mut self, discipline: Discipline, writer: Writer) {
        self.writers.insert(discipline, writer);
    }

    /// An empty session over a fresh journal home.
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

    /// A session over `store`, kept in `home`, with nothing staged and nothing saved.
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

    /// Stage one source, assigning it an incremental input slot.
    fn put_staged(&mut self, path: &str, staged: Staged) {
        self.replace_staged(path, staged);
    }

    /// The caller can put the displaced member straight into its undo record.
    fn replace_staged(&mut self, path: &str, staged: Staged) -> Option<Staged> {
        let slot = self.slot_of(path);
        self.engine.set(slot, Fact(staged.digest.clone()));
        self.review.bind_payload(path, &staged.digest);
        let previous = self.staged.insert(path.to_owned(), staged);
        self.drawings.changed(path);
        self.member_version = self.member_version.wrapping_add(1);
        previous
    }

    /// The journal changes that make its source root hold each `(path, member)` as given: new or
    /// changed bytes for a source or reference member, a removal for a member that is gone or
    /// derived. A derived member is a cache rebuilt from its inputs ([`Session::open_in`]), so it
    /// is never a source blob. Paths whose blob is already the root's are left out.
    pub(super) fn source_changes<'a>(
        &self,
        members: impl Iterator<Item = (&'a str, Option<&'a Staged>)>,
    ) -> Result<Vec<SourceChange>, Error> {
        let root = self.store.source_files()?;
        Ok(blobs::differences(&root, self.journal_members(members)?))
    }

    /// Validate evidence before giving the journal the proposed source bytes.
    /// Generated outputs stay outside the journal, including on undo.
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

    /// Records in the journal every source member staged outside an edit — a project's first
    /// sources, a reopened snapshot's members, a scene re-encoded at save — so that the journal's
    /// newest receipt names the scene revision together with exactly the sources staged now.
    /// Nothing is written when they already match.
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

    /// One journal record of `changes` alone, with no scene op; nothing when there are none.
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

    /// Every source and reference member, with its bytes, as the journal's newest receipt names
    /// them beside the scene revision: the one set of project sources the journal holds.
    pub fn journal_sources(&self) -> Result<BTreeMap<String, Vec<u8>>, Error> {
        let mut out = BTreeMap::new();
        for (path, blob) in self.store.source_files()? {
            out.insert(path.to_string(), self.store.blob(&blob)?);
        }
        Ok(out)
    }

    /// Remove one staged member, and say so to every result that read it: its input becomes
    /// absent, so a result made from the removed bytes is stale rather than current.
    fn drop_staged(&mut self, path: &str) -> Option<Staged> {
        if let Some(slot) = self.slots.get(path).copied() {
            self.engine.set(slot, Fact(String::new()));
        }
        let previous = self.staged.remove(path)?;
        self.drawings.changed(path);
        self.member_version = self.member_version.wrapping_add(1);
        Some(previous)
    }

    /// The incremental input slot of one source path, assigning one on first sight.
    fn slot_of(&mut self, path: &str) -> u32 {
        if let Some(slot) = self.slots.get(path) {
            return *slot;
        }
        let slot = self.next_slot;
        self.next_slot += 1;
        self.slots.insert(path.to_owned(), slot);
        slot
    }

    /// The incremental query of one result target, assigning one on first sight.
    fn query_of(&mut self, target: &ObjectRef) -> u32 {
        if let Some(tracked) = self.tracked.get(target) {
            return tracked.query;
        }
        let query = self.next_slot;
        self.next_slot += 1;
        query
    }

    /// The staged path that owns one key.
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

    /// Select only a pin drawn by this exact instance of a sheet. A
    /// deleted instance does not resolve through a surviving sibling.
    pub fn sheet_member(&self, key: &ObjectKey) -> Option<String> {
        sheet_member(&self.staged, key)
    }

    /// The first staged member matching a registered name or extension under `prefix`.
    fn first_under(&self, prefix: &str, suffix: &str) -> Option<String> {
        self.staged
            .keys()
            .find(|path| path.starts_with(prefix) && crate::sources::matches_name(path, suffix))
            .cloned()
    }

    /// A resolved scene object: the typed design, not a source file.
    fn scene_resolved(&self, object: &ObjectRef) -> Resolved {
        Resolved {
            object: object.clone(),
            revision: self.base.clone(),
            kind: object.key.kind(),
            value: None,
            links: Vec::new(),
        }
    }

    /// Rebuild the Openness review from the staged inventory alone.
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
        // The recorded decisions come back with the revision they were recorded against. A
        // document that cannot be restored leaves every item undecided, which blocks adoption
        // rather than passing it: an unreadable decision is no decision.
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
            // Only the process-local journal home this session created. Never project data.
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

/// The experiment a job spec belongs to: its `experiment` setting, or the kind itself.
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

/// The dependency inventory member of a package, if it declares one.
fn inventory_path(files: &[lince_ailuros_package::FileEntry]) -> Option<PackagePath> {
    files
        .iter()
        .find(|file| file.path.as_str() == "requirements/dependencies.json")
        .map(|file| file.path.clone())
}

/// Stream one member whole.
fn read_member(source: &mut dyn read::Source, path: &str) -> Result<Vec<u8>, Error> {
    use std::io::Read as _;
    let mut reader = source.open(path)?;
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).map_err(|error| {
        Error::from(lince_ailuros_package::Error::CorruptMember {
            path: path.to_owned(),
            detail: error.to_string(),
        })
    })?;
    Ok(bytes)
}

/// A process-local journal home for one session, under the system temporary directory.
///
/// This is not the project file: the project's path is the caller's grant and this crate never
/// names it. The directory holds only the journal, its chunks and the draft, and
/// [`Session::new_project`] and [`Session::open`] remove it when the session drops.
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

/// The capabilities a session offers with no job runner configured.
///
/// Every editor whose family is registered is available; every job kind is unavailable until a
/// runner reports otherwise ([`Session::offer`]). That ordering is deliberate: editing a project
/// never depends on a provider, and claiming a job is available before a runner says so is the
/// mistake this default exists to prevent.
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

/// The capability id of one source family's editor.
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

/// The one valid, empty source a new project starts with, and the entry that names it.
///
/// [`Seed::Sheet`] delegates to `lince_ecad::kicad::sheet::blank_files`, which authors a complete
/// KiCad project: the project file, one root sheet with fresh identities, the project-local
/// symbol library and both library tables. No board, and no example parts.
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

/// One valid, empty versioned JSON document: a schema, a name and an empty list.
/// The hole spacing of a blank protoboard: 0.1 in, the common solderless board's.
const PROTOBOARD_PITCH_NM: i64 = 2_540_000;

fn blank_json(schema: &str, list: &str, name: &str) -> String {
    format!("{{\n  \"schema\": \"{schema}\",\n  \"name\": \"{name}\",\n  \"{list}\": []\n}}\n")
}

/// An immutable revision identity derived from the exact content of a snapshot.
///
/// The same bytes always produce the same revision, so an unchanged byte copy keeps its revision
/// and changed contents always get a fresh one. The identity is content-derived, which is why it
/// can be issued offline and why two installations agree on it without talking.
pub fn revision_of(
    project: &ProjectId,
    entry: &str,
    members: &BTreeMap<String, Staged>,
) -> RevisionId {
    revision_except(project, entry, members, None)
}

/// Reconstruct the snapshot inspected immediately before a single result
/// was added. It uses the same ordering, domain, roles and bytes as a save.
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
