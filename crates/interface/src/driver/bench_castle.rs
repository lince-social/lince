//! A Laboratory Castle over a bench on the one store (stages 034 onward): a model document kept
//! by its own `ModelStore` in the Program's data directory, a few fields and buttons, and status
//! lines. Each placed item keeps its store in a folder of its own, named by the item's
//! persistent id, so it reopens where it was left.
//!
//! A stage gives a [`Bench`] (what opening the store, each button and the status lines do) and a
//! [`Spec`] (the title, the fields, the buttons and the names of the lines). Every action runs as
//! a job off the Content thread, one at a time; while one runs, another button says so.

mod control;
mod playback;
pub(crate) mod owner;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use lince_content::jobs::JobId;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look;
use lince_scene::Pid;

/// Said when a button is pressed while an action runs.
pub const BUSY: &str = "Still working on the last action.";
/// Said when the Program gave no data directory.
pub const NO_FOLDER: &str = "No data folder for this Castle's store.";

/// The Program's data directory, where each bench keeps its store.
pub struct Folder(pub PathBuf);

/// Installs the data directory the benches keep their stores in.
pub fn install(w: &mut World, data: &Path) {
    w.set_ext(Rc::new(Folder(data.to_path_buf())));
}

/// For benches with a private running instance. Dropping its view for culling
/// keeps the instance. Closing the item retires its worker and completion.
#[derive(Clone, Default)]
pub struct Lifetime {
    closed: Arc<AtomicBool>,
    release: Arc<AtomicBool>,
}

impl Lifetime {
    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    pub(super) fn releasing(&self) -> bool {
        self.release.load(Ordering::Acquire)
    }

    pub(super) fn request_release(&self) {
        self.release.store(true, Ordering::Release);
    }

    fn take_release(&self) -> bool {
        self.release.swap(false, Ordering::AcqRel)
    }

    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }
}

/// What a stage's bench does.
pub trait Bench: Send + Sized + 'static {
    /// Opt in to an item-scoped job. Test the flag before publication and
    /// between bounded work units. An already committed edit stays committed.
    const ITEM_SCOPED: bool = true;
    /// Initial editable selection in this document, resolved on the worker.
    const SELECTION: &'static str;
    /// Local, explicit controller tools for this type of bench.
    const MODEL_TOOLS: Option<ModelTools> = None;
    fn model(&mut self) -> Option<&mut lince_journal::model::ModelStore>;
    /// Conditions on the settled document that are specific to this bench.
    fn validate_model(_doc: &lince_scene::doc::Document) -> Result<(), String> {
        Ok(())
    }
    /// Retire cached solver state after a controller edit or its undo.
    fn model_changed(&mut self) {}
    /// A private controller may opt into one priority cancellation action
    /// even while a long operation occupies the ordinary worker slot.
    const RELEASE_ACTION: Option<&'static str> = None;
    fn track(&mut self, _lifetime: Lifetime) {}

    /// Opens the store in `dir`, or makes it with the stage's fixture when there is none.
    fn open(dir: &Path) -> Result<Self, String>;
    /// Runs the button `action` with the fields' texts; what it did, in words.
    fn act(&mut self, action: &str, fields: &[String]) -> String;
    /// The status lines, in the order of [`Spec::lines`].
    fn lines(&self) -> Vec<String>;
}

/// Additional controls below a local bench's usual status line.
/// These fields follow its ordinary ones in `Bench::act`.
pub struct ModelTools {
    pub about: &'static str,
    pub fields: &'static [(&'static str, &'static str)],
    pub actions: &'static [&'static [&'static str]],
}

/// What a bench's Castle shows.
pub struct Spec {
    /// The folder of the stage's stores in the data directory.
    pub folder: &'static str,
    /// The paragraph under the title.
    pub about: &'static str,
    /// The fields: caption (and accessible name), initial text.
    pub fields: &'static [(&'static str, &'static str)],
    /// The buttons, row by row.
    pub actions: &'static [&'static [&'static str]],
    /// The names of the status lines [`Bench::lines`] fills.
    pub lines: &'static [&'static str],
    /// The name of the line that says what the last action did.
    pub check: &'static str,
}

/// Private previews move with the same owner and store as its native tools.
struct Session<B> {
    owner: B,
    controller: control::Host,
}

/// One placed bench.
struct Castle<B> {
    dir: Option<PathBuf>,
    bench: RefCell<Option<Box<Session<B>>>>,
    busy: Cell<bool>,
    lifetime: Option<Lifetime>,
    job: Cell<Option<JobId>>,
    inert: bool,
    item: ItemId,
    lines: Vec<Signal<Arc<str>>>,
    check: Signal<Arc<str>>,
    fields: RefCell<Vec<NodeIdx>>,
    controls: RefCell<Vec<NodeIdx>>,
    review: Signal<Arc<str>>,
    player: Rc<playback::Player>,
    priority: Cell<Option<&'static str>>,
}

/// What a job hands back.
struct Done<B> {
    bench: Option<Box<Session<B>>>,
    check: String,
    lines: Vec<String>,
    review: String,
}

/// Declares `item` as a bench Castle of `spec`, its store under the item's id `pid`.
pub fn declare<B: Bench>(w: &mut World, item: ItemId, title: &str, pid: Pid, spec: &'static Spec) {
    let root = if B::ITEM_SCOPED {
        w.kept_scope(item)
    } else {
        w.rt.root()
    };
    let inert = w.is_inert(item);
    let dir = w
        .ext::<Folder>()
        .map(|f| f.0.join(spec.folder).join(pid.to_string()));
    let castle = w.within(root, |w| {
        Rc::new(Castle::<B> {
            dir,
            bench: RefCell::new(None),
            busy: Cell::new(false),
            lifetime: B::ITEM_SCOPED.then(Lifetime::default),
            job: Cell::new(None),
            inert,
            item,
            lines: spec
                .lines
                .iter()
                .map(|_| w.signal(Arc::<str>::from("")))
                .collect(),
            check: w.signal(Arc::<str>::from("Opening the store…")),
            fields: RefCell::new(Vec::new()),
            controls: RefCell::new(Vec::new()),
            review: w.signal(Arc::<str>::from("")),
            player: playback::Player::new(w),
            priority: Cell::new(None),
        })
    });
    if let Some(lifetime) = castle.lifetime.clone() {
        let weak = Rc::downgrade(&castle);
        w.within(root, |w| {
            w.on_cleanup(move |w| {
                lifetime.close();
                if let Some(c) = weak.upgrade()
                    && let Some(job) = c.job.take()
                {
                    w.cancel_job(job);
                }
            })
        });
    }
    let built = castle.clone();
    let name = title.to_owned();
    w.add_item(
        item,
        title,
        Rc::new(move |w: &mut World, _, root| build(w, root, &name, spec, &built)),
    );
    if inert {
        w.set(castle.check, Arc::from(spec.about));
    } else {
        owner::register(w, &castle, pid);
        run(w, &castle, None);
    }
}

fn build<B: Bench>(
    w: &mut World,
    root: NodeIdx,
    title: &str,
    spec: &'static Spec,
    castle: &Rc<Castle<B>>,
) {
    let frame = look::castle_frame(w, root, title);
    let body = w.node(
        frame,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .gap(6.)
            .scroll_y(),
        Visual::NONE,
    );
    look::paragraph(w, body, look::SMALL, look::MUTED, spec.about);
    for (name, line) in spec.lines.iter().zip(&castle.lines) {
        let line = *line;
        look::status(w, body, name, move |w| w.get(line));
    }
    if !castle.inert {
        castle.fields.borrow_mut().clear();
        tools(w, body, castle, spec.fields, spec.actions);
    }
    let check = castle.check;
    look::status(w, body, spec.check, move |w| w.get(check));
    if !castle.inert && w.cell_source(castle.item).is_none() {
        if let Some(extra) = B::MODEL_TOOLS {
            look::paragraph(w, body, look::SMALL, look::MUTED, extra.about);
            tools(w, body, castle, extra.fields, extra.actions);
        }
        control::build(w, body, castle);
    }
}

fn tools<B: Bench>(
    w: &mut World,
    body: NodeIdx,
    castle: &Rc<Castle<B>>,
    fields: &'static [(&'static str, &'static str)],
    actions: &'static [&'static [&'static str]],
) {
    for (caption, initial) in fields {
        let field = look::field(w, body, caption, initial, 256);
        castle.fields.borrow_mut().push(field);
    }
    for row in actions {
        let line = look::wrap_row(w, body);
        for action in row.iter().copied() {
            let c = castle.clone();
            look::button(w, line, action, move |w| run(w, &c, Some(action)));
        }
    }
}

/// Starts `action` (`None`: opening the store) as a job, unless one is running.
fn run<B: Bench>(w: &mut World, castle: &Rc<Castle<B>>, action: Option<&'static str>) {
    if castle.inert || castle.lifetime.as_ref().is_some_and(Lifetime::closed) {
        return;
    }
    let release =
        action.is_some() && (action == B::RELEASE_ACTION || action == Some(control::RELEASE));
    if !release
        && let Some(action) = action
        && (control::owns(action)
            || B::MODEL_TOOLS.is_some_and(|m| m.actions.iter().any(|row| row.contains(&action))))
        && w.cell_source(castle.item).is_some()
    {
        w.set(
            castle.check,
            Arc::from("Use a local placement for model controls."),
        );
        return;
    }
    if castle.busy.get() {
        if let Some(lifetime) = &castle.lifetime
            && release
            && castle.priority.get().is_none()
        {
            castle.priority.set(action);
            lifetime.request_release();
            w.set(castle.check, Arc::from("Releasing…"));
            return;
        }
        w.set(castle.check, Arc::from(BUSY));
        return;
    }
    let Some(dir) = castle.dir.clone() else {
        w.set(castle.check, Arc::from(NO_FOLDER));
        return;
    };
    // A priority release can originate in a worker completion after the
    // view has been culled. It needs no (potentially retired) field nodes.
    let fields: Vec<String> = if release {
        Vec::new()
    } else {
        let nodes = if action.is_some_and(control::owns) {
            &castle.controls
        } else {
            &castle.fields
        };
        nodes
            .borrow()
            .iter()
            .map(|f| look::field_text(w, *f))
            .collect()
    };
    let bench = castle.bench.borrow_mut().take();
    castle.busy.set(true);
    w.set(castle.check, Arc::from("Working…"));
    let c = castle.clone();
    let lifetime = castle.lifetime.clone();
    let job = w.job(
        move || {
            if lifetime.as_ref().is_some_and(Lifetime::closed) {
                return None;
            }
            let done = work(bench, &dir, action, &fields, lifetime.as_ref());
            (!lifetime.as_ref().is_some_and(Lifetime::closed)).then_some(done)
        },
        move |w: &mut World, done: Option<Done<B>>| {
            c.job.set(None);
            // Cleanup can happen after the worker returned but before the
            // content queue dispatches this callback.
            if let Some(done) = done
                && !c.lifetime.as_ref().is_some_and(Lifetime::closed)
            {
                if c.lifetime.as_ref().is_some_and(Lifetime::take_release) {
                    // Keep the owner on the worker path. Never publish the
                    // cancelled job's status or allow another command between
                    // finishing its current work unit and disconnecting it.
                    *c.bench.borrow_mut() = done.bench;
                    c.busy.set(false);
                    run(w, &c, c.priority.take().or(B::RELEASE_ACTION));
                } else {
                    settle(w, &c, done);
                }
            }
        },
    );
    if B::ITEM_SCOPED {
        castle.job.set(Some(job));
    }
}

/// A job's work: the store opened when it is not, then the action.
fn work<B: Bench>(
    bench: Option<Box<Session<B>>>,
    dir: &Path,
    action: Option<&str>,
    fields: &[String],
    lifetime: Option<&Lifetime>,
) -> Done<B> {
    let mut bench = match bench {
        Some(b) => b,
        None => match std::fs::create_dir_all(dir)
            .map_err(|e| e.to_string())
            .and_then(|()| B::open(dir))
        {
            Ok(owner) => Box::new(Session {
                owner,
                controller: control::Host::default(),
            }),
            Err(e) => {
                return Done {
                    bench: None,
                    check: format!("The store could not be opened: {e}"),
                    lines: Vec::new(),
                    review: String::new(),
                };
            }
        },
    };
    if let Some(lifetime) = lifetime {
        bench.owner.track(lifetime.clone());
    }
    let Session { owner, controller } = bench.as_mut();
    let check = match action {
        Some(action) => controller.dispatch(owner, dir, action, fields, lifetime),
        None => "Opened the store.".to_owned(),
    };
    Done {
        lines: owner.lines(),
        review: controller.review(),
        bench: Some(bench),
        check,
    }
}

/// A job's result taken in, on the Content thread.
fn settle<B: Bench>(w: &mut World, castle: &Rc<Castle<B>>, mut done: Done<B>) {
    if let Some(bench) = done.bench.as_mut() && bench.controller.retire() {
        done.review = bench.controller.review();
        done.check = done.review.clone();
    }
    let clip = done.bench.as_ref().and_then(|s| s.controller.proposal.as_ref())
        .and_then(|p| p.clip.as_ref());
    castle.player.bind(w, clip);
    *castle.bench.borrow_mut() = done.bench;
    castle.busy.set(false);
    for (signal, text) in castle.lines.iter().zip(done.lines) {
        w.set(*signal, Arc::from(text));
    }
    w.set(castle.check, Arc::from(done.check));
    w.set(castle.review, Arc::from(done.review));
}
