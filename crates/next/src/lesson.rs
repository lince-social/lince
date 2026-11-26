//! The lesson engine, first slice (P-50; Elements' spec "lesson", PARITY TU1–TU40; HANDOFF's
//! approved design).
//!
//! Lessons come from the external handbook's practice declaration and run on the reviewed runner of
//! `lince-practice` (`practice::Runner`), driven on the Content thread. The card is Elements'
//! (`tools-workspace::tutorial`): it shows what the Program sets in `Model::lesson` and hands back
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
//! In this slice no step's operation is performed: Next or Perform on it says so, and Skip records it
//! Unavailable; reading steps advance. Close shows the summary. Keep goes back and keeps the practice
//! workspace. Discard goes back and trashes it for good: purged at the next start, listed nowhere at
//! once. A step has no target in this slice, so Assisted's gating (TU26–TU28) never applies yet.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, OnceLock, mpsc};

use lince_content::reactive::RtExt;
use lince_content::world::{ShellEvent, World};
use lince_practice::practice::{LearningProgress, Lesson, Mode as RunMode, Observation, Phase, Progress, Runner};
use lince_scene::Pid;
use lince_tools_workspace::Workspace;
use lince_tools_workspace::tutorial::{Lesson as Card, LessonPage, Mode as CardMode, TutorialOp};

use crate::adding::Adder;

/// The practice workspace's name (TU3).
pub const WORKSPACE_NAME: &str = "Instinct practice";
/// The saved progress, in the data directory (TU36: the product's name and format).
pub const PROGRESS_FILE: &str = "instinct-progress.json";
/// How long a performed operation may take to confirm (TU18). Nothing is performed in this slice.
const TIMEOUT_MS: u64 = 30_000;
/// The most a progress file may hold.
const PROGRESS_LIMIT: u64 = 1 << 20;

/// TU9.
pub const NO_INSTRUCTION: &str = "This instruction is unavailable. Skip, choose another page or Close.";
/// A ready reading step.
pub const READY_READING: &str = "Use Next to continue. Skip leaves it unchanged.";
/// A ready step that names an operation.
pub const READY_OPERATION: &str = "Use Next to perform it. Skip leaves it unchanged.";
/// Next or Perform on a step's operation, in this slice.
pub const NOT_YET: &str = "This sample action is not on the new core yet. Skip records it as unavailable; Close is always available.";
/// TU18's wait, for the next slice.
const WAITING: &str = "Waiting for the feature to confirm the result. Skip, Free and Close remain available.";
/// TU21.
pub const FINISHED: &str = "This page is finished. Choose another page or Close to review the practice samples.";
/// TU29.
const STOPPED: &str = "Practice stopped.";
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
        return Err(format!("LINCE_CONTENT is not an absolute local path ({value})"));
    }
    let real = path.canonicalize().map_err(|e| format!("LINCE_CONTENT ({value}): {e}"))?;
    if let Some(owner) = owner {
        let owner_real = owner.canonicalize().unwrap_or_else(|_| owner.to_path_buf());
        if path.starts_with(owner) || real.starts_with(&owner_real) {
            return Err(format!("LINCE_CONTENT ({value}) is inside the owner's Lince directory"));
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
    lince_practice::content::set_library_root(library_root).map_err(|root| format!("the content library's root ({}) was set already or the handbook was loaded before", root.display()))?;
    let _ = SOURCE_SET_UP.set(());
    Ok(())
}

/// A page's text as a lesson shows it: without the triple quotes a long body is written in.
fn teaching_text(body: &str) -> &str {
    let body = body.trim();
    body.strip_prefix("\"\"\"").and_then(|b| b.strip_suffix("\"\"\"")).map_or(body, str::trim)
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
    pub fn new(lessons: Vec<&'static Lesson>, texts: HashMap<&'static str, (&'static str, &'static str)>, pages: Vec<(&'static str, Option<&'static str>)>, starts: HashMap<&'static str, (&'static str, usize)>) -> Handbook {
        Handbook { lessons, texts, pages, starts }
    }

    /// The external handbook (`lince-practice`), once its source is set up; `None` when there is
    /// none or its practice declaration leaves no lessons (TU37). Reads files: never on the Content
    /// thread.
    pub fn load() -> Result<Option<Handbook>, String> {
        if SOURCE_SET_UP.get().is_none() {
            return Err("the handbook's source is not set up".into());
        }
        let Some(publication) = lince_practice::content::publication()? else { return Ok(None) };
        let lessons: Vec<&'static Lesson> = lince_practice::practice::lessons().iter().chain(lince_practice::handbook::reading()).collect();
        if lessons.is_empty() {
            return Ok(None);
        }
        let mut texts = HashMap::new();
        for r in publication.documents.iter().flat_map(|d| &d.project.records) {
            if let Some(slug) = r.slug.as_deref() {
                texts.entry(slug).or_insert((r.head.as_str(), teaching_text(&r.body)));
            }
        }
        let pages: Vec<(&'static str, Option<&'static str>)> = lince_practice::handbook::pages().iter().map(|p| (p.slug, p.reference)).collect();
        let mut starts = HashMap::new();
        let names = pages.iter().map(|p| p.0).chain(lessons.iter().map(|l| l.subject)).chain(lessons.iter().flat_map(|l| l.steps.iter().map(|s| s.slug)));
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
        let of_subject = |subject: &str, step: usize| self.lessons.iter().copied().find(|l| l.subject == subject && step < l.steps.len()).map(|l| (l, step));
        if let Some(&(subject, step)) = self.starts.get(page) {
            return of_subject(subject, step);
        }
        of_subject(page, 0).or_else(|| self.lessons.iter().copied().find_map(|l| l.steps.iter().position(|s| s.slug == page).map(|i| (l, i))))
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
        let at = self.pages.iter().position(|&(slug, reference)| slug == subject || reference == Some(subject))?;
        self.pages[at + 1..].iter().map(|p| p.0).find(|p| self.resolve(p).is_some())
    }

    /// The pages a lesson starts from: those of the handbook in its order, then the lessons'
    /// subjects no page names.
    pub fn starting_pages(&self) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = self.pages.iter().map(|p| p.0).filter(|p| self.resolve(p).is_some()).collect();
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
    if lesson.steps.iter().all(|s| p.0.get(s.slug) == Some(&Progress::Practiced)) {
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
    small.then(|| std::fs::read(path).ok()).flatten().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Writes the progress file in place of the old one, atomically: a file beside it, synced, renamed
/// over it, the directory synced.
pub fn write_progress(path: &Path, p: &LearningProgress) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(p).map_err(std::io::Error::other)?;
    let dir = path.parent().ok_or_else(|| std::io::Error::other("the progress file has no directory"))?;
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
}

/// The lesson engine's state on the Content thread (a World extension).
pub struct Lessons {
    tools: Workspace,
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
    pub last_start_ns: Cell<u64>,
    /// The Stage's thread, for the practice workspace's placement (kept for the next slice's
    /// samples).
    #[expect(dead_code, reason = "the practice samples (TU4–TU5) are placed through it in the next slice")]
    adder: Adder,
}

/// The wall clock in Unix ms.
fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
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
pub fn install(w: &mut World, tools: &Workspace, adder: Adder, source: Source, data: &Path, lower: Box<dyn FnOnce() + Send>) {
    let (tx, rx) = mpsc::channel::<LearningProgress>();
    let path = data.join(PROGRESS_FILE);
    let poster = w.poster();
    let worker = std::thread::Builder::new().name("lessons".into()).spawn(move || {
        lower();
        let progress = read_progress(&path);
        let handbook = match source {
            Source::External => Handbook::load(),
            #[cfg(test)]
            Source::Given(h) => Ok(Some(h)),
        };
        poster.post(move |w: &mut World| loaded(w, handbook, progress));
        // The newest progress only, after every card command.
        while let Ok(mut p) = rx.recv() {
            while let Ok(newer) = rx.try_recv() {
                p = newer;
            }
            if let Err(e) = write_progress(&path, &p) {
                eprintln!("lince-next: the learning progress could not be saved: {e}");
            }
        }
    });
    let book = match &worker {
        Ok(_) => Book::Loading,
        Err(e) => Book::Missing(Arc::from(format!("The handbook could not be read: {e}"))),
    };
    let ls = Rc::new(Lessons { tools: tools.clone(), book: RefCell::new(book), progress: RefCell::default(), running: RefCell::new(None), sessions: Cell::new(0), canvas: Cell::new(None), saver: worker.is_ok().then_some(tx), last_start_ns: Cell::new(0), adder });
    w.set_ext(ls);
    // What the first output's canvas shows: the card says whether it is the practice workspace.
    w.on_shell(Rc::new(|w: &mut World, ev: &ShellEvent| {
        if let ShellEvent::WorkspaceShown { output: 0, workspace } = *ev
            && let Some(ls) = w.ext::<Lessons>()
        {
            ls.canvas.set(Some(workspace));
            set_card(w, &ls);
        }
    }));
    // Ctrl+Shift+Escape, caught by the Stage in the session scope (TU33): the lesson is discarded.
    w.on_command(lince_wire::screen::command::TUTORIAL_RELEASE, Rc::new(|w: &mut World, _item, _seq| {
        if let Some(ls) = w.ext::<Lessons>() {
            end(w, &ls, true);
        }
    }));
}

/// The worker's handbook and progress, on the Content thread: the pages a lesson starts from are
/// listed (the palette's practice rows, the card's "Start another page").
fn loaded(w: &mut World, handbook: Result<Option<Handbook>, String>, progress: LearningProgress) {
    let Some(ls) = w.ext::<Lessons>() else { return };
    *ls.progress.borrow_mut() = progress;
    let book = match handbook {
        Ok(Some(h)) => {
            let pages: Vec<LessonPage> = h.starting_pages().into_iter().map(|p| LessonPage { page: Arc::from(p), title: Arc::from(h.title(p)) }).collect();
            w.set(ls.tools.model().lesson_pages, pages);
            Book::Ready(Rc::new(h))
        }
        Ok(None) => Book::Missing(Arc::from("No handbook with lessons is available.")),
        Err(e) => {
            eprintln!("lince-next: no lessons: {e}");
            Book::Missing(Arc::from("The handbook could not be read."))
        }
    };
    *ls.book.borrow_mut() = book;
}

/// Whether the handbook has been read (with lessons or without).
#[cfg(test)]
pub fn ready(w: &World) -> bool {
    w.ext::<Lessons>().is_some_and(|ls| !matches!(*ls.book.borrow(), Book::Loading))
}

/// Starts the lesson at handbook page `page` in `mode` (the interim command, Continue).
pub fn start(w: &mut World, page: &str, mode: RunMode) {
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
        return w.notices.push(Arc::from(format!("No lesson starts at “{page}”.")));
    };
    // A lesson running is discarded first (TU2); the new one goes back where that one came from.
    // Its practice workspace goes while still shown: the new one is shown once placed.
    let old = ls.running.borrow_mut().take();
    let (left, edit) = match old {
        Some(old) => {
            if let Some(p) = old.practice {
                crate::workspace::discard(w, p);
            }
            (old.left, old.edit)
        }
        None => (crate::workspace::active(w).unwrap_or(Pid::NIL), ls.tools.edit_mode(w)),
    };
    let session = ls.sessions.get() + 1;
    ls.sessions.set(session);
    let saved = ls.progress.borrow().clone();
    let first = lesson.steps.first().map(|s| s.slug);
    let before = first.and_then(|s| saved.0.get(s).copied());
    let mut runner = Runner::start(session, lesson, mode, saved);
    if step > 0 {
        runner.select(lesson, step);
        // A later start visits that step, not the first one (`Runner::start` visits step 0).
        if let Some(s) = first {
            match before {
                Some(p) => runner.progress.0.insert(s.into(), p),
                None => runner.progress.0.remove(s),
            };
        }
    }
    let practice = crate::workspace::create(w, WORKSPACE_NAME, Box::new(move |w: &mut World, stage: Option<u8>| placed(w, session, stage)));
    if practice.is_none() {
        w.notices.push(Arc::from(NO_WORKSPACE));
        crate::workspace::show(w, left);
    }
    *ls.running.borrow_mut() = Some(Running { runner, left, edit, practice, stage: None, closed: false });
    save_progress(&ls);
    set_card(w, &ls);
    ls.last_start_ns.set(lince_wire::now_ns().saturating_sub(t0));
}

/// The practice workspace of lesson `session` placed by the Stage (or not: `None`): shown, unless
/// that lesson ended meanwhile (its workspace was discarded with it).
fn placed(w: &mut World, session: u64, stage: Option<u8>) {
    let Some(ls) = w.ext::<Lessons>() else { return };
    let show = {
        let mut r = ls.running.borrow_mut();
        let Some(run) = r.as_mut().filter(|run| run.runner.session == session) else { return };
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
            // A step's operation is not performed in this slice; a reading step advances.
            TutorialOp::Next | TutorialOp::Perform if open => {
                let observation = match run.runner.current().and_then(|s| s.operation) {
                    Some(_) => Observation::Unavailable(NOT_YET.into()),
                    None => Observation::Viewed,
                };
                run.runner.next(observation, now_ms(), TIMEOUT_MS);
                None
            }
            TutorialOp::Skip if open => {
                run.runner.skip();
                None
            }
            TutorialOp::Retry if open => {
                let (lesson, step) = (run.runner.lesson, run.runner.step);
                run.runner.select(lesson, step);
                None
            }
            TutorialOp::Close if open => {
                run.runner.close();
                run.closed = true;
                None
            }
            TutorialOp::Continue if matches!(run.runner.phase, Phase::Complete) => Some(Then::Continue(run.runner.lesson.subject, run.runner.mode)),
            TutorialOp::Keep => Some(Then::End(false)),
            TutorialOp::Discard => Some(Then::End(true)),
            _ => None,
        }
    };
    match then {
        Some(Then::End(discard)) => end(w, &ls, discard),
        Some(Then::Continue(subject, mode)) => {
            let next = match &*ls.book.borrow() {
                Book::Ready(h) => h.next_page(subject),
                _ => None,
            };
            if let Some(page) = next {
                start(w, page, mode);
            }
        }
        None => {
            save_progress(&ls);
            set_card(w, &ls);
        }
    }
}

/// What a card command leads to beyond the runner.
enum Then {
    /// The lesson ends: discarded, or kept.
    End(bool),
    /// The next page's lesson, in the same mode (TU11).
    Continue(&'static str, RunMode),
}

/// The lesson ends (Keep, Discard, the release): back to the workspace left with its edit mode;
/// discarded, its practice workspace goes for good.
fn end(w: &mut World, ls: &Lessons, discard: bool) {
    save_progress(ls);
    let Some(run) = ls.running.borrow_mut().take() else { return };
    crate::workspace::show(w, run.left);
    if ls.tools.edit_mode(w) != run.edit {
        w.set_edit_mode(run.edit);
    }
    if discard {
        if let Some(p) = run.practice {
            crate::workspace::discard(w, p);
        }
        w.notices.push(Arc::from(DISCARDED));
    } else {
        w.notices.push(Arc::from(KEPT));
    }
    w.set(ls.tools.model().lesson, None);
}

/// Saved workspace `pid` went to the trash some other way (the panel): a lesson whose practice
/// workspace it is ends (TU34), leaving it in the trash as the user put it.
pub fn trashed(w: &mut World, pid: Pid) {
    let Some(ls) = w.ext::<Lessons>() else { return };
    let ends = ls.running.borrow().as_ref().is_some_and(|run| run.practice == Some(pid));
    if ends {
        save_progress(&ls);
        let run = ls.running.borrow_mut().take();
        if let Some(run) = run
            && ls.tools.edit_mode(w) != run.edit
        {
            w.set_edit_mode(run.edit);
        }
        w.set(ls.tools.model().lesson, None);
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

/// Sets the card from the running lesson.
fn set_card(w: &mut World, ls: &Lessons) {
    let card = {
        let (r, b) = (ls.running.borrow(), ls.book.borrow());
        match (r.as_ref(), &*b) {
            (Some(run), Book::Ready(h)) => {
                let sands = run.stage.map_or(0, |s| w.ext::<crate::store::Placing>().map_or(0, |p| p.sands.borrow().iter().filter(|x| x.ws == s).count()));
                Some(card(h, run, ls.canvas.get(), sands))
            }
            _ => None,
        }
    };
    w.set(ls.tools.model().lesson, card);
}

/// What the card shows for `run`; `canvas`: the Stage workspace the canvas shows, `sands`: the
/// canvas objects of the practice workspace.
fn card(h: &Handbook, run: &Running, canvas: Option<u8>, sands: usize) -> Card {
    let r = &run.runner;
    let subject = r.lesson.subject;
    let step = r.current();
    let status = match &r.phase {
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
        // The subject's introduction, unless the step is the subject itself (TU8).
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
        target: None,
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
        static FIRST: [Step; 2] = [Step { slug: "first-read", subject: "first", operation: None }, Step { slug: "first-op", subject: "first", operation: Some(Operation::OpenEdit) }];
        static SECOND: [Step; 1] = [Step { slug: "second-read", subject: "second", operation: None }];
        static SHADOWED: [Step; 1] = [Step { slug: "first", subject: "first", operation: None }];
        static LESSONS: [Lesson; 3] = [
            Lesson { subject: "first", prerequisites: &[], steps: &FIRST },
            Lesson { subject: "second", prerequisites: &[], steps: &SECOND },
            Lesson { subject: "first", prerequisites: &[], steps: &SHADOWED },
        ];
        let texts = [("first", "First things", "Why the first things come first."), ("first-read", "Read", "Read this."), ("first-op", "Open editing", "Open edit mode."), ("second", "Second things", ""), ("second-read", "Read more", "Read that.")];
        Handbook::new(LESSONS.iter().collect(), texts.iter().map(|&(s, h, b)| (s, (h, b))).collect(), vec![("first", None), ("nothing", None), ("second", None)], [("first-later", ("first", 1))].into_iter().collect())
    }

    #[test]
    fn a_page_starts_its_authored_start_its_subjects_lesson_or_its_step() {
        let h = handbook();
        let at = |page: &str| h.resolve(page).map(|(l, s)| (l.steps[0].slug, s));
        assert_eq!(at("first"), Some(("first-read", 0)), "the practice lesson before the reading one");
        assert_eq!(at("first-later"), Some(("first-read", 1)), "an authored start");
        assert_eq!(at("first-op"), Some(("first-read", 1)), "a step");
        assert_eq!(at("second"), Some(("second-read", 0)));
        assert_eq!(at("nothing"), None);
        assert_eq!(h.starting_pages(), ["first", "second"]);
        assert_eq!(h.next_page("first"), Some("second"), "the next page that starts a lesson");
        assert_eq!(h.next_page("second"), None);
    }

    #[test]
    fn a_lessons_state_follows_its_steps_by_precedence() {
        let h = handbook();
        let (lesson, _) = h.resolve("first").expect("a lesson");
        let p = |a: Progress, b: Progress| LearningProgress([("first-read".to_string(), a), ("first-op".to_string(), b)].into_iter().collect());
        assert_eq!(lesson_state(lesson, &p(Progress::Practiced, Progress::Practiced)), Progress::Practiced);
        assert_eq!(lesson_state(lesson, &p(Progress::Skipped, Progress::Unavailable)), Progress::Unavailable);
        assert_eq!(lesson_state(lesson, &p(Progress::Visited, Progress::Skipped)), Progress::Skipped);
        assert_eq!(lesson_state(lesson, &p(Progress::Practiced, Progress::Visited)), Progress::Visited);
        assert_eq!(lesson_state(lesson, &LearningProgress::default()), Progress::Visited);
    }

    /// The card through a lesson: the first step's text with the subject's introduction, the status
    /// by phase, Perform offered for a step's operation, Next on it unavailable in this slice and
    /// Retry offered, Skip recording it so, the next page offered when finished, the summary after
    /// Close.
    #[test]
    fn the_card_follows_the_runner() {
        let h = handbook();
        let (lesson, _) = h.resolve("first").expect("a lesson");
        let mut run = Running { runner: Runner::start(1, lesson, RunMode::Free, LearningProgress::default()), left: Pid::NIL, edit: false, practice: Some(Pid::generate()), stage: Some(4), closed: false };
        let c = card(&h, &run, Some(4), 0);
        assert_eq!((&*c.title, c.intro.as_deref(), &*c.instructions, &*c.status), ("First things", Some("Why the first things come first."), "Read this.", READY_READING));
        assert!(!c.can_perform && !c.can_retry && c.practice && c.next_page.is_none() && c.closed_summary.is_none() && c.target.is_none());
        assert!(!card(&h, &run, Some(5), 0).practice, "another workspace shown");
        run.runner.next(Observation::Viewed, 0, TIMEOUT_MS);
        let c = card(&h, &run, Some(4), 0);
        assert_eq!((&*c.instructions, &*c.status, c.can_perform), ("Open edit mode.", READY_OPERATION, true));
        run.runner.next(Observation::Unavailable(NOT_YET.into()), 0, TIMEOUT_MS);
        let c = card(&h, &run, Some(4), 0);
        assert_eq!((&*c.status, c.can_retry), (NOT_YET, true));
        run.runner.skip();
        let c = card(&h, &run, Some(4), 0);
        assert_eq!((&*c.status, c.next_page.as_deref(), &*c.instructions), (FINISHED, Some("Second things"), ""));
        assert_eq!(run.runner.progress.0.get("first-op"), Some(&Progress::Unavailable), "Skip records an unavailable step so");
        run.runner.close();
        run.closed = true;
        let c = card(&h, &run, Some(4), 2);
        assert!(c.closed_summary.as_deref().is_some_and(|s| s.starts_with("This example created 1 workspace and 2 canvas objects.")));
        assert!(!c.can_perform);
        // A step without its text, a subject without one: TU9's line, no introduction.
        let (second, _) = h.resolve("second").expect("a lesson");
        let other = Running { runner: Runner::start(2, second, RunMode::Assisted, LearningProgress::default()), left: Pid::NIL, edit: false, practice: None, stage: None, closed: false };
        let c = card(&h, &other, Some(4), 0);
        assert_eq!((c.intro.as_deref(), &*c.instructions, c.mode, c.practice), (None, "Read that.", CardMode::Assisted, false));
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
        assert!(check_content(owner.join("content").to_str().expect("utf-8"), Some(&owner)).is_err(), "inside the owner's directory");
        assert!(check_content("institute/trails", Some(&owner)).is_err(), "relative");
        assert!(check_content("https://example.org/Lince.lingua", Some(&owner)).is_err(), "not local");
        assert!(check_content(dir.path().join("missing").to_str().expect("utf-8"), Some(&owner)).is_err(), "missing");
        // Through a link into the owner's directory.
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(owner.join("content"), &link).expect("a link");
        assert!(check_content(link.to_str().expect("utf-8"), Some(&owner)).is_err(), "a link into it");
    }

    #[test]
    fn progress_is_replaced_atomically_and_read_back() {
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join("sub").join(PROGRESS_FILE);
        assert_eq!(read_progress(&path), LearningProgress::default(), "none yet");
        let p = LearningProgress([("first-read".to_string(), Progress::Visited), ("first".to_string(), Progress::Unavailable)].into_iter().collect());
        write_progress(&path, &p).expect("written");
        assert_eq!(read_progress(&path), p);
        assert!(!path.with_extension("json.tmp").exists(), "nothing left beside it");
        std::fs::write(&path, b"{ not json").expect("broken");
        assert_eq!(read_progress(&path), LearningProgress::default(), "a broken file reads as none");
    }

    #[test]
    fn teaching_text_drops_the_quotes_of_a_long_body() {
        assert_eq!(teaching_text("  \"\"\"\n  Read this.\n\"\"\"  "), "Read this.");
        assert_eq!(teaching_text(" plain "), "plain");
    }
}

/// The lesson engine on the null Stage with Content, as the window runs it (P-50).
#[cfg(test)]
mod null_stage {
    use super::*;
    use crate::adding::{Ext, SharedSink};
    use crate::workspace::{Feed, Items};
    use lince_scene::{Batch, BatchSink, NewWorkspace, Scene, SceneOp, Text, Value, Workspace as SavedWorkspace};
    use lince_tools_workspace::model::Op;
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

    /// Runs `f` on the Content thread and hands back what it returns.
    fn ask<T: Send + 'static>(go: &Go, f: impl FnOnce(&mut World) -> T + Send + 'static) -> T {
        let (rtx, rrx) = mpsc::channel();
        go.send(Box::new(move |w: &mut World| {
            let _ = rtx.send(f(w));
        }))
        .expect("posted");
        rrx.recv_timeout(PATIENCE).expect("Content answers")
    }

    fn model(w: &World) -> Rc<lince_tools_workspace::model::Model> {
        w.ext::<crate::store::Placing>().expect("placing").workspace.model()
    }

    /// What the card shows now.
    fn card_now(go: &Go) -> Option<Card> {
        ask(go, |w| w.peek(model(w).lesson).flatten())
    }

    /// The user's choice, as the tools hand it over.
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
            let edit = w.ext::<crate::store::Placing>().expect("placing").workspace.edit_mode(w);
            (crate::workspace::active(w), w.peek(model(w).lesson).flatten().map(|c| c.practice), edit)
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
        // Graph, shown, with its default elements.
        let mut scene = Scene::new();
        let graph = Pid::generate();
        scene.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace { workspace: SavedWorkspace::new(graph, "Graph", 0), settings: Vec::new() }))).expect("Graph");
        for o in crate::elements::seed(&scene, graph).expect("seeded") {
            scene.apply(&o).expect("the defaults");
        }
        let data = tempfile::tempdir().expect("a data directory");
        let progress_path = data.path().join(PROGRESS_FILE);
        let fonts = lince_stage::text::font::ui_font_db().expect("fonts");
        let (stage_ends, content_ends, _dynamics) = lince_wire::channels().expect("rings");
        let cfg = lince_stage::harness::NullStageConfig { fonts: Some(fonts.clone()), ..Default::default() };
        let (tx, batches) = mpsc::channel();
        let graph_elements = crate::elements::saved(&scene, graph);
        let (stage, grants, (adder, canvas, graph_placed)) = lince_stage::harness::spawn_null_with(cfg, stage_ends, move |s| {
            let canvas = s.add_workspace();
            let v = s.add_view(0, canvas);
            s.set_camera(v, [0.0, 0.0], 1.0);
            s.set_workspace_pid(canvas, graph);
            let sink = SharedSink::new(Box::new(ToTest(tx)));
            s.set_batch_sink(Box::new(sink.clone()));
            let graph_placed = crate::elements::place(s, canvas, &graph_elements);
            let (mut ext, adder) = Ext::new(None, canvas, graph, Some(sink)).expect("the extension");
            ext.spaces_mut().placed(graph, canvas, lince_scene::Cameras::default());
            ext.spaces_mut().set_order(s, &[graph]);
            ((adder, canvas, graph_placed), ext)
        })
        .expect("the null host starts");

        // Content as the window runs it, the lessons from the test's handbook.
        let (go, go_rx) = mpsc::channel::<Box<dyn FnOnce(&mut World) + Send>>();
        let (content_adder, content_scene, dir) = (adder.clone(), scene.clone(), data.path().to_path_buf());
        let content = std::thread::spawn(move || -> Vec<(u64, u64)> {
            let mut c = lince_content::content::Content::new(grants, fonts).expect("content");
            let tools = lince_components::Tools::install(&mut c.w);
            let ws_tools = crate::elements::declare(&mut c.w, &graph_placed, canvas);
            c.w.set_ext(Rc::new(crate::store::Placing { tools, workspace: ws_tools.clone(), canvas: Cell::new(canvas), adder: Some(content_adder.clone()), view: 0, sands: Default::default() }));
            let mut f = Feed::from_scene(&content_scene, graph, crate::commands::table(), dir.join("interface.lingua"));
            f.placed(graph, canvas, Items::of(&graph_placed));
            let rest = crate::workspace::install(&mut c.w, &ws_tools, f, content_adder.clone());
            crate::elements::carry_out(&mut c.w, &ws_tools, Rc::new(|_: &[lince_wire::ItemId]| {}), Some(rest));
            install(&mut c.w, &ws_tools, content_adder, Source::Given(super::tests::handbook()), &dir, Box::new(|| {}));
            let poster = c.w.poster();
            std::thread::spawn(move || {
                while let Ok(f) = go_rx.recv() {
                    poster.post(f);
                }
            });
            let c = c.run(content_ends, None);
            c.records.iter().map(|r| (r.t_handlers, r.t_publish)).collect()
        });
        // Every batch the Stage's sink took, in order, and the one wanted next.
        let mut seen: Vec<Batch> = Vec::new();
        let mut batch = |what: &str, want: &dyn Fn(&Batch) -> bool| -> Batch {
            loop {
                let b = batches.recv_timeout(PATIENCE).unwrap_or_else(|_| panic!("{what}"));
                seen.push(b.clone());
                if want(&b) {
                    return b;
                }
            }
        };
        let created = |b: &Batch| match b.ops.first() {
            Some(SceneOp::AddWorkspace(nw)) if &*nw.workspace.name == WORKSPACE_NAME => Some(nw.workspace.pid),
            _ => None,
        };
        let discarded = |b: &Batch, pid: Pid| b.ops.iter().any(|o| matches!(o, SceneOp::Setting { pid: p, key, value: Some(Value::Int(t)) } if *p == pid && *key == Text::from(crate::workspace::TRASHED) && *t == crate::workspace::DISCARDED));
        assert!(stage.settle(Duration::from_millis(50), PATIENCE), "the start rests");

        // The pages a lesson starts from are listed (the palette's practice rows, the card's TU11 pane).
        until("the handbook", &mut || ask(&go, |w| ready(w)));
        let pages = ask(&go, |w| w.peek(model(w).lesson_pages).unwrap_or_default().iter().map(|p| (p.page.to_string(), p.title.to_string())).collect::<Vec<_>>());
        assert_eq!(pages, [("first".to_string(), "First things".to_string()), ("second".to_string(), "Second things".to_string())]);
        assert_eq!(shown(&go), (Some(graph), None, false), "Graph shown, no lesson, edit mode off");

        // Start: the practice workspace saved in the Program's range, shown; the first step.
        let t = ask(&go, |w| {
            let t0 = lince_wire::now_ns();
            start(w, "first", RunMode::Free);
            (t0, lince_wire::now_ns())
        });
        let b = batch("the practice workspace is saved", &|b| created(b).is_some());
        assert_ne!(b.group & (1 << 63), 0, "the Program's undo range");
        let p1 = created(&b).expect("its pid");
        until("the practice workspace shown", &mut || shown(&go).0 == Some(p1) && shown(&go).1 == Some(true));
        let c = card_now(&go).expect("the card");
        assert_eq!((&*c.title, c.intro.as_deref(), &*c.instructions, &*c.status, c.can_perform), ("First things", Some("Why the first things come first."), "Read this.", READY_READING, false));
        let start_ns = ask(&go, |w| w.ext::<Lessons>().expect("lessons").last_start_ns.get());

        // Edit mode on during the lesson; it comes back off when the lesson ends.
        ask(&go, |w| w.set_edit_mode(true));
        until("edit mode on", &mut || shown(&go).2);

        // Next; Perform on the step's operation (unavailable here, Retry offered); Skip records it.
        op(&go, Op::Tutorial(TutorialOp::Next));
        let c = card_when(&go, "the second step", &|c| c.is_some_and(|c| &*c.status == READY_OPERATION)).expect("the card");
        assert_eq!((&*c.instructions, c.can_perform), ("Open edit mode.", true));
        op(&go, Op::Tutorial(TutorialOp::Perform));
        let c = card_when(&go, "not on the new core yet", &|c| c.is_some_and(|c| &*c.status == NOT_YET)).expect("the card");
        assert!(c.can_retry);
        op(&go, Op::Tutorial(TutorialOp::Retry));
        card_when(&go, "Retry readies the step again", &|c| c.is_some_and(|c| &*c.status == READY_OPERATION && !c.can_retry));
        op(&go, Op::Tutorial(TutorialOp::Perform));
        card_when(&go, "unavailable again", &|c| c.is_some_and(|c| &*c.status == NOT_YET));
        op(&go, Op::Tutorial(TutorialOp::Skip));
        let c = card_when(&go, "the page finished", &|c| c.is_some_and(|c| &*c.status == FINISHED)).expect("the card");
        assert_eq!(c.next_page.as_deref(), Some("Second things"));
        // Saved on the worker after the card's commands.
        until("the progress saved", &mut || {
            let p = read_progress(&progress_path);
            p.0.get("first-read") == Some(&Progress::Visited) && p.0.get("first-op") == Some(&Progress::Unavailable) && p.0.get("first") == Some(&Progress::Unavailable)
        });

        // Close, then Discard: back to Graph with edit mode off; the practice workspace trashed for good.
        op(&go, Op::Tutorial(TutorialOp::Close));
        let c = card_when(&go, "the summary", &|c| c.is_some_and(|c| c.closed_summary.is_some())).expect("the card");
        assert!(c.closed_summary.as_deref().is_some_and(|s| s.starts_with("This example created 1 workspace and 0 canvas objects.")), "{:?}", c.closed_summary);
        op(&go, Op::Tutorial(TutorialOp::Discard));
        card_when(&go, "the lesson ended", &|c| c.is_none());
        batch("the practice workspace trashed for good", &|b| discarded(b, p1));
        until("Graph shown again, edit mode off", &mut || shown(&go) == (Some(graph), None, false));
        let listed = |go: &Go| ask(go, |w| {
            let m = model(w);
            (w.peek(m.workspaces).unwrap_or_default().iter().filter(|r| &*r.name == WORKSPACE_NAME).count(), w.peek(m.trash).unwrap_or_default().len())
        });
        assert_eq!(listed(&go), (0, 0), "listed nowhere");

        // TU2: a start while a lesson runs discards that one first.
        op(&go, Op::Tutorial(TutorialOp::Start { page: Arc::from("second"), mode: CardMode::Free }));
        let p2 = created(&batch("the second practice workspace", &|b| created(b).is_some())).expect("its pid");
        until("the second practice workspace shown", &mut || shown(&go).0 == Some(p2));
        card_when(&go, "the second lesson", &|c| c.is_some_and(|c| &*c.title == "Second things"));
        op(&go, Op::Tutorial(TutorialOp::Start { page: Arc::from("first"), mode: CardMode::Assisted }));
        batch("the second one discarded", &|b| discarded(b, p2));
        let p3 = created(&batch("the third practice workspace", &|b| created(b).is_some())).expect("its pid");
        until("the third practice workspace shown", &mut || shown(&go).0 == Some(p3) && shown(&go).1 == Some(true));
        card_when(&go, "the first lesson again, in its mode", &|c| c.is_some_and(|c| &*c.title == "First things" && c.mode == CardMode::Assisted));

        // Close, then Keep: back to Graph; the practice workspace stays in the list.
        op(&go, Op::Tutorial(TutorialOp::Close));
        card_when(&go, "the summary", &|c| c.is_some_and(|c| c.closed_summary.is_some()));
        op(&go, Op::Tutorial(TutorialOp::Keep));
        card_when(&go, "the lesson ended", &|c| c.is_none());
        until("Graph shown again", &mut || shown(&go) == (Some(graph), None, false));
        assert_eq!(listed(&go), (1, 0), "the kept practice workspace is listed");

        drop(go);
        stage.stop().expect("a clean stop");
        let turns = content.join().expect("content stops");
        while let Ok(b) = batches.try_recv() {
            seen.push(b);
        }
        // The journal's view: the discarded ones are purged at the next start, the kept one stays.
        for b in &seen {
            for o in &b.ops {
                scene.apply(o).unwrap_or_else(|e| panic!("{o:?}: {e}"));
            }
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        let expired = crate::trash::expired(&scene, now);
        assert!(expired.contains(&p1) && expired.contains(&p2) && !expired.contains(&p3), "{expired:?}");
        assert!(scene.workspaces.contains_key(&p3));
        // The start's cost on the Content thread: its own work, then the turn that built the card.
        let card_turn = turns.iter().find(|(h, _)| *h >= t.1).map(|(h, p)| p - h).unwrap_or(0);
        eprintln!("lesson start on the Content thread: start {} µs (its own count {} µs), the next turn {} µs", (t.1 - t.0) / 1000, start_ns / 1000, card_turn / 1000);
    }
}
