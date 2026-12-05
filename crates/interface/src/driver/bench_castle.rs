//! A Laboratory Castle over a bench on the one store (stages 034 onward): a model document kept
//! by its own `ModelStore` in the Program's data directory, a few fields and buttons, and status
//! lines. Each placed item keeps its store in a folder of its own, named by the item's
//! persistent id, so it reopens where it was left.
//!
//! A stage gives a [`Bench`] (what opening the store, each button and the status lines do) and a
//! [`Spec`] (the title, the fields, the buttons and the names of the lines). Every action runs as
//! a job off the Content thread, one at a time; while one runs, another button says so.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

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

/// What a stage's bench does.
pub trait Bench: Send + Sized + 'static {
    /// Opens the store in `dir`, or makes it with the stage's fixture when there is none.
    fn open(dir: &Path) -> Result<Self, String>;
    /// Runs the button `action` with the fields' texts; what it did, in words.
    fn act(&mut self, action: &str, fields: &[String]) -> String;
    /// The status lines, in the order of [`Spec::lines`].
    fn lines(&self) -> Vec<String>;
}

/// What a bench's Castle shows.
pub struct Spec {
    pub title: &'static str,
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

/// One placed bench.
struct Castle<B> {
    dir: Option<PathBuf>,
    bench: RefCell<Option<Box<B>>>,
    busy: Cell<bool>,
    inert: bool,
    lines: Vec<Signal<Arc<str>>>,
    check: Signal<Arc<str>>,
    fields: RefCell<Vec<NodeIdx>>,
}

/// What a job hands back.
struct Done<B> {
    bench: Option<Box<B>>,
    check: String,
    lines: Vec<String>,
}

/// Declares `item` as a bench Castle of `spec`, its store under the item's id `pid`.
pub fn declare<B: Bench>(w: &mut World, item: ItemId, title: &str, pid: Pid, spec: &'static Spec) {
    let root = w.rt.root();
    let inert = w.is_inert(item);
    let dir = w
        .ext::<Folder>()
        .map(|f| f.0.join(spec.folder).join(pid.to_string()));
    let castle = w.within(root, |w| {
        Rc::new(Castle::<B> {
            dir,
            bench: RefCell::new(None),
            busy: Cell::new(false),
            inert,
            lines: spec
                .lines
                .iter()
                .map(|_| w.signal(Arc::<str>::from("")))
                .collect(),
            check: w.signal(Arc::<str>::from("Opening the store…")),
            fields: RefCell::new(Vec::new()),
        })
    });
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
        let mut fields = Vec::new();
        for (caption, initial) in spec.fields {
            fields.push(look::field(w, body, caption, initial, 256));
        }
        *castle.fields.borrow_mut() = fields;
        for row in spec.actions {
            let line = look::wrap_row(w, body);
            for action in row.iter().copied() {
                let c = castle.clone();
                look::button(w, line, action, move |w| run(w, &c, Some(action)));
            }
        }
    }
    let check = castle.check;
    look::status(w, body, spec.check, move |w| w.get(check));
}

/// Starts `action` (`None`: opening the store) as a job, unless one is running.
fn run<B: Bench>(w: &mut World, castle: &Rc<Castle<B>>, action: Option<&'static str>) {
    if castle.inert {
        return;
    }
    if castle.busy.get() {
        w.set(castle.check, Arc::from(BUSY));
        return;
    }
    let Some(dir) = castle.dir.clone() else {
        w.set(castle.check, Arc::from(NO_FOLDER));
        return;
    };
    let fields: Vec<String> = castle
        .fields
        .borrow()
        .iter()
        .map(|f| look::field_text(w, *f))
        .collect();
    let bench = castle.bench.borrow_mut().take();
    castle.busy.set(true);
    w.set(castle.check, Arc::from("Working…"));
    let c = castle.clone();
    w.job(
        move || work(bench, &dir, action, &fields),
        move |w: &mut World, done: Done<B>| settle(w, &c, done),
    );
}

/// A job's work: the store opened when it is not, then the action.
fn work<B: Bench>(
    bench: Option<Box<B>>,
    dir: &Path,
    action: Option<&str>,
    fields: &[String],
) -> Done<B> {
    let mut bench = match bench {
        Some(b) => b,
        None => match std::fs::create_dir_all(dir)
            .map_err(|e| e.to_string())
            .and_then(|()| B::open(dir))
        {
            Ok(b) => Box::new(b),
            Err(e) => {
                return Done {
                    bench: None,
                    check: format!("The store could not be opened: {e}"),
                    lines: Vec::new(),
                };
            }
        },
    };
    let check = match action {
        Some(action) => bench.act(action, fields),
        None => "Opened the store.".to_owned(),
    };
    Done {
        lines: bench.lines(),
        bench: Some(bench),
        check,
    }
}

/// A job's result taken in, on the Content thread.
fn settle<B: Bench>(w: &mut World, castle: &Rc<Castle<B>>, done: Done<B>) {
    *castle.bench.borrow_mut() = done.bench;
    castle.busy.set(false);
    for (signal, text) in castle.lines.iter().zip(done.lines) {
        w.set(*signal, Arc::from(text));
    }
    w.set(castle.check, Arc::from(done.check));
}
