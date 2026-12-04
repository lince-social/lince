//! The lesson engine, first slice (P-50; Elements' spec "lesson", PARITY TU1–TU40; HANDOFF's
//! approved design).
//!
//! Lessons come from the external handbook's practice declaration and run on the reviewed runner of
//! `lince-practice` (`practice::Runner`), driven on the Content thread. The card is Elements'
//! (`lince-workspace::tutorial`): it shows what the Program sets in `Model::lesson` and hands back
//! what the user chose (`Op::Tutorial`). Content does no I/O for lessons: a worker reads the handbook
//! and the saved progress at start ([`install`]), then stays as the progress's writer (the newest
//! progress, replaced atomically, after every card command).
//!
//! A lesson starts with `TutorialOp::Start { page, mode }`: the palette's practice rows and the card's
//! "Start another page" (TU11) list `Model::lesson_pages`, the pages a lesson starts from, which the
//! Program sets once the handbook is read. A page names an authored start, a lesson's subject (its
//! first step) or a step (that step). Starting while a lesson runs discards that one first (TU2).
//! Starting remembers
//! the workspace shown and edit mode, creates the workspace "Instinct practice" and shows it (TU3).
//! Reading steps advance. Close shows the summary. Keep goes back and keeps the practice
//! workspace. Discard goes back and trashes it for good: purged at the next start, listed nowhere at
//! once. A step that waits for the user names its control (`instinct::target`): the card finds it,
//! the Stage cuts it out, and Assisted gates the rest (TU13–TU15, TU26–TU28). Close asks the
//! sample Cell to stop what it does by itself, and the summary says how that stands (I68).
//!
//! **A step's operation** (the second slice, P-81). Components report what the user did as named
//! operations (`World::report_operation`: Boards' B-46, the Todo's); [`performs`] maps each name
//! to the practice operation it performs. The reports are taken at the end of every Content turn,
//! lesson or not, so the list never grows.
//! - TU17: the user may do the operation in the practice workspace and then press Next; its
//!   result was seen, so the step is Practiced without doing it again. Doing it without pressing
//!   Next does not advance.
//! - TU18: otherwise Next (or Perform, TU19) performs it where a sample can be made here — the
//!   sample notice is shown and dismissed through the notice log — or waits for a component to confirm
//!   it; with no result within 30 s the failure line shows and Retry is offered.
//! - TU20: off the practice workspace nothing counts, and Next says to return.
//! - An operation no component reports and no sample exists for stays as in the first slice: Next says
//!   so, and Skip records it Unavailable. The samples that change Records wait for the sample Cell
//!   (TU4), so that practising never touches personal Records.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, OnceLock, mpsc};

use lince_content::reactive::RtExt;
use lince_content::vocab::ItemId;
use lince_content::world::{ShellEvent, World};
use lince_practice::practice::{
    LearningProgress, Lesson, Mode as RunMode, Observation, Operation, Phase, Progress, Runner,
};
use lince_scene::Pid;
use lince_workspace::Workspace;
use lince_workspace::tutorial::{Lesson as Card, LessonPage, Mode as CardMode, TutorialOp};
use utils::diagnostics::Diagnostics;

use crate::adding::Adder;

/// The practice workspace's name (TU3).
pub const WORKSPACE_NAME: &str = "Instinct practice";
/// The saved progress, in the data directory (TU36: the product's name and format).
pub const PROGRESS_FILE: &str = "instinct-progress.json";
/// How long a performed operation may take to confirm (TU18).
const TIMEOUT_MS: u64 = 30_000;
/// The most a progress file may hold.
const PROGRESS_LIMIT: u64 = 1 << 20;

/// TU9.
pub const NO_INSTRUCTION: &str =
    "This instruction is unavailable. Skip, choose another page or Close.";
/// A ready reading step.
pub const READY_READING: &str = "Use Next to continue. Skip leaves it unchanged.";
/// A ready step that names an operation.
pub const READY_OPERATION: &str = "Use Next to perform it. Skip leaves it unchanged.";
/// A ready step whose operation a component confirms (TU22, without the highlight yet).
pub const READY_TRY: &str =
    "Try the action in this workspace, or use Next to perform it. Skip leaves it unchanged.";
/// The same step once the user did it (TU17).
pub const READY_SEEN: &str =
    "Its result was seen. Use Next to confirm it; Skip leaves it unchanged.";
/// Next or Perform on an operation no component reports and no sample exists for yet.
pub const NOT_YET: &str = "This sample action is not available yet. Skip records it as unavailable; Close is always available.";
/// TU18's wait.
pub const WAITING: &str =
    "Waiting for the feature to confirm the result. Skip, Free and Close remain available.";
/// TU20.
pub const RETURN: &str = "Return to the practice workspace, switch to Free or Close.";
/// Dismissing the sample notice before it was shown.
pub const NO_SAMPLE_NOTICE: &str = "Open the sample feedback first, or Skip.";
/// The sample notice's message; its source is "Instinct practice {session}".
pub const SAMPLE_NOTICE: &str = "The prepared sample action was confirmed.";
/// TU21.
pub const FINISHED: &str =
    "This page is finished. Choose another page or Close to review the practice samples.";
/// TU29.
const STOPPED: &str = "Practice stopped.";
/// I68: the closed lesson's sample automation, while it stops and once it stopped.
pub const QUIETING: &str =
    "Stopping sample automation. Interaction is already restored. Discard remains available.";
pub const QUIET: &str = "Sample automation is stopped.";
/// TU3.
pub const NO_WORKSPACE: &str = "Could not create a practice workspace. Reading remains available.";
/// TU32, without a sample Cell in this slice.
pub const KEPT: &str = "Kept the practice workspace.";
/// TU31, without a sample Cell in this slice.
pub const DISCARDED: &str = "Discarded the practice workspace. Personal Records were untouched.";

/// The handbook's source was set up for this process ([`set_up_source`]): nothing loads it before.
static SOURCE_SET_UP: OnceLock<()> = OnceLock::new();

/// Whether `value` may be the handbook's source (`LINCE_CONTENT`): empty (no handbook), or an
/// absolute local path that exists outside `owner`, the owner's Lince directory.
pub fn check_content(value: &str, owner: Option<&Path>) -> Result<(), String> {
    if value.is_empty() {
        return Ok(());
    }
    let path = Path::new(value.strip_prefix("file://").unwrap_or(value));
    if !path.is_absolute() {
        return Err(format!(
            "LINCE_CONTENT is not an absolute local path ({value})"
        ));
    }
    let real = path
        .canonicalize()
        .map_err(|e| format!("LINCE_CONTENT ({value}): {e}"))?;
    if let Some(owner) = owner {
        let owner_real = owner.canonicalize().unwrap_or_else(|_| owner.to_path_buf());
        if path.starts_with(owner) || real.starts_with(&owner_real) {
            return Err(format!(
                "LINCE_CONTENT ({value}) is inside the owner's Lince directory"
            ));
        }
    }
    Ok(())
}

/// Sets up where the handbook comes from and where its library keeps its catalogue, before anything
/// loads it (P-51): `LINCE_CONTENT` must pass [`check_content`], and the library's root is
/// `library_root`, in the development data directory, so loading never reads or writes the owner's
/// configuration (without it `lince-practice` keeps its catalogue under `~/.config/lince`).
pub fn set_up_source(library_root: PathBuf, owner: Option<&Path>) -> Result<(), String> {
    let value = std::env::var("LINCE_CONTENT").map_err(|_| "LINCE_CONTENT is not set, so the handbook would be looked for in the owner's configuration".to_string())?;
    check_content(&value, owner)?;
    lince_practice::content::set_library_root(library_root).map_err(|root| {
        format!(
            "the content library's root ({}) was set already or the handbook was loaded before",
            root.display()
        )
    })?;
    let _ = SOURCE_SET_UP.set(());
    Ok(())
}

/// The product's handbook, for the product's run (`product`): its source is the product's own
/// (`LINCE_CONTENT` as the user or the package set it, else Lince's default), and the library
/// keeps its catalogue where Lince keeps it, in the product's configuration. Nothing is set;
/// this only says the choice was made, so the handbook may be loaded.
pub fn use_product_source() {
    let _ = SOURCE_SET_UP.set(());
}

/// The practice operation a component's named operation performs (`World::report_operation`): Boards'
/// (B-46: the notifications, the calendar, the threads, the assertion editor, the ontology) and
/// the Todo's (`05ah` #35). A step that names the operation is confirmed when a component reports one
/// of its names.
pub fn performs(name: &str) -> Option<Operation> {
    use lince_boards::{assertions, calendar, notifications, ontology, threads};
    use lince_components::todo;
    const NAMES: [(&str, Operation); 20] = [
        (notifications::OP_OPEN, Operation::ShowNotice),
        (notifications::OP_CLOSE_TOAST, Operation::DismissNotice),
        (notifications::OP_DELETE, Operation::DismissNotice),
        (notifications::OP_DELETE_ALL, Operation::DismissNotice),
        (calendar::OP_OPEN_DATED, Operation::OpenDatedRecord),
        (threads::OP_SEND, Operation::SendPracticeMessage),
        (assertions::editor::OP_ASSERT, Operation::ApplyAssertion),
        (ontology::OP_CREATE_LINGUA, Operation::ReadVocabulary),
        (ontology::OP_CREATE_CONCEPT, Operation::ReadVocabulary),
        (ontology::OP_CONNECT_PARENT, Operation::ReadVocabulary),
        (ontology::OP_ASSERT, Operation::ReadVocabulary),
        (ontology::OP_IDENTITY, Operation::ReadVocabulary),
        (todo::OP_COMPLETE, Operation::CompleteTask),
        (todo::OP_UNDO, Operation::UndoTask),
        (lince_life::karma::sim::OP_SIMULATE, Operation::PreviewRule),
        (lince_life::karma::OP_SAVE_RULE, Operation::RunRule),
        (lince_life::karma::OP_PAUSE_RULE, Operation::PauseRule),
        (lince_life::frequency::OP_SAVE, Operation::CreateFrequency),
        (lince_life::castle::timer::OP_START, Operation::StartTimer),
        (lince_life::castle::timer::OP_STOP, Operation::StopTimer),
    ];
    NAMES
        .iter()
        .find(|(named, _)| *named == name)
        .map(|(_, operation)| *operation)
        .or_else(|| crate::instinct::performs(name))
}

/// The practice operations some component's named operation performs: those a step can be confirmed
/// for by the user doing it.
fn confirmable(operation: Operation) -> bool {
    if matches!(operation, Operation::StartTimer | Operation::StopTimer) {
        return true;
    }
    matches!(
        operation,
        Operation::ReadRecord
            | Operation::InspectFiote
            | Operation::AddShaderExample
            | Operation::ShowNotice
            | Operation::DismissNotice
            | Operation::OpenDatedRecord
            | Operation::SendPracticeMessage
            | Operation::ApplyAssertion
            | Operation::ReadVocabulary
            | Operation::CompleteTask
            | Operation::UndoTask
            | Operation::PreviewRule
    ) || crate::instinct::confirmable(operation)
}

/// A page's text as a lesson shows it: without the triple quotes a long body is written in.
fn teaching_text(body: &str) -> &str {
    let body = body.trim();
    body.strip_prefix("\"\"\"")
        .and_then(|b| b.strip_suffix("\"\"\""))
        .map_or(body, str::trim)
}

/// The handbook as lessons read it.
pub struct Handbook {
    /// The practice lessons, then the reading ones: a subject is looked up in that order.
    lessons: Vec<&'static Lesson>,
    /// Each page's title and text, by slug.
    texts: HashMap<&'static str, (&'static str, &'static str)>,
    /// The pages in the handbook's order, each with the page it refers to.
    pages: Vec<(&'static str, Option<&'static str>)>,
    /// The authored starts: a page's lesson subject and step.
    starts: HashMap<&'static str, (&'static str, usize)>,
}

impl Handbook {
    pub fn new(
        lessons: Vec<&'static Lesson>,
        texts: HashMap<&'static str, (&'static str, &'static str)>,
        pages: Vec<(&'static str, Option<&'static str>)>,
        starts: HashMap<&'static str, (&'static str, usize)>,
    ) -> Handbook {
        Handbook {
            lessons,
            texts,
            pages,
            starts,
        }
    }

    /// The external handbook (`lince-practice`), once its source is set up; `None` when there is
    /// none or its practice declaration leaves no lessons (TU37). Reads files: never on the Content
    /// thread.
    pub fn load() -> Result<Option<Handbook>, String> {
        if SOURCE_SET_UP.get().is_none() {
            return Err("the handbook's source is not set up".into());
        }
        let Some(publication) = lince_practice::content::publication()? else {
            return Ok(None);
        };
        let lessons: Vec<&'static Lesson> = lince_practice::practice::lessons()
            .iter()
            .chain(lince_practice::handbook::reading())
            .collect();
        if lessons.is_empty() {
            return Ok(None);
        }
        let mut texts = HashMap::new();
        for r in publication
            .documents
            .iter()
            .flat_map(|d| &d.project.records)
        {
            if let Some(slug) = r.slug.as_deref() {
                texts
                    .entry(slug)
                    .or_insert((r.head.as_str(), teaching_text(&r.body)));
            }
        }
        let pages: Vec<(&'static str, Option<&'static str>)> = lince_practice::handbook::pages()
            .iter()
            .map(|p| (p.slug, p.reference))
            .collect();
        let mut starts = HashMap::new();
        let names = pages
            .iter()
            .map(|p| p.0)
            .chain(lessons.iter().map(|l| l.subject))
            .chain(lessons.iter().flat_map(|l| l.steps.iter().map(|s| s.slug)));
        for name in names {
            if let Some(start) = lince_practice::content::start(name) {
                starts.insert(name, start);
            }
        }
        Ok(Some(Handbook::new(lessons, texts, pages, starts)))
    }

    /// The lesson and step page `page` starts: its authored start, else the lesson of that subject
    /// (its first step), else the lesson with that step.
    pub fn resolve(&self, page: &str) -> Option<(&'static Lesson, usize)> {
        let of_subject = |subject: &str, step: usize| {
            self.lessons
                .iter()
                .copied()
                .find(|l| l.subject == subject && step < l.steps.len())
                .map(|l| (l, step))
        };
        if let Some(&(subject, step)) = self.starts.get(page) {
            return of_subject(subject, step);
        }
        of_subject(page, 0).or_else(|| {
            self.lessons
                .iter()
                .copied()
                .find_map(|l| l.steps.iter().position(|s| s.slug == page).map(|i| (l, i)))
        })
    }

    /// A page's title, else its slug.
    fn title(&self, slug: &'static str) -> &'static str {
        self.texts.get(slug).map_or(slug, |t| t.0)
    }

    /// A page's text, if it has one.
    fn text(&self, slug: &str) -> Option<&'static str> {
        self.texts.get(slug).map(|t| t.1).filter(|t| !t.is_empty())
    }

    /// The first page after `subject`'s that starts a lesson (TU10's Continue).
    fn next_page(&self, subject: &str) -> Option<&'static str> {
        let at = self
            .pages
            .iter()
            .position(|&(slug, reference)| slug == subject || reference == Some(subject))?;
        self.pages[at + 1..]
            .iter()
            .map(|p| p.0)
            .find(|p| self.resolve(p).is_some())
    }

    /// The pages a lesson starts from: those of the handbook in its order, then the lessons'
    /// subjects no page names.
    pub fn starting_pages(&self) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = self
            .pages
            .iter()
            .map(|p| p.0)
            .filter(|p| self.resolve(p).is_some())
            .collect();
        for l in &self.lessons {
            if !out.contains(&l.subject) {
                out.push(l.subject);
            }
        }
        out
    }
}

/// TU35: a lesson is Practiced when every step is; otherwise Unavailable, Skipped or Visited, in
/// that order of precedence.
pub fn lesson_state(lesson: &Lesson, p: &LearningProgress) -> Progress {
    let any = |want: Progress| lesson.steps.iter().any(|s| p.0.get(s.slug) == Some(&want));
    if lesson
        .steps
        .iter()
        .all(|s| p.0.get(s.slug) == Some(&Progress::Practiced))
    {
        Progress::Practiced
    } else if any(Progress::Unavailable) {
        Progress::Unavailable
    } else if any(Progress::Skipped) {
        Progress::Skipped
    } else {
        Progress::Visited
    }
}

/// The saved progress (empty when there is none or it does not read).
pub fn read_progress(path: &Path) -> LearningProgress {
    let small = std::fs::metadata(path).is_ok_and(|m| m.len() <= PROGRESS_LIMIT);
    small
        .then(|| std::fs::read(path).ok())
        .flatten()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Writes the progress file in place of the old one, atomically: a file beside it, synced, renamed
/// over it, the directory synced.
pub fn write_progress(path: &Path, p: &LearningProgress) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(p).map_err(std::io::Error::other)?;
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("the progress file has no directory"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    std::fs::File::open(dir)?.sync_all()
}

/// Where the handbook comes from.
pub enum Source {
    /// The external handbook (`lince-practice`), loaded on the worker.
    External,
    /// This handbook (tests).
    #[cfg(test)]
    Given(Handbook),
}

/// The handbook's state on the Content thread.
enum Book {
    Loading,
    Ready(Rc<Handbook>),
    Missing(Arc<str>),
}

/// A lesson that runs.
struct Running {
    runner: Runner,
    /// Where the user was: the workspace shown and whether edit mode was on.
    left: Pid,
    edit: bool,
    /// The practice workspace (`None`: it could not be made) and its Stage workspace once placed.
    practice: Option<Pid>,
    stage: Option<u8>,
    /// Close was chosen: the summary with Keep and Discard (TU30).
    closed: bool,
    /// The step whose operation a component reported while it was the current one (TU17): its result
    /// was seen.
    seen: Option<usize>,
    /// The sample notice this lesson reported (its id in the notice log), until it is dismissed.
    notice: Option<u64>,
}

impl Running {
    /// Whether the practice workspace is the one the canvas shows (TU20).
    fn on_practice(&self, canvas: Option<u8>) -> bool {
        self.stage.is_some() && self.stage == canvas
    }

    /// What Next (or Perform) observes of the current step (TU17–TU20): a reading step viewed; an
    /// operation whose result was seen, complete; one a sample exists for here, performed through
    /// `log` (the sample notice shown, or dismissed); one a component confirms, waited for; off the
    /// practice workspace, the line that says to return; any other, not available yet.
    fn observe(&mut self, canvas: Option<u8>, log: &Diagnostics) -> Observation {
        let Some(operation) = self.runner.current().and_then(|s| s.operation) else {
            return Observation::Viewed;
        };
        if !confirmable(operation) {
            return Observation::Unavailable(NOT_YET.into());
        }
        if !self.on_practice(canvas) {
            return Observation::Failed(RETURN.into());
        }
        if self.seen.take() == Some(self.runner.step) {
            return Observation::Complete;
        }
        match operation {
            Operation::ShowNotice => {
                let source = format!("Instinct practice {}", self.runner.session);
                log.report(&source, SAMPLE_NOTICE);
                self.notice = log
                    .snapshot()
                    .1
                    .into_iter()
                    .find(|n| n.source == source)
                    .map(|n| n.id);
                Observation::Complete
            }
            Operation::DismissNotice => match self.notice.take() {
                Some(id) => {
                    log.dismiss(id);
                    Observation::Complete
                }
                None => Observation::Failed(NO_SAMPLE_NOTICE.into()),
            },
            _ => Observation::Waiting,
        }
    }

    /// Components reported `done` in this turn: one that performs the current step's operation, on the
    /// practice workspace, is its result seen. A step waiting for it (or whose wait ran out) is
    /// done at once; a ready one at its next Next (TU17). `None` when no report concerns the step;
    /// else whether the step was done.
    fn reported(&mut self, canvas: Option<u8>, done: &[(ItemId, Arc<str>)]) -> Option<bool> {
        if self.closed || !self.on_practice(canvas) {
            return None;
        }
        let wanted = self.runner.current().and_then(|s| s.operation)?;
        if !done.iter().any(|(_, name)| performs(name) == Some(wanted)) {
            return None;
        }
        let ticket = match &self.runner.phase {
            Phase::Waiting { ticket, .. } => Some(*ticket),
            Phase::Failed { ticket, .. } => *ticket,
            _ => None,
        };
        match ticket {
            Some(ticket) => {
                self.runner.response(ticket, Observation::Complete);
                Some(true)
            }
            None => {
                self.seen = Some(self.runner.step);
                Some(false)
            }
        }
    }

    /// The lesson ends or gives way: its sample notice goes (TU29).
    fn clean(&mut self, log: &Diagnostics) {
        if let Some(id) = self.notice.take() {
            log.dismiss(id);
        }
    }
}

/// The lesson engine's state on the Content thread (a World extension).
pub struct Lessons {
    components: Workspace,
    book: RefCell<Book>,
    progress: RefCell<LearningProgress>,
    running: RefCell<Option<Running>>,
    sessions: Cell<u64>,
    /// The Stage workspace the first output's canvas shows.
    canvas: Cell<Option<u8>>,
    /// The progress's writer (the worker).
    saver: Option<mpsc::Sender<LearningProgress>>,
    /// The Content thread's time in the last start, in ns (the start's own work; the card is
    /// built in the turn's flush after it).
    #[cfg(feature = "measure")]
    pub last_start_ns: Cell<u64>,
    /// The Stage's thread, for the practice workspace's placement (kept for the next slice's
    /// samples).
    adder: Adder,
    /// The notice log the sample notice is reported to: the process's own.
    log: Diagnostics,
    /// Whether the closed lesson's sample automation stopped (the old `practice/cleanup.rs`): the
    /// lesson's session, and the answer once it came.
    quiet: RefCell<Option<(u64, Option<Result<(), String>>)>>,
}

/// A running lesson's workspace keeps its settings in memory until it is kept.
pub fn temporary_workspace(w: &World, pid: Pid) -> bool {
    w.ext::<Lessons>().is_some_and(|ls| {
        ls.running
            .borrow()
            .as_ref()
            .is_some_and(|run| run.practice == Some(pid))
    })
}

fn open_waiting_record(w: &mut World, ls: &Lessons) {
    let pid = ls
        .running
        .borrow()
        .as_ref()
        .filter(|run| {
            run.on_practice(ls.canvas.get())
                && !run.closed
                && matches!(run.runner.phase, Phase::Waiting { .. })
                && run.runner.current().and_then(|s| s.operation) == Some(Operation::ReadRecord)
        })
        .and_then(|run| run.practice);
    if let Some(pid) = pid {
        crate::practice::open_record(w, pid);
    }
}

pub fn practice_ready(w: &mut World, source: &str) {
    let Some(ls) = w.ext::<Lessons>() else { return };
    let active = ls
        .running
        .borrow()
        .as_ref()
        .and_then(|r| r.practice)
        .and_then(|p| crate::practice::source(w, p));
    if active.as_deref() == Some(source) {
        open_waiting_record(w, &ls);
        set_card(w, &ls);
    }
}

pub fn practice_failed(w: &mut World, source: &str, detail: String) {
    let Some(ls) = w.ext::<Lessons>() else { return };
    if let Some(run) = ls.running.borrow_mut().as_mut()
        && run
            .practice
            .and_then(|pid| crate::practice::source(w, pid))
            .as_deref()
            == Some(source)
    {
        run.runner.phase = Phase::Unavailable(detail.clone());
    }
    w.notices
        .push(format!("Instinct practice: {detail}").into());
    set_card(w, &ls);
}

/// The wall clock in Unix ms.
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn card_mode(m: RunMode) -> CardMode {
    match m {
        RunMode::Free => CardMode::Free,
        RunMode::Assisted => CardMode::Assisted,
    }
}

fn run_mode(m: CardMode) -> RunMode {
    match m {
        CardMode::Free => RunMode::Free,
        CardMode::Assisted => RunMode::Assisted,
    }
}

/// Installs the lesson engine on the Content thread: the worker reads the saved progress (in
/// `data`) and the handbook, hands them over, then writes the progress whenever asked (`lower`
/// lowers its priority first: file work never competes with the frontend, `05n` §7).
pub fn install(
    w: &mut World,
    components: &Workspace,
    adder: Adder,
    source: Source,
    data: &Path,
    lower: Box<dyn FnOnce() + Send>,
) {
    let (tx, rx) = mpsc::channel::<LearningProgress>();
    let path = data.join(PROGRESS_FILE);
    let poster = w.poster();
    let worker = std::thread::Builder::new()
        .name("lessons".into())
        .spawn(move || {
            lower();
            let progress = read_progress(&path);
            let (handbook, book) = match source {
                Source::External => {
                    let handbook = Handbook::load();
                    let book = match &handbook {
                        Ok(_) => crate::instinct::read_book(),
                        Err(e) => crate::instinct::no_book(e),
                    };
                    (handbook, Some(book))
                }
                #[cfg(test)]
                Source::Given(h) => (Ok(Some(h)), None),
            };
            poster.post(move |w: &mut World| {
                if let Some(book) = book {
                    crate::instinct::set_book(w, book);
                }
                loaded(w, handbook, progress)
            });
            while let Ok(mut p) = rx.recv() {
                while let Ok(newer) = rx.try_recv() {
                    p = newer;
                }
                if let Err(e) = write_progress(&path, &p) {
                    eprintln!("lince-interface: the learning progress could not be saved: {e}");
                }
            }
        });
    let book = match &worker {
        Ok(_) => Book::Loading,
        Err(e) => Book::Missing(Arc::from(format!("The handbook could not be read: {e}"))),
    };
    let ls = Rc::new(Lessons {
        components: components.clone(),
        book: RefCell::new(book),
        progress: RefCell::default(),
        running: RefCell::new(None),
        sessions: Cell::new(0),
        canvas: Cell::new(None),
        saver: worker.is_ok().then_some(tx),
        #[cfg(feature = "measure")]
        last_start_ns: Cell::new(0),
        adder,
        log: Diagnostics::global(),
        quiet: RefCell::new(None),
    });
    w.set_ext(ls.clone());
    let areas = lince_workspace::areas::Areas::of(w);
    let placed = components.model().placed;
    w.effect(move |w| {
        w.get(areas.generation);
        w.with(placed, |_| ());
        w.untrack(|w| {
            if prepare_components(w, &ls) {
                set_card(w, &ls);
            }
        });
    });
    w.on_turn_end(Rc::new(|w: &mut World| {
        if w.ops.done.is_empty() {
            return;
        }
        let mut done = std::mem::take(&mut w.ops.done);
        let Some(ls) = w.ext::<Lessons>() else { return };
        let source = ls
            .running
            .borrow()
            .as_ref()
            .and_then(|run| run.practice)
            .and_then(|pid| crate::practice::source(w, pid));
        let screen: Vec<(ItemId, Arc<str>)> = done
            .iter()
            .filter(|(_, name)| performs(name).is_some_and(crate::instinct::of_the_screen))
            .cloned()
            .collect();
        if let Some(source) = source {
            done.retain(|(item, name)| {
                performs(name).is_none_or(|op| !op.needs_cell())
                    || w.cell_source(*item) == Some(&source)
            });
        }
        done.extend(screen);
        let canvas = ls.canvas.get();
        let pausing = ls
            .running
            .borrow()
            .as_ref()
            .and_then(|run| run.runner.current())
            .and_then(|s| s.operation)
            == Some(Operation::PauseRule);
        let concerned = ls
            .running
            .borrow_mut()
            .as_mut()
            .and_then(|run| run.reported(canvas, &done));
        if pausing && concerned.is_some() {
            open_paused_histories(w, &done);
        }
        if let Some(step_done) = concerned {
            if step_done {
                save_progress(&ls);
            }
            set_card(w, &ls);
        }
    }));
    w.on_shell(Rc::new(|w: &mut World, ev: &ShellEvent| {
        if let ShellEvent::WorkspaceShown {
            output: 0,
            workspace,
        } = *ev
            && let Some(ls) = w.ext::<Lessons>()
        {
            ls.canvas.set(Some(workspace));
            set_card(w, &ls);
        }
    }));
    w.on_command(
        lince_wire::screen::command::TUTORIAL_RELEASE,
        Rc::new(|w: &mut World, _item, _seq| {
            if let Some(ls) = w.ext::<Lessons>() {
                end(w, &ls, true);
            }
        }),
    );
}

/// The Karma Castles that reported pausing a rule among `done` open its history.
fn open_paused_histories(w: &mut World, done: &[(ItemId, Arc<str>)]) {
    let Some(life) = w.ext::<crate::life::Installed>() else {
        return;
    };
    for (item, name) in done {
        if performs(name) == Some(Operation::PauseRule) {
            life.life.karma_open_paused_history(w, *item);
        }
    }
}

/// The worker's handbook and progress, on the Content thread: the pages a lesson starts from are
/// listed (the palette's practice rows, the card's "Start another page").
fn loaded(w: &mut World, handbook: Result<Option<Handbook>, String>, progress: LearningProgress) {
    let Some(ls) = w.ext::<Lessons>() else { return };
    crate::instinct::progress(w, &progress);
    *ls.progress.borrow_mut() = progress;
    let book = match handbook {
        Ok(Some(h)) => {
            let pages: Vec<LessonPage> = h
                .starting_pages()
                .into_iter()
                .map(|p| LessonPage {
                    page: Arc::from(p),
                    title: Arc::from(h.title(p)),
                })
                .collect();
            w.set(ls.components.model().lesson_pages, pages);
            Book::Ready(Rc::new(h))
        }
        Ok(None) => Book::Missing(Arc::from("No handbook with lessons is available.")),
        Err(e) => {
            eprintln!("lince-interface: no lessons: {e}");
            Book::Missing(Arc::from("The handbook could not be read."))
        }
    };
    *ls.book.borrow_mut() = book;
}

/// Whether the handbook has been read (with lessons or without).
#[cfg(test)]
pub fn ready(w: &World) -> bool {
    w.ext::<Lessons>()
        .is_some_and(|ls| !matches!(*ls.book.borrow(), Book::Loading))
}

/// Starts the lesson at handbook page `page` in `mode` (the interim command, Continue).
pub fn start(w: &mut World, page: &str, mode: RunMode) {
    #[cfg(feature = "measure")]
    let t0 = lince_wire::now_ns();
    let Some(ls) = w.ext::<Lessons>() else { return };
    let handbook = match &*ls.book.borrow() {
        Book::Ready(h) => Ok(h.clone()),
        Book::Loading => Err(Arc::from("The handbook is still loading.")),
        Book::Missing(why) => Err(why.clone()),
    };
    let handbook = match handbook {
        Ok(h) => h,
        Err(why) => return w.notices.push(why),
    };
    let Some((lesson, step)) = handbook.resolve(page) else {
        return w
            .notices
            .push(Arc::from(format!("No lesson starts at “{page}”.")));
    };
    let old = ls.running.borrow_mut().take();
    let (left, edit) = match old {
        Some(mut old) => {
            old.clean(&ls.log);
            if let Some(p) = old.practice {
                crate::practice::discard(w, p);
                crate::workspace::discard(w, p);
            }
            (old.left, old.edit)
        }
        None => (
            crate::workspace::active(w).unwrap_or(Pid::NIL),
            ls.components.edit_mode(w),
        ),
    };
    let session = ls.sessions.get() + 1;
    ls.sessions.set(session);
    let saved = ls.progress.borrow().clone();
    let first = lesson.steps.first().map(|s| s.slug);
    let before = first.and_then(|s| saved.0.get(s).copied());
    let mut runner = Runner::start(session, lesson, mode, saved);
    if step > 0 {
        runner.select(lesson, step);
        if let Some(s) = first {
            match before {
                Some(p) => runner.progress.0.insert(s.into(), p),
                None => runner.progress.0.remove(s),
            };
        }
    }
    let practice = crate::workspace::create(
        w,
        WORKSPACE_NAME,
        Box::new(move |w: &mut World, stage: Option<u8>| placed(w, session, stage)),
    );
    if practice.is_none() {
        w.notices.push(Arc::from(NO_WORKSPACE));
        crate::workspace::show(w, left);
    }
    *ls.running.borrow_mut() = Some(Running {
        runner,
        left,
        edit,
        practice,
        stage: None,
        closed: false,
        seen: None,
        notice: None,
    });
    if let Some(pid) = practice
        && lesson
            .steps
            .iter()
            .filter_map(|s| s.operation)
            .any(Operation::needs_cell)
    {
        crate::practice::prepare(w, &ls.adder, pid, lesson.subject);
    }
    save_progress(&ls);
    set_card(w, &ls);
    #[cfg(feature = "measure")]
    ls.last_start_ns
        .set(lince_wire::now_ns().saturating_sub(t0));
}

/// The practice workspace of lesson `session` placed by the Stage (or not: `None`): shown, unless
/// that lesson ended meanwhile (its workspace was discarded with it).
fn placed(w: &mut World, session: u64, stage: Option<u8>) {
    let Some(ls) = w.ext::<Lessons>() else { return };
    let show = {
        let mut r = ls.running.borrow_mut();
        let Some(run) = r.as_mut().filter(|run| run.runner.session == session) else {
            return;
        };
        match stage {
            Some(s) => {
                run.stage = Some(s);
                run.practice
            }
            None => {
                run.practice = None;
                w.notices.push(Arc::from(NO_WORKSPACE));
                None
            }
        }
    };
    if let Some(pid) = show {
        crate::workspace::show(w, pid);
    }
    set_card(w, &ls);
}

/// What the user chose: a page to start (the palette, the card's "Start another page"), or a card
/// command.
pub fn tutorial(w: &mut World, op: TutorialOp) {
    let Some(ls) = w.ext::<Lessons>() else { return };
    if let TutorialOp::Start { page, mode } = &op {
        return start(w, page, run_mode(*mode));
    }
    let then = {
        let mut r = ls.running.borrow_mut();
        let Some(run) = r.as_mut() else { return };
        let open = !run.closed;
        match op {
            TutorialOp::Mode(m) => {
                run.runner.switch_mode(run_mode(m));
                None
            }
            TutorialOp::Next | TutorialOp::Perform if open => {
                let observation = run.observe(ls.canvas.get(), &ls.log);
                run.runner.next(observation, now_ms(), TIMEOUT_MS);
                matches!(run.runner.phase, Phase::Waiting { .. })
                    .then_some(Then::Wait(run.runner.session))
            }
            TutorialOp::Skip if open => {
                run.runner.skip();
                None
            }
            TutorialOp::Retry if open => {
                let retry_cell = run.practice.filter(|pid| {
                    crate::practice::source(w, *pid).is_some()
                        && crate::practice::needs_retry(w, *pid)
                });
                let (lesson, step) = (run.runner.lesson, run.runner.step);
                run.runner.select(lesson, step);
                retry_cell.map(|pid| Then::Prepare(pid, lesson.subject))
            }
            TutorialOp::Close if open => {
                run.runner.close();
                run.closed = true;
                run.practice
                    .filter(|pid| crate::practice::source(w, *pid).is_some())
                    .map(|pid| Then::Quiet(run.runner.session, pid))
            }
            TutorialOp::Continue if matches!(run.runner.phase, Phase::Complete) => {
                Some(Then::Continue(run.runner.lesson.subject, run.runner.mode))
            }
            TutorialOp::Keep => Some(Then::End(false)),
            TutorialOp::Discard => Some(Then::End(true)),
            _ => None,
        }
    };
    match then {
        Some(Then::Prepare(pid, subject)) => {
            crate::practice::prepare(w, &ls.adder, pid, subject);
            set_card(w, &ls);
        }
        Some(Then::End(false)) => {
            let active = ls
                .running
                .borrow()
                .as_ref()
                .and_then(|r| r.practice.map(|pid| (r.runner.session, pid)));
            if let Some((session, pid)) = active {
                crate::practice::keep(
                    w,
                    pid,
                    Box::new(move |w, result| {
                        let Some(ls) = w.ext::<Lessons>() else { return };
                        if !ls
                            .running
                            .borrow()
                            .as_ref()
                            .is_some_and(|r| r.runner.session == session)
                        {
                            return;
                        }
                        match result {
                            Ok(()) => {
                                end(w, &ls, false);
                                crate::workspace::keep_settings(w, pid);
                            }
                            Err(reason) => w
                                .notices
                                .push(format!("Could not keep the practice Cell: {reason}").into()),
                        }
                    }),
                );
            } else {
                end(w, &ls, false);
            }
        }
        Some(Then::End(true)) => end(w, &ls, true),
        Some(Then::Quiet(session, pid)) => {
            *ls.quiet.borrow_mut() = Some((session, None));
            crate::practice::quiet(
                w,
                pid,
                Box::new(move |w, result| {
                    let Some(ls) = w.ext::<Lessons>() else { return };
                    let closed = ls
                        .running
                        .borrow()
                        .as_ref()
                        .is_some_and(|r| r.runner.session == session && r.closed);
                    if closed {
                        *ls.quiet.borrow_mut() = Some((session, Some(result)));
                        set_card(w, &ls);
                    }
                }),
            );
            save_progress(&ls);
            set_card(w, &ls);
        }
        Some(Then::Continue(subject, mode)) => {
            let next = match &*ls.book.borrow() {
                Book::Ready(h) => h.next_page(subject),
                _ => None,
            };
            if let Some(page) = next {
                start(w, page, mode);
            }
        }
        Some(Then::Wait(session)) => {
            open_waiting_record(w, &ls);
            w.after((TIMEOUT_MS + 50) * 1_000_000, move |w: &mut World| {
                let Some(ls) = w.ext::<Lessons>() else { return };
                let failed = ls
                    .running
                    .borrow_mut()
                    .as_mut()
                    .filter(|run| run.runner.session == session)
                    .is_some_and(|run| run.runner.tick(now_ms()));
                if failed {
                    set_card(w, &ls);
                }
            });
            save_progress(&ls);
            set_card(w, &ls);
        }
        None => {
            save_progress(&ls);
            set_card(w, &ls);
        }
    }
}

/// What a card command leads to beyond the runner.
enum Then {
    /// The lesson was closed: its sample Cell's own activity stops (the lesson's session, its
    /// practice workspace).
    Quiet(u64, Pid),
    Prepare(Pid, &'static str),
    /// The lesson ends: discarded, or kept.
    End(bool),
    /// The next page's lesson, in the same mode (TU11).
    Continue(&'static str, RunMode),
    /// The step waits for a component to confirm its operation (TU18): the lesson's session.
    Wait(u64),
}

/// The lesson ends (Keep, Discard, the release): back to the workspace left with its edit mode;
/// discarded, its practice workspace goes for good.
fn end(w: &mut World, ls: &Lessons, discard: bool) {
    save_progress(ls);
    let Some(mut run) = ls.running.borrow_mut().take() else {
        return;
    };
    run.clean(&ls.log);
    crate::workspace::show(w, run.left);
    if ls.components.edit_mode(w) != run.edit {
        w.set_edit_mode(run.edit);
    }
    if discard {
        if let Some(p) = run.practice {
            crate::practice::discard(w, p);
            crate::workspace::discard(w, p);
        }
        w.notices.push(Arc::from(DISCARDED));
    } else {
        w.notices.push(Arc::from(KEPT));
    }
    w.set(ls.components.model().lesson, None);
}

/// Saved workspace `pid` went to the trash some other way (the panel): a lesson whose practice
/// workspace it is ends (TU34), leaving it in the trash as the user put it.
pub fn trashed(w: &mut World, pid: Pid) {
    let Some(ls) = w.ext::<Lessons>() else { return };
    let ends = ls
        .running
        .borrow()
        .as_ref()
        .is_some_and(|run| run.practice == Some(pid));
    if ends {
        crate::practice::discard(w, pid);
        save_progress(&ls);
        let run = ls.running.borrow_mut().take();
        if let Some(mut run) = run {
            run.clean(&ls.log);
            if ls.components.edit_mode(w) != run.edit {
                w.set_edit_mode(run.edit);
            }
        }
        w.set(ls.components.model().lesson, None);
    }
}

/// Saves the running lesson's progress, its lesson's state under its subject (TU35), on the worker.
fn save_progress(ls: &Lessons) {
    let r = ls.running.borrow();
    let Some(run) = r.as_ref() else { return };
    let lesson = run.runner.lesson;
    let mut p = run.runner.progress.clone();
    let state = lesson_state(lesson, &p);
    p.0.insert(lesson.subject.into(), state);
    if *ls.progress.borrow() == p {
        return;
    }
    *ls.progress.borrow_mut() = p.clone();
    if let Some(tx) = &ls.saver {
        let _ = tx.send(p);
    }
}

fn prepare_components(w: &mut World, ls: &Lessons) -> bool {
    let context = ls
        .running
        .borrow()
        .as_ref()
        .filter(|r| !r.closed)
        .and_then(|run| Some((run.practice?, run.stage?, run.runner.lesson.subject)));
    let Some((workspace, stage, subject)) = context else {
        return false;
    };
    crate::practice::components::reconcile(
        w,
        &ls.adder,
        &ls.components,
        workspace,
        stage,
        subject,
        ls.canvas.get() == Some(stage),
    )
}

/// Sets the card from the running lesson.
fn set_card(w: &mut World, ls: &Lessons) {
    prepare_components(w, ls);
    let card = {
        let (r, b) = (ls.running.borrow(), ls.book.borrow());
        match (r.as_ref(), &*b) {
            (Some(run), Book::Ready(h)) => {
                let sands = run.stage.map_or(0, |s| {
                    w.ext::<crate::store::Placing>()
                        .map_or(0, |p| p.sands.borrow().iter().filter(|x| x.ws == s).count())
                });
                let mut card = card(h, run, ls.canvas.get(), sands);
                if let Some(source) = run.practice.and_then(|pid| crate::practice::source(w, pid)) {
                    card.samples = w
                        .store
                        .cell_sources
                        .iter()
                        .filter(|(_, of)| **of == source)
                        .map(|(item, _)| *item)
                        .collect();
                    card.samples.sort_unstable();
                }
                let stopping = ls.quiet.borrow().as_ref().filter(|(session, _)| *session == run.runner.session).map(|(_, answer)| match answer {
                    Some(Ok(())) => QUIET.to_string(),
                    Some(Err(error)) => format!("Could not confirm that sample automation stopped: {error}. Discard remains available."),
                    None => QUIETING.to_string(),
                });
                if let (Some(summary), Some(stopping)) = (card.closed_summary.clone(), stopping) {
                    card.closed_summary = Some(Arc::from(format!("{summary} {stopping}")));
                }
                Some(card)
            }
            _ => None,
        }
    };
    w.set(ls.components.model().lesson, card);
    crate::instinct::progress(w, &ls.progress.borrow());
}

/// What the card shows for `run`; `canvas`: the Stage workspace the canvas shows, `sands`: the
/// canvas objects of the practice workspace.
fn card(h: &Handbook, run: &Running, canvas: Option<u8>, sands: usize) -> Card {
    let r = &run.runner;
    let subject = r.lesson.subject;
    let step = r.current();
    let status = match &r.phase {
        Phase::Ready if step.and_then(|s| s.operation).is_some_and(confirmable) => {
            if run.seen == Some(r.step) {
                READY_SEEN
            } else {
                READY_TRY
            }
        }
        Phase::Ready if step.is_some_and(|s| s.operation.is_some()) => READY_OPERATION,
        Phase::Ready => READY_READING,
        Phase::Waiting { .. } => WAITING,
        Phase::Failed { message, .. } | Phase::Unavailable(message) => message.as_str(),
        Phase::Complete => FINISHED,
        Phase::Closed => STOPPED,
    };
    let workspaces = usize::from(run.practice.is_some());
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    Card {
        title: Arc::from(h.title(subject)),
        mode: card_mode(r.mode),
        intro: (step.map(|s| s.slug) != Some(subject)).then(|| h.text(subject)).flatten().map(Arc::from),
        instructions: Arc::from(step.map_or("", |s| h.text(s.slug).unwrap_or(NO_INSTRUCTION))),
        status: Arc::from(status),
        can_perform: !run.closed && step.is_some_and(|s| s.operation.is_some()),
        next_page: matches!(r.phase, Phase::Complete).then(|| h.next_page(subject)).flatten().map(|p| Arc::from(h.title(p))),
        can_retry: !run.closed && matches!(r.phase, Phase::Failed { .. } | Phase::Unavailable(_)),
        closed_summary: run.closed.then(|| {
            Arc::from(format!(
                "This example created {workspaces} workspace{} and {sands} canvas object{}. {STOPPED} Restrictions are released. Keep saves this separate workspace; Discard removes it.",
                plural(workspaces),
                plural(sands)
            ))
        }),
        target: step
            .and_then(|s| s.operation)
            .filter(|o| !run.closed && confirmable(*o) && run.seen != Some(r.step) && matches!(r.phase, Phase::Ready | Phase::Waiting { .. }))
            .and_then(crate::instinct::target),
        practice: run.stage.is_some() && run.stage == canvas,
        samples: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_practice::practice::{Operation, Step};

    /// Two lessons and a reading one: "first" (a reading step, then one that names an operation),
    /// "second" (one reading step) and the reading lesson "first" would shadow; an authored start
    /// "first-later" at the first lesson's second step.
    pub(crate) fn handbook() -> Handbook {
        static FIRST: [Step; 2] = [
            Step {
                slug: "first-read",
                subject: "first",
                operation: None,
            },
            Step {
                slug: "first-op",
                subject: "first",
                operation: Some(Operation::OpenEdit),
            },
        ];
        static SECOND: [Step; 1] = [Step {
            slug: "second-read",
            subject: "second",
            operation: None,
        }];
        static SHADOWED: [Step; 1] = [Step {
            slug: "first",
            subject: "first",
            operation: None,
        }];
        static LESSONS: [Lesson; 3] = [
            Lesson {
                subject: "first",
                prerequisites: &[],
                steps: &FIRST,
            },
            Lesson {
                subject: "second",
                prerequisites: &[],
                steps: &SECOND,
            },
            Lesson {
                subject: "first",
                prerequisites: &[],
                steps: &SHADOWED,
            },
        ];
        let texts = [
            ("first", "First things", "Why the first things come first."),
            ("first-read", "Read", "Read this."),
            ("first-op", "Open editing", "Open edit mode."),
            ("second", "Second things", ""),
            ("second-read", "Read more", "Read that."),
        ];
        Handbook::new(
            LESSONS.iter().collect(),
            texts.iter().map(|&(s, h, b)| (s, (h, b))).collect(),
            vec![("first", None), ("nothing", None), ("second", None)],
            [("first-later", ("first", 1))].into_iter().collect(),
        )
    }

    #[test]
    fn a_page_starts_its_authored_start_its_subjects_lesson_or_its_step() {
        let h = handbook();
        let at = |page: &str| h.resolve(page).map(|(l, s)| (l.steps[0].slug, s));
        assert_eq!(
            at("first"),
            Some(("first-read", 0)),
            "the practice lesson before the reading one"
        );
        assert_eq!(
            at("first-later"),
            Some(("first-read", 1)),
            "an authored start"
        );
        assert_eq!(at("first-op"), Some(("first-read", 1)), "a step");
        assert_eq!(at("second"), Some(("second-read", 0)));
        assert_eq!(at("nothing"), None);
        assert_eq!(h.starting_pages(), ["first", "second"]);
        assert_eq!(
            h.next_page("first"),
            Some("second"),
            "the next page that starts a lesson"
        );
        assert_eq!(h.next_page("second"), None);
    }

    #[test]
    fn a_lessons_state_follows_its_steps_by_precedence() {
        let h = handbook();
        let (lesson, _) = h.resolve("first").expect("a lesson");
        let p = |a: Progress, b: Progress| {
            LearningProgress(
                [("first-read".to_string(), a), ("first-op".to_string(), b)]
                    .into_iter()
                    .collect(),
            )
        };
        assert_eq!(
            lesson_state(lesson, &p(Progress::Practiced, Progress::Practiced)),
            Progress::Practiced
        );
        assert_eq!(
            lesson_state(lesson, &p(Progress::Skipped, Progress::Unavailable)),
            Progress::Unavailable
        );
        assert_eq!(
            lesson_state(lesson, &p(Progress::Visited, Progress::Skipped)),
            Progress::Skipped
        );
        assert_eq!(
            lesson_state(lesson, &p(Progress::Practiced, Progress::Visited)),
            Progress::Visited
        );
        assert_eq!(
            lesson_state(lesson, &LearningProgress::default()),
            Progress::Visited
        );
    }

    /// The card through a lesson: the first step's text with the subject's introduction, the status
    /// by phase, Perform offered for a step's operation, Next on it unavailable in this slice and
    /// Retry offered, Skip recording it so, the next page offered when finished, the summary after
    /// Close.
    #[test]
    fn the_card_follows_the_runner() {
        let h = handbook();
        let (lesson, _) = h.resolve("first").expect("a lesson");
        let mut run = Running {
            runner: Runner::start(1, lesson, RunMode::Free, LearningProgress::default()),
            left: Pid::NIL,
            edit: false,
            practice: Some(Pid::generate()),
            stage: Some(4),
            closed: false,
            seen: None,
            notice: None,
        };
        let c = card(&h, &run, Some(4), 0);
        assert_eq!(
            (&*c.title, c.intro.as_deref(), &*c.instructions, &*c.status),
            (
                "First things",
                Some("Why the first things come first."),
                "Read this.",
                READY_READING
            )
        );
        assert!(
            !c.can_perform
                && !c.can_retry
                && c.practice
                && c.next_page.is_none()
                && c.closed_summary.is_none()
                && c.target.is_none()
        );
        assert!(
            !card(&h, &run, Some(5), 0).practice,
            "another workspace shown"
        );
        run.runner.next(Observation::Viewed, 0, TIMEOUT_MS);
        let c = card(&h, &run, Some(4), 0);
        assert_eq!(
            (&*c.instructions, &*c.status, c.can_perform),
            ("Open edit mode.", READY_TRY, true)
        );
        run.runner
            .next(Observation::Unavailable(NOT_YET.into()), 0, TIMEOUT_MS);
        let c = card(&h, &run, Some(4), 0);
        assert_eq!((&*c.status, c.can_retry), (NOT_YET, true));
        run.runner.skip();
        let c = card(&h, &run, Some(4), 0);
        assert_eq!(
            (&*c.status, c.next_page.as_deref(), &*c.instructions),
            (FINISHED, Some("Second things"), "")
        );
        assert_eq!(
            run.runner.progress.0.get("first-op"),
            Some(&Progress::Unavailable),
            "Skip records an unavailable step so"
        );
        run.runner.close();
        run.closed = true;
        let c = card(&h, &run, Some(4), 2);
        assert!(c.closed_summary.as_deref().is_some_and(|s| {
            s.starts_with("This example created 1 workspace and 2 canvas objects.")
        }));
        assert!(!c.can_perform);
        let (second, _) = h.resolve("second").expect("a lesson");
        let other = Running {
            runner: Runner::start(2, second, RunMode::Assisted, LearningProgress::default()),
            left: Pid::NIL,
            edit: false,
            practice: None,
            stage: None,
            closed: false,
            seen: None,
            notice: None,
        };
        let c = card(&h, &other, Some(4), 0);
        assert_eq!(
            (c.intro.as_deref(), &*c.instructions, c.mode, c.practice),
            (None, "Read that.", CardMode::Assisted, false)
        );
    }

    /// A lesson of operations the components confirm: showing and dismissing the sample notice, and
    /// completing a task.
    fn practice_handbook() -> Handbook {
        static STEPS: [Step; 3] = [
            Step {
                slug: "notice-show",
                subject: "notices",
                operation: Some(Operation::ShowNotice),
            },
            Step {
                slug: "notice-dismiss",
                subject: "notices",
                operation: Some(Operation::DismissNotice),
            },
            Step {
                slug: "task-complete",
                subject: "notices",
                operation: Some(Operation::CompleteTask),
            },
        ];
        static LESSONS: [Lesson; 1] = [Lesson {
            subject: "notices",
            prerequisites: &[],
            steps: &STEPS,
        }];
        Handbook::new(
            LESSONS.iter().collect(),
            HashMap::new(),
            vec![("notices", None)],
            HashMap::new(),
        )
    }

    fn practising(lesson: &'static Lesson) -> Running {
        Running {
            runner: Runner::start(7, lesson, RunMode::Free, LearningProgress::default()),
            left: Pid::NIL,
            edit: false,
            practice: Some(Pid::generate()),
            stage: Some(4),
            closed: false,
            seen: None,
            notice: None,
        }
    }

    fn report(name: &str) -> Vec<(ItemId, Arc<str>)> {
        vec![(9, Arc::from(name))]
    }

    #[test]
    fn the_components_named_operations_perform_the_practice_operations() {
        use lince_boards::{assertions, calendar, notifications, ontology, threads};
        use lince_components::todo;
        assert_eq!(
            performs(notifications::OP_OPEN),
            Some(Operation::ShowNotice)
        );
        assert_eq!(
            performs(notifications::OP_DELETE),
            Some(Operation::DismissNotice)
        );
        assert_eq!(
            performs(notifications::OP_CLOSE),
            None,
            "closing the panel keeps every notice (N10)"
        );
        assert_eq!(
            performs(calendar::OP_OPEN_DATED),
            Some(Operation::OpenDatedRecord)
        );
        assert_eq!(
            performs(threads::OP_SEND),
            Some(Operation::SendPracticeMessage)
        );
        assert_eq!(
            performs(assertions::editor::OP_ASSERT),
            Some(Operation::ApplyAssertion)
        );
        assert_eq!(
            performs(ontology::OP_CREATE_CONCEPT),
            Some(Operation::ReadVocabulary)
        );
        assert_eq!(performs(todo::OP_COMPLETE), Some(Operation::CompleteTask));
        assert_eq!(performs(todo::OP_UNDO), Some(Operation::UndoTask));
        assert_eq!(
            performs(lince_life::karma::sim::OP_SIMULATE),
            Some(Operation::PreviewRule)
        );
        assert_eq!(
            performs(lince_life::castle::OP_COMPLETE),
            None,
            "Life: it performs none of the lessons' operations"
        );
        assert_eq!(performs("something else"), None);
        for name in [
            notifications::OP_OPEN,
            notifications::OP_CLOSE_TOAST,
            notifications::OP_DELETE_ALL,
            calendar::OP_OPEN_DATED,
            threads::OP_SEND,
            assertions::editor::OP_ASSERT,
            ontology::OP_ASSERT,
            ontology::OP_IDENTITY,
            ontology::OP_CONNECT_PARENT,
            ontology::OP_CREATE_LINGUA,
            todo::OP_COMPLETE,
            todo::OP_UNDO,
            lince_life::karma::sim::OP_SIMULATE,
        ] {
            assert!(performs(name).is_some_and(confirmable), "{name}");
        }
        assert!(confirmable(Operation::OpenEdit), "the Program reports it");
    }

    /// TU18 and TU20 on the runner (P-81): off the practice workspace nothing counts and Next says
    /// to return; on it, Next shows the sample notice through the notice log and then dismisses
    /// it, each step Practiced; an operation with no sample here waits until a component reports it.
    #[test]
    fn next_performs_a_sample_or_waits_for_a_component_to_confirm() {
        use lince_boards::notifications;
        use lince_components::todo;
        let h = practice_handbook();
        let (lesson, _) = h.resolve("notices").expect("a lesson");
        let log = Diagnostics::default();
        let mut run = practising(lesson);
        assert_eq!(&*card(&h, &run, Some(4), 0).status, READY_TRY);
        assert_eq!(
            run.reported(Some(5), &report(notifications::OP_OPEN)),
            None,
            "TU20: another workspace is shown"
        );
        assert_eq!(
            run.observe(Some(5), &log),
            Observation::Failed(RETURN.into())
        );
        assert!(log.snapshot().1.is_empty(), "nothing was shown");
        let shown = run.observe(Some(4), &log);
        assert_eq!(shown, Observation::Complete);
        assert_eq!(
            log.snapshot()
                .1
                .iter()
                .map(|n| (n.source.as_str(), n.message.as_str()))
                .collect::<Vec<_>>(),
            [("Instinct practice 7", SAMPLE_NOTICE)]
        );
        run.runner.next(shown, 0, TIMEOUT_MS);
        assert_eq!(
            run.runner.progress.0.get("notice-show"),
            Some(&Progress::Practiced)
        );
        let dismissed = run.observe(Some(4), &log);
        assert_eq!(dismissed, Observation::Complete);
        assert!(log.snapshot().1.is_empty(), "the sample notice went");
        run.runner.next(dismissed, 0, TIMEOUT_MS);
        let waits = run.observe(Some(4), &log);
        assert_eq!(waits, Observation::Waiting);
        run.runner.next(waits, 1_000, TIMEOUT_MS);
        assert_eq!(&*card(&h, &run, Some(4), 0).status, WAITING);
        assert_eq!(
            run.reported(Some(4), &report(todo::OP_UNDO)),
            None,
            "another operation confirms nothing"
        );
        assert_eq!(
            run.reported(Some(4), &report(todo::OP_COMPLETE)),
            Some(true)
        );
        assert_eq!(
            run.runner.progress.0.get("task-complete"),
            Some(&Progress::Practiced)
        );
        assert!(matches!(run.runner.phase, Phase::Complete));
    }

    /// TU17: done by the user before Next, the result is seen, the step does not advance, and Next
    /// confirms it without doing it again. A wait that ran out is still confirmed by a late
    /// report. Dismissing the sample notice before it was shown says to show it first. A lesson
    /// that ends takes its sample notice with it (TU29).
    #[test]
    fn an_operation_done_before_next_is_confirmed_by_next() {
        use lince_components::todo;
        let h = practice_handbook();
        let (lesson, _) = h.resolve("notices").expect("a lesson");
        let log = Diagnostics::default();
        let mut run = practising(lesson);
        run.runner.select(lesson, 2);
        assert_eq!(
            run.reported(Some(4), &report(todo::OP_COMPLETE)),
            Some(false),
            "seen, not advanced"
        );
        assert_eq!(run.runner.step, 2);
        assert_eq!(&*card(&h, &run, Some(4), 0).status, READY_SEEN);
        assert_eq!(run.observe(Some(4), &log), Observation::Complete);
        assert_eq!(
            run.observe(Some(4), &log),
            Observation::Waiting,
            "a seen result confirms one Next"
        );
        run.runner.next(Observation::Waiting, 1_000, TIMEOUT_MS);
        assert!(run.runner.tick(1_000 + TIMEOUT_MS));
        assert!(card(&h, &run, Some(4), 0).can_retry);
        assert_eq!(
            run.reported(Some(4), &report(todo::OP_COMPLETE)),
            Some(true)
        );
        let mut run = practising(lesson);
        run.runner.select(lesson, 1);
        assert_eq!(
            run.observe(Some(4), &log),
            Observation::Failed(NO_SAMPLE_NOTICE.into())
        );
        run.runner.select(lesson, 0);
        assert_eq!(run.observe(Some(4), &log), Observation::Complete);
        assert_eq!(log.snapshot().1.len(), 1);
        run.clean(&log);
        assert!(log.snapshot().1.is_empty());
    }

    #[test]
    fn the_content_source_is_local_and_never_the_owners() {
        let dir = tempfile::tempdir().expect("a directory");
        let owner = dir.path().join("owner");
        std::fs::create_dir_all(owner.join("content")).expect("the owner's directory");
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).expect("a handbook directory");
        assert!(check_content("", Some(&owner)).is_ok(), "none");
        assert!(check_content(repo.to_str().expect("utf-8"), Some(&owner)).is_ok());
        assert!(check_content(&format!("file://{}", repo.display()), Some(&owner)).is_ok());
        assert!(
            check_content(owner.join("content").to_str().expect("utf-8"), Some(&owner)).is_err(),
            "inside the owner's directory"
        );
        assert!(
            check_content("institute/trails", Some(&owner)).is_err(),
            "relative"
        );
        assert!(
            check_content("https://example.org/Lince.lingua", Some(&owner)).is_err(),
            "not local"
        );
        assert!(
            check_content(
                dir.path().join("missing").to_str().expect("utf-8"),
                Some(&owner)
            )
            .is_err(),
            "missing"
        );
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(owner.join("content"), &link).expect("a link");
        assert!(
            check_content(link.to_str().expect("utf-8"), Some(&owner)).is_err(),
            "a link into it"
        );
    }

    #[test]
    fn progress_is_replaced_atomically_and_read_back() {
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join("sub").join(PROGRESS_FILE);
        assert_eq!(
            read_progress(&path),
            LearningProgress::default(),
            "none yet"
        );
        let p = LearningProgress(
            [
                ("first-read".to_string(), Progress::Visited),
                ("first".to_string(), Progress::Unavailable),
            ]
            .into_iter()
            .collect(),
        );
        write_progress(&path, &p).expect("written");
        assert_eq!(read_progress(&path), p);
        assert!(
            !path.with_extension("json.tmp").exists(),
            "nothing left beside it"
        );
        std::fs::write(&path, b"{ not json").expect("broken");
        assert_eq!(
            read_progress(&path),
            LearningProgress::default(),
            "a broken file reads as none"
        );
    }

    #[test]
    fn teaching_text_drops_the_quotes_of_a_long_body() {
        assert_eq!(
            teaching_text("  \"\"\"\n  Read this.\n\"\"\"  "),
            "Read this."
        );
        assert_eq!(teaching_text(" plain "), "plain");
    }
}

/// The lesson engine on the null Stage with Content, as the window runs it (P-50).
#[cfg(test)]
mod null_stage {
    use super::*;
    use crate::adding::{Ext, SharedSink};
    use crate::workspace::{Feed, Items};
    use lince_scene::{
        Batch, BatchSink, NewWorkspace, Scene, SceneOp, Text, Value, Workspace as SavedWorkspace,
    };
    use lince_workspace::model::Op;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    const PATIENCE: Duration = Duration::from_secs(30);

    type Go = mpsc::Sender<Box<dyn FnOnce(&mut World) + Send>>;

    struct ToTest(mpsc::Sender<Batch>);
    impl BatchSink for ToTest {
        fn push(&mut self, batch: Batch) {
            let _ = self.0.send(batch);
        }
        fn pump(&mut self) -> bool {
            true
        }
    }

    /// The Content thread's turns as (handlers, publish) times (`--features measure`).
    #[cfg(feature = "measure")]
    fn turn_times(c: &lince_content::content::Content) -> Vec<(u64, u64)> {
        c.records
            .iter()
            .map(|r| (r.t_handlers, r.t_publish))
            .collect()
    }

    #[cfg(not(feature = "measure"))]
    fn turn_times(_: &lince_content::content::Content) -> Vec<(u64, u64)> {
        Vec::new()
    }

    /// Runs `f` on the Content thread and hands back what it returns.
    fn ask<T: Send + 'static>(go: &Go, f: impl FnOnce(&mut World) -> T + Send + 'static) -> T {
        let (rtx, rrx) = mpsc::channel();
        go.send(Box::new(move |w: &mut World| {
            let _ = rtx.send(f(w));
        }))
        .expect("posted");
        rrx.recv_timeout(PATIENCE).expect("Content answers")
    }

    fn model(w: &World) -> Rc<lince_workspace::model::Model> {
        w.ext::<crate::store::Placing>()
            .expect("placing")
            .workspace
            .model()
    }

    /// What the card shows now.
    fn card_now(go: &Go) -> Option<Card> {
        ask(go, |w| w.peek(model(w).lesson).flatten())
    }

    /// The user's choice, as the components hand it over.
    fn op(go: &Go, o: Op) {
        ask(go, move |w| model(w).push(o));
    }

    /// Waits until the card is as `want` says and hands it back: an op is carried out at the end of
    /// the turn it came in, after the answer to the post that handed it over.
    fn card_when(go: &Go, what: &str, want: &dyn Fn(Option<&Card>) -> bool) -> Option<Card> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let c = card_now(go);
            if want(c.as_ref()) {
                return c;
            }
            assert!(Instant::now() < deadline, "{what}: {c:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn until(what: &str, cond: &mut dyn FnMut() -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !cond() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The shown workspace, whether the card says it is the practice one, and edit mode.
    fn shown(go: &Go) -> (Option<Pid>, Option<bool>, bool) {
        ask(go, |w| {
            let edit = w
                .ext::<crate::store::Placing>()
                .expect("placing")
                .workspace
                .edit_mode(w);
            (
                crate::workspace::active(w),
                w.peek(model(w).lesson).flatten().map(|c| c.practice),
                edit,
            )
        })
    }

    /// A lesson runs on its practice workspace and ends discarded or kept: the pages a lesson starts
    /// from are listed; starting one saves and shows "Instinct practice" (one batch of the
    /// Program's range) and the card follows the runner (Next on a reading step, Perform on a step's
    /// operation unavailable in this slice, Skip recording it, the next page offered when finished);
    /// the progress is saved after every card command; Close then Discard goes back to the workspace
    /// left with its edit mode, the practice workspace trashed for good (listed nowhere, purged at the
    /// next start); a start while a lesson runs discards that one first (TU2); Close then Keep goes
    /// back and keeps the practice workspace in the list. Also the start's cost on the Content thread
    /// (printed).
    #[test]
    fn a_lesson_runs_on_its_practice_workspace_and_ends_discarded_or_kept() {
        let mut scene = Scene::new();
        let graph = Pid::generate();
        scene
            .apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
                workspace: SavedWorkspace::new(graph, "Graph", 0),
                settings: Vec::new(),
            })))
            .expect("Graph");
        for o in crate::elements::seed(&scene, graph).expect("seeded") {
            scene.apply(&o).expect("the defaults");
        }
        let data = tempfile::tempdir().expect("a data directory");
        let progress_path = data.path().join(PROGRESS_FILE);
        let fonts = lince_stage::text::font::ui_font_db().expect("fonts");
        let (stage_ends, content_ends, _dynamics) = lince_wire::channels().expect("rings");
        let cfg = lince_stage::harness::NullStageConfig {
            fonts: Some(fonts.clone()),
            ..Default::default()
        };
        let (tx, batches) = mpsc::channel();
        let graph_elements = crate::elements::saved(&scene, graph);
        let (stage, grants, (adder, canvas, graph_placed)) =
            lince_stage::harness::spawn_null_with(cfg, stage_ends, move |s| {
                let canvas = s.add_workspace();
                let v = s.add_view(0, canvas);
                s.set_camera(v, [0.0, 0.0], 1.0);
                s.set_workspace_pid(canvas, graph);
                let sink = SharedSink::new(Box::new(ToTest(tx)));
                s.set_batch_sink(Box::new(sink.clone()));
                let graph_placed = crate::elements::place(s, canvas, &graph_elements);
                let (mut ext, adder) =
                    Ext::new(None, canvas, graph, Some(sink)).expect("the extension");
                ext.spaces_mut()
                    .placed(graph, canvas, lince_scene::Cameras::default());
                ext.spaces_mut().set_order(s, &[graph]);
                ((adder, canvas, graph_placed), ext)
            })
            .expect("the null host starts");

        let (go, go_rx) = mpsc::channel::<Box<dyn FnOnce(&mut World) + Send>>();
        let (content_adder, content_scene, dir) =
            (adder.clone(), scene.clone(), data.path().to_path_buf());
        let content = std::thread::spawn(move || -> Vec<(u64, u64)> {
            let mut c = lince_content::content::Content::new(grants, fonts).expect("content");
            let components = lince_components::Components::install(&mut c.w);
            let ws_elements = crate::elements::declare(&mut c.w, &graph_placed, canvas);
            c.w.set_ext(Rc::new(crate::store::Placing {
                components,
                workspace: ws_elements.clone(),
                canvas: Cell::new(canvas),
                adder: Some(content_adder.clone()),
                view: 0,
                sands: Default::default(),
            }));
            let mut f = Feed::from_scene(
                &content_scene,
                graph,
                crate::commands::table(),
                dir.join("interface.lingua"),
            );
            f.placed(graph, canvas, Items::of(&graph_placed));
            let rest = crate::workspace::install(&mut c.w, &ws_elements, f, content_adder.clone());
            crate::elements::carry_out(
                &mut c.w,
                &ws_elements,
                Rc::new(|_: &[lince_wire::ItemId]| {}),
                Some(rest),
            );
            install(
                &mut c.w,
                &ws_elements,
                content_adder,
                Source::Given(super::tests::handbook()),
                &dir,
                Box::new(|| {}),
            );
            let poster = c.w.poster();
            std::thread::spawn(move || {
                while let Ok(f) = go_rx.recv() {
                    poster.post(f);
                }
            });
            let c = c.run(content_ends, None);
            turn_times(&c)
        });
        let mut seen: Vec<Batch> = Vec::new();
        let mut batch = |what: &str, want: &dyn Fn(&Batch) -> bool| -> Batch {
            loop {
                let b = batches
                    .recv_timeout(PATIENCE)
                    .unwrap_or_else(|_| panic!("{what}"));
                seen.push(b.clone());
                if want(&b) {
                    return b;
                }
            }
        };
        let created = |b: &Batch| match b.ops.first() {
            Some(SceneOp::AddWorkspace(nw)) if &*nw.workspace.name == WORKSPACE_NAME => {
                Some(nw.workspace.pid)
            }
            _ => None,
        };
        let discarded = |b: &Batch, pid: Pid| {
            b.ops.iter().any(|o| matches!(o, SceneOp::Setting { pid: p, key, value: Some(Value::Int(t)) } if *p == pid && *key == Text::from(crate::workspace::TRASHED) && *t == crate::workspace::DISCARDED))
        };
        assert!(
            stage.settle(Duration::from_millis(50), PATIENCE),
            "the start rests"
        );

        until("the handbook", &mut || ask(&go, |w| ready(w)));
        let pages = ask(&go, |w| {
            w.peek(model(w).lesson_pages)
                .unwrap_or_default()
                .iter()
                .map(|p| (p.page.to_string(), p.title.to_string()))
                .collect::<Vec<_>>()
        });
        assert_eq!(
            pages,
            [
                ("first".to_string(), "First things".to_string()),
                ("second".to_string(), "Second things".to_string())
            ]
        );
        assert_eq!(
            shown(&go),
            (Some(graph), None, false),
            "Graph shown, no lesson, edit mode off"
        );

        #[cfg(feature = "measure")]
        let t = ask(&go, |w| {
            let t0 = lince_wire::now_ns();
            start(w, "first", RunMode::Free);
            (t0, lince_wire::now_ns())
        });
        #[cfg(not(feature = "measure"))]
        ask(&go, |w| start(w, "first", RunMode::Free));
        let b = batch("the practice workspace is saved", &|b| created(b).is_some());
        assert_ne!(b.group & (1 << 63), 0, "the Program's undo range");
        let p1 = created(&b).expect("its pid");
        until("the practice workspace shown", &mut || {
            shown(&go).0 == Some(p1) && shown(&go).1 == Some(true)
        });
        let c = card_now(&go).expect("the card");
        assert_eq!(
            (
                &*c.title,
                c.intro.as_deref(),
                &*c.instructions,
                &*c.status,
                c.can_perform
            ),
            (
                "First things",
                Some("Why the first things come first."),
                "Read this.",
                READY_READING,
                false
            )
        );
        #[cfg(feature = "measure")]
        let start_ns = ask(&go, |w| {
            w.ext::<Lessons>().expect("lessons").last_start_ns.get()
        });

        ask(&go, |w| w.set_edit_mode(true));
        until("edit mode on", &mut || shown(&go).2);

        op(&go, Op::Tutorial(TutorialOp::Next));
        let c = card_when(&go, "the second step", &|c| {
            c.is_some_and(|c| &*c.status == READY_TRY)
        })
        .expect("the card");
        assert_eq!((&*c.instructions, c.can_perform), ("Open edit mode.", true));
        op(&go, Op::Tutorial(TutorialOp::Perform));
        card_when(&go, "waiting for the Program", &|c| {
            c.is_some_and(|c| &*c.status == WAITING)
        });
        op(&go, Op::Tutorial(TutorialOp::Skip));
        let c = card_when(&go, "the page finished", &|c| {
            c.is_some_and(|c| &*c.status == FINISHED)
        })
        .expect("the card");
        assert_eq!(c.next_page.as_deref(), Some("Second things"));
        until("the progress saved", &mut || {
            let p = read_progress(&progress_path);
            p.0.get("first-read") == Some(&Progress::Visited)
                && p.0.get("first-op") == Some(&Progress::Skipped)
                && p.0.get("first") == Some(&Progress::Skipped)
        });

        op(&go, Op::Tutorial(TutorialOp::Close));
        let c = card_when(&go, "the summary", &|c| {
            c.is_some_and(|c| c.closed_summary.is_some())
        })
        .expect("the card");
        assert!(
            c.closed_summary.as_deref().is_some_and(
                |s| s.starts_with("This example created 1 workspace and 0 canvas objects.")
            ),
            "{:?}",
            c.closed_summary
        );
        op(&go, Op::Tutorial(TutorialOp::Discard));
        card_when(&go, "the lesson ended", &|c| c.is_none());
        batch("the practice workspace trashed for good", &|b| {
            discarded(b, p1)
        });
        until("Graph shown again, edit mode off", &mut || {
            shown(&go) == (Some(graph), None, false)
        });
        let listed = |go: &Go| {
            ask(go, |w| {
                let m = model(w);
                (
                    w.peek(m.workspaces)
                        .unwrap_or_default()
                        .iter()
                        .filter(|r| &*r.name == WORKSPACE_NAME)
                        .count(),
                    w.peek(m.trash).unwrap_or_default().len(),
                )
            })
        };
        assert_eq!(listed(&go), (0, 0), "listed nowhere");

        op(
            &go,
            Op::Tutorial(TutorialOp::Start {
                page: Arc::from("second"),
                mode: CardMode::Free,
            }),
        );
        let p2 = created(&batch("the second practice workspace", &|b| {
            created(b).is_some()
        }))
        .expect("its pid");
        until("the second practice workspace shown", &mut || {
            shown(&go).0 == Some(p2)
        });
        card_when(&go, "the second lesson", &|c| {
            c.is_some_and(|c| &*c.title == "Second things")
        });
        op(
            &go,
            Op::Tutorial(TutorialOp::Start {
                page: Arc::from("first"),
                mode: CardMode::Assisted,
            }),
        );
        batch("the second one discarded", &|b| discarded(b, p2));
        let p3 = created(&batch("the third practice workspace", &|b| {
            created(b).is_some()
        }))
        .expect("its pid");
        until("the third practice workspace shown", &mut || {
            shown(&go).0 == Some(p3) && shown(&go).1 == Some(true)
        });
        card_when(&go, "the first lesson again, in its mode", &|c| {
            c.is_some_and(|c| &*c.title == "First things" && c.mode == CardMode::Assisted)
        });

        op(&go, Op::Tutorial(TutorialOp::Close));
        card_when(&go, "the summary", &|c| {
            c.is_some_and(|c| c.closed_summary.is_some())
        });
        op(&go, Op::Tutorial(TutorialOp::Keep));
        card_when(&go, "the lesson ended", &|c| c.is_none());
        until("Graph shown again", &mut || {
            shown(&go) == (Some(graph), None, false)
        });
        assert_eq!(listed(&go), (1, 0), "the kept practice workspace is listed");

        drop(go);
        stage.stop().expect("a clean stop");
        #[cfg(feature = "measure")]
        let turns = content.join().expect("content stops");
        #[cfg(not(feature = "measure"))]
        content.join().expect("content stops");
        while let Ok(b) = batches.try_recv() {
            seen.push(b);
        }
        for b in &seen {
            for o in &b.ops {
                scene.apply(o).unwrap_or_else(|e| panic!("{o:?}: {e}"));
            }
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let expired = crate::trash::expired(&scene, now);
        assert!(
            expired.contains(&p1) && expired.contains(&p2) && !expired.contains(&p3),
            "{expired:?}"
        );
        assert!(scene.workspaces.contains_key(&p3));
        #[cfg(feature = "measure")]
        let card_turn = turns
            .iter()
            .find(|(h, _)| *h >= t.1)
            .map(|(h, p)| p - h)
            .unwrap_or(0);
        #[cfg(feature = "measure")]
        eprintln!(
            "lesson start on the Content thread: start {} µs (its own count {} µs), the next turn {} µs",
            (t.1 - t.0) / 1000,
            start_ns / 1000,
            card_turn / 1000
        );
    }
}
