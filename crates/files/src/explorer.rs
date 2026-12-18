//! The file explorer (the design's `05ae` §A): folders the user granted,
//! shown as a tree or a grid, searched by path, with new files and folders, renames, moves and a
//! deletion that can be undone.
//!
//! What exists is what shows: the entries are one virtual list (a grid is the same list with
//! several cells per row), so a folder of 20,000 entries costs the rows in view. Listing,
//! searching, watching and every change of files are runs (`crate::runs`): they work off the
//! interaction threads, and the explorer shows what they answer. Nothing runs while the explorer
//! is not shown: its watch and its listings under way end when its rows are released, and what it
//! had read is read again when it shows next.
//!
//! No path is named here (`05u` #40): a root is a folder the user chose in the interface's
//! picker, and every entry is a place inside it.

use crate::runs::{Change, FileOp, FilesRun, Found, Listing, OpDone, Ticket, mailbox, place};
use lince_content::bus::{MutationId, Reply};
use lince_content::drag::DragOffer;
use lince_content::list::ListDef;
use lince_content::reactive::{Host, Memo, RtExt, Signal};
use lince_content::rows::{Action, Live, NIL, NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::view_state::PerItem;
use lince_content::vocab::{FileMode, FileScope, ItemId, Mods};
use lince_content::world::{Builder, ShellEvent, World};
use lince_controls::look::{self, BODY, INK};

/// The old explorer's small lines (its location, status, selection and caption): 12 px Ink.
const SMALL: f32 = 12.0;
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

/// A new explorer's size (FE1).
pub const SIZE: [f32; 2] = [560.0, 700.0];
/// The most folders one explorer shows as roots (FE3).
pub const MAX_ROOTS: usize = 16;
/// The most rows the tree shows (FE31).
pub const MAX_ROWS: usize = 100_000;
/// A tree row's height, and a grid cell's size (FE10, FE11).
pub const ROW_H: f32 = 30.0;
pub const CELL: [f32; 2] = [150.0, 76.0];
/// The longest path search (FE40) and the longest name or destination (FE20).
pub const MAX_QUERY_CHARS: usize = 256;
pub const MAX_NAME_CHARS: usize = 4096;
/// Folders listed at once (FE30).
const LISTINGS: usize = 4;
/// The places "Back" remembers (FE8).
const HISTORY: usize = 64;
/// Letters typed within this long of each other make one prefix (FE16).
const TYPE_AHEAD_NS: u64 = 1_000_000_000;
const F5: u32 = 0xffc2;
/// The status before any root is chosen, and while the saved roots open (the old wording).
const CHOOSE_ROOTS: &str = "Choose one or more directories";
const OPENING: &str = "Opening directories…";
const TOO_MANY: &str = "At most 16 roots can be open";
const KP_ENTER: u32 = 0xff8d;

/// The named event the explorer sends from the root when the user opens a file (FE13), carrying
/// an [`OpenFile`]: the Program places what shows it (the code editor, the document viewer).
pub const OPEN_FILE: &str = "open-file";

/// What [`OPEN_FILE`] carries: the file's place inside its grant and its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenFile {
    pub place: Arc<str>,
    pub name: Arc<str>,
}

/// The named event sent from the root after an entry was moved or renamed (FE23), carrying a
/// [`Moved`]: whoever shows a file under the old place follows it.
pub const FILE_MOVED: &str = "file-moved";

/// What [`FILE_MOVED`] carries: the entry's old and new place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moved {
    pub from: Arc<str>,
    pub to: Arc<str>,
}

/// The named event an embedded explorer (the IDE's) sends from the root when "Extract" is
/// pressed, carrying an [`ExplorerDef`] of what it shows: the Program places a File Explorer
/// Castle with those folders at the centre of the view (the old `Control::Extract`).
pub const EXTRACT: &str = "extract-explorer";

/// A folder the user granted: the grant's source and the folder's own name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    pub source: Arc<str>,
    pub name: Arc<str>,
}

/// An explorer's settings, saved with the workspace (FE60).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExplorerDef {
    pub roots: Vec<Root>,
    pub grid: bool,
    /// Whether what `.gitignore` names shows too.
    pub ignored: bool,
}

/// One row of the tree, one cell of the grid, or one path a search found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub place: Arc<str>,
    /// What it shows: a root's name, an entry's name, or a found entry's path inside its root.
    pub name: Arc<str>,
    pub directory: bool,
    pub link: bool,
    pub depth: u16,
    /// A root's own row: it can be taken out of the explorer, never renamed, moved or deleted.
    pub root: bool,
    pub size: u64,
    pub modified_ms: i64,
}

struct Kept {
    item: ItemId,
    roots: Signal<Rc<Vec<Root>>>,
    grid: Signal<bool>,
    ignored: Signal<bool>,
    /// The folders open in the tree, by place.
    expanded: Signal<Rc<BTreeSet<Arc<str>>>>,
    /// The folder shown alone ("Open folder"); none: the roots.
    directory: Signal<Option<Arc<str>>>,
    history: RefCell<Vec<Option<Arc<str>>>>,
    selected: Signal<Option<Arc<str>>>,
    /// The listings read so far, by folder (each a run's reply, shared), and those to read again
    /// while they keep showing; `rev` counts their changes.
    cache: RefCell<FxHashMap<Arc<str>, Reply>>,
    stale: RefCell<FxHashSet<Arc<str>>>,
    rev: Signal<u32>,
    /// The listings under way; `listing_rev` counts their starts and ends.
    listing: RefCell<FxHashMap<Arc<str>, MutationId>>,
    listing_rev: Signal<u32>,
    /// What a search found, while it shows, and the search under way.
    found: Signal<Option<Rc<Vec<Row>>>>,
    searching: Cell<Option<MutationId>>,
    status: Signal<Arc<str>>,
    /// The "Files…" panel shows.
    files_open: Signal<bool>,
    /// The entry whose deletion waits for its second press (FE25).
    confirm: Signal<Option<Arc<str>>>,
    /// The last deletion, for "Undo delete" (FE26).
    trash: RefCell<Option<Ticket>>,
    /// The change of files under way (one at a time, FE27).
    busy: Cell<Option<MutationId>>,
    watch: Cell<Option<MutationId>>,
    watch_rev: Signal<u32>,
    /// The fields' texts, kept while the explorer has no rows.
    name_text: RefCell<Arc<str>>,
    query_text: RefCell<Arc<str>>,
    /// Type-ahead: the prefix, when its last letter came, and whether it already found nothing.
    typed: RefCell<(String, u64, bool)>,
    /// The list while it is built, its cells per row, and the click count of the last press.
    list: Cell<NodeIdx>,
    cols: Cell<u32>,
    clicks: Cell<u8>,
    hooked: Cell<bool>,
    /// Embedded in another Castle (the IDE's): where an opened file goes instead of the root's
    /// [`OPEN_FILE`], and the explorer's own width (its grid's cells follow it).
    on_open: RefCell<Option<OpenHook>>,
    width: Cell<Option<f32>>,
}

/// Where an embedded explorer's opened file goes.
pub type OpenHook = Rc<dyn Fn(&mut World, OpenFile)>;

/// The explorers' kept state, by item.
#[derive(Default)]
pub struct Store {
    kept: PerItem<Kept>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("explorer::Store")
            .field("items", &self.kept.items())
            .finish()
    }
}

impl Store {
    fn kept(&self, w: &mut World, item: ItemId, def: &ExplorerDef) -> Rc<Kept> {
        let k = self.kept.get_or_make(w, item, |w| {
            let roots: Vec<Root> = def.roots.iter().take(MAX_ROOTS).cloned().collect();
            let expanded: BTreeSet<Arc<str>> = roots.iter().map(|r| r.source.clone()).collect();
            let status = if roots.is_empty() {
                CHOOSE_ROOTS
            } else {
                OPENING
            };
            Kept {
                item,
                roots: w.signal(Rc::new(roots)),
                grid: w.signal(def.grid),
                ignored: w.signal(def.ignored),
                expanded: w.signal(Rc::new(expanded)),
                directory: w.signal(None),
                history: RefCell::default(),
                selected: w.signal(None),
                cache: RefCell::default(),
                stale: RefCell::default(),
                rev: w.signal(0),
                listing: RefCell::default(),
                listing_rev: w.signal(0),
                found: w.signal(None),
                searching: Cell::new(None),
                status: w.signal(Arc::from(status)),
                files_open: w.signal(false),
                confirm: w.signal(None),
                trash: RefCell::default(),
                busy: Cell::new(None),
                watch: Cell::new(None),
                watch_rev: w.signal(0),
                name_text: RefCell::new(Arc::from("")),
                query_text: RefCell::new(Arc::from("")),
                typed: RefCell::default(),
                list: Cell::new(NIL),
                cols: Cell::new(1),
                clicks: Cell::new(1),
                hooked: Cell::new(false),
                on_open: RefCell::new(None),
                width: Cell::new(None),
            }
        });
        if !k.hooked.replace(true) {
            let k2 = k.clone();
            self.kept.within(w, item, |w| {
                w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
                    ShellEvent::FileGranted { item, grants } if *item == k2.item => {
                        for g in grants.iter().filter(|g| g.scope == FileScope::Folder) {
                            add_root(
                                w,
                                &k2,
                                Root {
                                    source: Arc::from(&*g.source),
                                    name: Arc::from(&*g.name),
                                },
                            );
                        }
                    }
                    ShellEvent::FileRefused { item, reason }
                        if *item == k2.item && &**reason != lince_content::files::CANCELLED =>
                    {
                        say(w, &k2, &**reason)
                    }
                    _ => {}
                }));
            });
        }
        k
    }

    /// The settings to save (FE60).
    pub fn settings(&self, w: &World, item: ItemId) -> Option<ExplorerDef> {
        let k = self.kept.get(w, item)?;
        Some(ExplorerDef {
            roots: w.peek(k.roots)?.to_vec(),
            grid: w.peek(k.grid)?,
            ignored: w.peek(k.ignored)?,
        })
    }

    /// Whether item `item` is an explorer with kept state.
    pub fn has(&self, w: &World, item: ItemId) -> bool {
        self.kept.get(w, item).is_some()
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.kept.forget(w, item);
    }
}

/// What the builder's parts share.
#[derive(Clone)]
struct Cx {
    k: Rc<Kept>,
    rows: Memo<Rc<Vec<Row>>>,
    /// The selected entry's index among the rows, while it shows.
    sel: Memo<Option<u32>>,
}

fn say(w: &mut World, k: &Kept, msg: impl Into<Arc<str>>) {
    w.set(k.status, msg.into());
}

fn bump(w: &mut World, s: Signal<u32>) {
    let v = w.peek(s).unwrap_or(0);
    w.set(s, v.wrapping_add(1));
}

/// `s` cut to `n` characters, ending in "…" when it was longer.
pub fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// A size as a row shows it: bytes below 1 KiB, then one decimal of the largest unit.
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// The day of an instant (ms since 1970, UTC) as `YYYY-MM-DD`; empty when unknown.
pub fn date_text(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let z = ms.div_euclid(86_400_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// A place as the user reads it: its root's name, then its path inside it.
fn shown(roots: &[Root], p: &str) -> String {
    let root = place::root_of(p);
    let name = roots
        .iter()
        .find(|r| &*r.source == root)
        .map_or("Folder", |r| &*r.name);
    let rel = place::rel_of(p);
    if rel.is_empty() {
        name.to_string()
    } else {
        format!("{name}/{rel}")
    }
}

/// The rows of folder `dir`'s entries under `depth`, with the open folders' own entries below
/// each (FE10): at most 64 levels and [`MAX_ROWS`] rows.
fn flatten(
    cache: &FxHashMap<Arc<str>, Reply>,
    expanded: &BTreeSet<Arc<str>>,
    dir: &str,
    depth: u16,
    out: &mut Vec<Row>,
) {
    if depth > 64 || out.len() >= MAX_ROWS || !expanded.contains(dir) {
        return;
    }
    let Some(listing) = cache.get(dir).and_then(|r| r.get::<Listing>()) else {
        return;
    };
    for e in &listing.entries {
        if out.len() >= MAX_ROWS {
            break;
        }
        let p = place::join(dir, &e.name);
        out.push(Row {
            place: p.clone(),
            name: e.name.clone(),
            directory: e.directory,
            link: e.link,
            depth,
            root: false,
            size: e.size,
            modified_ms: e.modified_ms,
        });
        if e.directory {
            flatten(cache, expanded, &p, depth + 1, out);
        }
    }
}

/// What the list shows (FE10–FE12): a search's results; else the folder shown alone — its entries
/// as cells in the grid, itself and its open folders in the tree; else the roots.
fn build_rows(w: &mut World, k: &Kept) -> Rc<Vec<Row>> {
    if let Some(found) = w.get(k.found) {
        return found;
    }
    let (roots, grid, dir, expanded) = (
        w.get(k.roots),
        w.get(k.grid),
        w.get(k.directory),
        w.get(k.expanded),
    );
    let _ = w.get(k.rev);
    let cache = k.cache.borrow();
    let mut out = Vec::new();
    match dir {
        Some(dir) if grid => {
            if let Some(listing) = cache.get(&dir).and_then(|r| r.get::<Listing>()) {
                out.extend(listing.entries.iter().map(|e| Row {
                    place: place::join(&dir, &e.name),
                    name: e.name.clone(),
                    directory: e.directory,
                    link: e.link,
                    depth: 1,
                    root: false,
                    size: e.size,
                    modified_ms: e.modified_ms,
                }));
            }
        }
        Some(dir) => {
            out.push(Row {
                place: dir.clone(),
                name: shown(&roots, &dir).into(),
                directory: true,
                link: false,
                depth: 0,
                root: false,
                size: 0,
                modified_ms: 0,
            });
            flatten(&cache, &expanded, &dir, 1, &mut out);
        }
        None => {
            for r in roots.iter() {
                out.push(Row {
                    place: r.source.clone(),
                    name: r.name.clone(),
                    directory: true,
                    link: false,
                    depth: 0,
                    root: true,
                    size: 0,
                    modified_ms: 0,
                });
                if !grid {
                    flatten(&cache, &expanded, &r.source, 1, &mut out);
                }
            }
        }
    }
    Rc::new(out)
}

/// A folder the picker granted joins the roots, open (FE3).
fn add_root(w: &mut World, k: &Kept, root: Root) {
    let mut roots = w.peek(k.roots).map(|r| r.to_vec()).unwrap_or_default();
    if roots.iter().any(|r| r.source == root.source) {
        return;
    }
    if roots.len() >= MAX_ROOTS {
        return say(w, k, TOO_MANY);
    }
    let source = root.source.clone();
    roots.push(root);
    w.set(k.roots, Rc::new(roots));
    let mut expanded = w.peek(k.expanded).map(|e| (*e).clone()).unwrap_or_default();
    expanded.insert(source);
    w.set(k.expanded, Rc::new(expanded));
    say(w, k, look::tr(look::Tr::Ready));
}

/// "×" on a root's row (FE4): the root leaves the explorer with everything read under it.
fn remove_root(w: &mut World, k: &Kept, source: &str) {
    let roots: Vec<Root> = w
        .peek(k.roots)
        .map(|r| r.iter().filter(|r| &*r.source != source).cloned().collect())
        .unwrap_or_default();
    w.set(k.roots, Rc::new(roots));
    stop_search(w, k);
    w.set(k.found, None);
    k.cache
        .borrow_mut()
        .retain(|p, _| !place::within(p, source));
    k.stale.borrow_mut().retain(|p| !place::within(p, source));
    let gone: Vec<(Arc<str>, MutationId)> = k
        .listing
        .borrow()
        .iter()
        .filter(|(p, _)| place::within(p, source))
        .map(|(p, id)| (p.clone(), *id))
        .collect();
    for (p, id) in gone {
        k.listing.borrow_mut().remove(&p);
        w.forget_run(id);
    }
    let expanded: BTreeSet<Arc<str>> = w
        .peek(k.expanded)
        .map(|e| {
            e.iter()
                .filter(|p| !place::within(p, source))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    w.set(k.expanded, Rc::new(expanded));
    if w.peek(k.directory)
        .flatten()
        .is_some_and(|d| place::within(&d, source))
    {
        w.set(k.directory, None);
    }
    if w.peek(k.selected)
        .flatten()
        .is_some_and(|s| place::within(&s, source))
    {
        w.set(k.selected, None);
    }
    if k.trash
        .borrow()
        .as_ref()
        .is_some_and(|t| &*t.root == source)
    {
        *k.trash.borrow_mut() = None;
    }
    k.history.borrow_mut().clear();
    bump(w, k.rev);
    bump(w, k.listing_rev);
}

fn stop_search(w: &mut World, k: &Kept) {
    if let Some(id) = k.searching.take() {
        w.forget_run(id);
    }
}

/// Everything read is dropped and read again (FE6: "Refresh", the ignored toggle, a search).
fn reset(w: &mut World, k: &Kept) {
    stop_search(w, k);
    w.set(k.found, None);
    k.cache.borrow_mut().clear();
    k.stale.borrow_mut().clear();
    let running: Vec<MutationId> = k.listing.borrow_mut().drain().map(|(_, id)| id).collect();
    for id in running {
        w.forget_run(id);
    }
    bump(w, k.rev);
    bump(w, k.listing_rev);
}

/// Shows folder `dir` alone, or the roots (FE7–FE9); `remember`: "Back" returns from it.
fn enter(w: &mut World, k: &Kept, dir: Option<Arc<str>>, remember: bool) {
    let roots = w.peek(k.roots).unwrap_or_default();
    if dir
        .as_ref()
        .is_some_and(|d| !roots.iter().any(|r| place::within(d, &r.source)))
    {
        return;
    }
    reset(w, k);
    let previous = w.peek(k.directory).flatten();
    if remember && previous != dir {
        let mut h = k.history.borrow_mut();
        if h.len() == HISTORY {
            h.remove(0);
        }
        h.push(previous);
    }
    let expanded: BTreeSet<Arc<str>> = match &dir {
        Some(d) => BTreeSet::from([d.clone()]),
        None => roots.iter().map(|r| r.source.clone()).collect(),
    };
    w.set(k.expanded, Rc::new(expanded));
    w.set(k.directory, dir);
    w.set(k.selected, None);
    w.set(k.confirm, None);
    let list = k.list.get();
    if w.rows.is_live(list) {
        w.list_scroll_to(list, 0);
    }
}

/// Opens or closes a folder of the tree (FE10); closing it closes what is open under it.
fn toggle(w: &mut World, k: &Kept, dir: &Arc<str>) {
    let mut expanded = w.peek(k.expanded).map(|e| (*e).clone()).unwrap_or_default();
    if expanded.contains(dir) {
        expanded.retain(|p| !place::within(p, dir));
    } else {
        if k.cache.borrow().contains_key(dir) {
            k.stale.borrow_mut().insert(dir.clone());
        }
        expanded.insert(dir.clone());
    }
    w.set(k.expanded, Rc::new(expanded));
    bump(w, k.rev);
}

/// The user opens a file (FE13): whoever places files hears it; an embedded explorer's host
/// shows it.
fn open(w: &mut World, k: &Kept, at: &Arc<str>) {
    let file = OpenFile {
        place: at.clone(),
        name: place::name_of(at).into(),
    };
    let hook = k.on_open.borrow().clone();
    if let Some(hook) = hook.filter(|_| goes_to_hook(&file.name)) {
        return hook(w, file);
    }
    let (root, name) = (w.rt.root(), w.rt.event_name(OPEN_FILE));
    w.emit(root, name, Rc::new(file));
}

/// Whether a file opened in an explorer that an embedding Castle hooked goes to that hook. A
/// `.ailuros` never does: it always reaches the Program's project opener through [`OPEN_FILE`], so
/// opening a project from the IDE's embedded explorer is the same action as from the File
/// Explorer, and never a text editor over the archive.
fn goes_to_hook(name: &str) -> bool {
    !name
        .to_ascii_lowercase()
        .ends_with(crate::drop::PROJECT_SUFFIX)
}

/// Return, or a double click (FE13): a folder opens or closes in the tree and is entered in the
/// grid and from a search's results; a file is opened.
fn activate(w: &mut World, cx: &Cx, row: &Row) {
    let k = &cx.k;
    if !row.directory {
        return open(w, k, &row.place);
    }
    let found = w.peek(k.found).flatten().is_some();
    if found || w.peek(k.grid).unwrap_or(false) {
        enter(w, k, Some(row.place.clone()), true);
    } else {
        toggle(w, k, &row.place);
    }
}

fn select(w: &mut World, cx: &Cx, i: usize) {
    let rows = w.untrack(|w| w.read(cx.rows));
    let Some(row) = rows.get(i) else { return };
    let k = &cx.k;
    if w.peek(k.selected).flatten().as_ref() != Some(&row.place) {
        w.set(k.confirm, None);
    }
    w.set(k.selected, Some(row.place.clone()));
    let list = k.list.get();
    if w.rows.is_live(list) {
        w.list_scroll_to(list, (i / k.cols.get().max(1) as usize) as u32);
    }
}

fn selected_row(w: &mut World, cx: &Cx) -> Option<Row> {
    let i = w.untrack(|w| w.read(cx.sel))?;
    w.untrack(|w| w.read(cx.rows)).get(i as usize).cloned()
}

/// The folder a new entry goes into (FE20): the selected folder, else the selected file's folder,
/// else the folder shown, else the only root.
fn base_folder(w: &mut World, cx: &Cx) -> Result<Arc<str>, &'static str> {
    if let Some(row) = selected_row(w, cx) {
        return if row.directory {
            Ok(row.place)
        } else {
            place::parent_of(&row.place)
                .map(Arc::from)
                .ok_or("Select a parent folder")
        };
    }
    if let Some(dir) = w.peek(cx.k.directory).flatten() {
        return Ok(dir);
    }
    let roots = w.peek(cx.k.roots).unwrap_or_default();
    match roots.as_slice() {
        [only] => Ok(only.source.clone()),
        _ => Err("Select a parent folder"),
    }
}

/// Starts a change of files, one at a time (FE27); `then` hears what it did.
fn run_op(w: &mut World, cx: &Cx, op: FileOp) {
    let k = cx.k.clone();
    if k.busy.get().is_some() {
        return say(w, &k, "Wait for the current file operation");
    }
    let id = w.run(Some(k.item), None, &FilesRun::Op(op.clone()).spec());
    k.busy.set(Some(id));
    w.on_run_end(id, move |w, state| {
        k.busy.set(None);
        if !w.rt_ref().signal_alive(k.status.id) {
            return;
        }
        w.set(k.confirm, None);
        match state {
            RunState::Done(reply) => match reply.as_ref().and_then(|r| r.get::<OpDone>()) {
                Some(done) => op_done(w, &k, &op, done),
                None => say(w, &k, "Done"),
            },
            RunState::Failed(why) => say(w, &k, why.clone()),
            _ => {}
        }
        w.forget_run(id);
    });
}

/// A change of files was made: the folders it touched are read again, and what named the old
/// place follows the new one.
fn op_done(w: &mut World, k: &Kept, op: &FileOp, done: &OpDone) {
    let roots = w.peek(k.roots).unwrap_or_default();
    let mut touched: Vec<Arc<str>> = Vec::new();
    let mut parent = |p: &str| {
        if let Some(d) = place::parent_of(p) {
            touched.push(Arc::from(d));
        }
    };
    match done {
        OpDone::Created { place: made } => {
            parent(made);
            say(w, k, format!("Created {}", shown(&roots, made)));
            w.set(k.selected, Some(made.clone()));
            if matches!(op, FileOp::NewFile { .. }) {
                open(w, k, made);
            }
        }
        OpDone::Moved { from, to } => {
            parent(from);
            parent(to);
            let moved = |p: &Arc<str>| {
                if place::within(p, from) {
                    Arc::from(format!("{to}{}", &p[from.len()..]))
                } else {
                    p.clone()
                }
            };
            let expanded: BTreeSet<Arc<str>> = w
                .peek(k.expanded)
                .map(|e| e.iter().map(&moved).collect())
                .unwrap_or_default();
            w.set(k.expanded, Rc::new(expanded));
            if let Some(d) = w.peek(k.directory).flatten() {
                w.set(k.directory, Some(moved(&d)));
            }
            k.cache.borrow_mut().retain(|p, _| !place::within(p, from));
            w.set(k.selected, Some(to.clone()));
            say(w, k, format!("Moved to {}", shown(&roots, to)));
            let (root, name) = (w.rt.root(), w.rt.event_name(FILE_MOVED));
            w.emit(
                root,
                name,
                Rc::new(Moved {
                    from: from.clone(),
                    to: to.clone(),
                }),
            );
        }
        OpDone::Trashed { ticket } => {
            parent(&place::join(&ticket.root, &ticket.original));
            *k.trash.borrow_mut() = Some(ticket.clone());
            w.set(k.selected, None);
            say(w, k, "Moved to .lince-trash. Undo delete restores it.");
        }
        OpDone::Restored { place: back } => {
            parent(back);
            *k.trash.borrow_mut() = None;
            w.set(k.selected, Some(back.clone()));
            say(w, k, format!("Restored {}", shown(&roots, back)));
        }
    }
    {
        let cache = k.cache.borrow();
        let mut stale = k.stale.borrow_mut();
        stale.extend(touched.into_iter().filter(|d| cache.contains_key(d)));
    }
    bump(w, k.rev);
}

/// "New file" and "New folder" (FE20–FE21): the name field's text, a name or a path of names,
/// inside the base folder.
fn new_entry(w: &mut World, cx: &Cx, folder: bool) {
    let k = &cx.k;
    let text = k.name_text.borrow().trim().to_string();
    if text.is_empty() {
        w.set(k.files_open, true);
        return say(
            w,
            k,
            if folder {
                "Type the new folder's name, then press New folder"
            } else {
                "Type the new file's name, then press New file"
            },
        );
    }
    if !place::valid_rel(&text) {
        return say(
            w,
            k,
            "A new entry needs a name, or a path of names inside the folder",
        );
    }
    let base = match base_folder(w, cx) {
        Ok(b) => b,
        Err(e) => return say(w, k, e),
    };
    let full = place::join(&base, &text);
    let (Some(dir), name) = (
        place::parent_of(&full).map(Arc::<str>::from),
        Arc::<str>::from(place::name_of(&full)),
    ) else {
        return;
    };
    run_op(
        w,
        cx,
        if folder {
            FileOp::NewFolder { dir, name }
        } else {
            FileOp::NewFile { dir, name }
        },
    );
}

/// The selected entry, when it can be changed (FE22): not a root.
fn changeable(w: &mut World, cx: &Cx) -> Result<Row, &'static str> {
    let row = selected_row(w, cx).ok_or("Select a file or folder first")?;
    if row.root || place::rel_of(&row.place).is_empty() {
        return Err("Selected roots cannot be renamed, moved, or deleted");
    }
    Ok(row)
}

/// "Rename" (FE22): one name, in the entry's own folder.
fn rename(w: &mut World, cx: &Cx) {
    let k = &cx.k;
    let row = match changeable(w, cx) {
        Ok(r) => r,
        Err(e) => return say(w, k, e),
    };
    let name = k.name_text.borrow().trim().to_string();
    if !place::valid_name(&name) {
        return say(w, k, "Rename needs a single file or folder name");
    }
    let Some(dir) = place::parent_of(&row.place) else {
        return;
    };
    let to = place::join(dir, &name);
    run_op(
        w,
        cx,
        FileOp::Move {
            entry: row.place.clone(),
            to,
        },
    );
}

/// Where "Move" goes (FE23): `folder/name` inside the entry's own root, or `/Root name/folder/name`
/// inside another of the explorer's roots.
pub fn destination(roots: &[Root], entry: &str, text: &str) -> Option<Arc<str>> {
    let text = text.trim();
    match text.strip_prefix('/') {
        Some(rest) => {
            let (root_name, inner) = rest.split_once('/')?;
            let root = roots.iter().find(|r| &*r.name == root_name)?;
            place::valid_rel(inner).then(|| place::join(&root.source, inner))
        }
        None => place::valid_rel(text).then(|| place::join(place::root_of(entry), text)),
    }
}

fn move_to(w: &mut World, cx: &Cx) {
    let k = &cx.k;
    let row = match changeable(w, cx) {
        Ok(r) => r,
        Err(e) => return say(w, k, e),
    };
    let roots = w.peek(k.roots).unwrap_or_default();
    let text = k.name_text.borrow().clone();
    match destination(&roots, &row.place, &text) {
        Some(to) if place::within(&to, &row.place) => {
            say(w, k, "An item cannot be moved inside itself")
        }
        Some(to) => run_op(
            w,
            cx,
            FileOp::Move {
                entry: row.place.clone(),
                to,
            },
        ),
        None => say(
            w,
            k,
            "Move needs the destination with the new name: folder/name, or /Folder name/folder/name for another folder of the explorer",
        ),
    }
}

/// "Delete…" (FE25): the first press asks, the second moves the entry into `.lince-trash`.
fn delete(w: &mut World, cx: &Cx) {
    let k = &cx.k;
    let row = match changeable(w, cx) {
        Ok(r) => r,
        Err(e) => return say(w, k, e),
    };
    if w.peek(k.confirm).flatten().as_ref() == Some(&row.place) {
        return run_op(
            w,
            cx,
            FileOp::Trash {
                entry: row.place.clone(),
            },
        );
    }
    if k.busy.get().is_some() {
        return say(w, k, "Wait for the current file operation");
    }
    let roots = w.peek(k.roots).unwrap_or_default();
    let what = shown(&roots, &row.place);
    w.set(k.confirm, Some(row.place.clone()));
    say(
        w,
        k,
        format!(
            "Delete {what}{}? Press Delete… again to move it into .lince-trash. Undo delete restores it.",
            if row.directory {
                " and its contents"
            } else {
                ""
            }
        ),
    );
}

fn undo_delete(w: &mut World, cx: &Cx) {
    let ticket = cx.k.trash.borrow().clone();
    match ticket {
        Some(ticket) => run_op(w, cx, FileOp::Restore { ticket }),
        None => say(w, &cx.k, "There is no deletion to undo in this Explorer"),
    }
}

/// "Search" (FE40): the entries under the roots whose path contains the text; an empty text
/// brings the tree back.
fn search(w: &mut World, cx: &Cx) {
    let k = cx.k.clone();
    reset(w, &k);
    let query = k.query_text.borrow().trim().to_string();
    if query.is_empty() {
        return;
    }
    let roots = w.peek(k.roots).unwrap_or_default();
    if roots.is_empty() {
        return say(w, &k, CHOOSE_ROOTS);
    }
    let sources: Vec<Arc<str>> = roots.iter().map(|r| r.source.clone()).collect();
    let id = w.run(
        Some(k.item),
        None,
        &FilesRun::Search {
            roots: sources.clone(),
            query: query.into(),
            ignored: w.peek(k.ignored).unwrap_or(false),
        }
        .spec(),
    );
    k.searching.set(Some(id));
    say(w, &k, "Searching…");
    w.on_run_end(id, move |w, state| {
        if k.searching.get() != Some(id) || !w.rt_ref().signal_alive(k.status.id) {
            return;
        }
        k.searching.set(None);
        match state {
            RunState::Done(reply) => {
                let found = reply
                    .as_ref()
                    .and_then(|r| r.get::<Found>())
                    .cloned()
                    .unwrap_or_default();
                let rows: Vec<Row> = found
                    .entries
                    .iter()
                    .filter_map(|e| {
                        let root = sources.get(e.root as usize)?;
                        Some(Row {
                            place: place::join(root, &e.path),
                            name: e.path.clone(),
                            directory: e.directory,
                            link: e.link,
                            depth: 0,
                            root: false,
                            size: 0,
                            modified_ms: 0,
                        })
                    })
                    .collect();
                say(
                    w,
                    &k,
                    format!(
                        "{} paths{}",
                        rows.len(),
                        if found.truncated {
                            " · results limited; narrow the search"
                        } else {
                            ""
                        }
                    ),
                );
                w.set(k.selected, None);
                w.set(k.found, Some(Rc::new(rows)));
            }
            RunState::Failed(why) => say(w, &k, why.clone()),
            _ => {}
        }
        w.forget_run(id);
    });
}

fn refresh(w: &mut World, k: &Kept) {
    reset(w, k);
    let ignored = w.peek(k.ignored).unwrap_or(false);
    say(
        w,
        k,
        if ignored {
            "Showing ignored paths"
        } else {
            "Respecting .gitignore"
        },
    );
}

/// "Up" (FE9): the folder above the one shown, or above the selection; above a root, the roots.
fn up(w: &mut World, cx: &Cx) {
    let from = w
        .peek(cx.k.directory)
        .flatten()
        .or_else(|| w.peek(cx.k.selected).flatten());
    if let Some(from) = from {
        enter(w, &cx.k, place::parent_of(&from).map(Arc::from), true);
    }
}

fn back(w: &mut World, k: &Kept) {
    let previous = k.history.borrow_mut().pop();
    if let Some(previous) = previous {
        enter(w, k, previous, false);
    }
}

/// Listings (FE30): every open folder not read yet, or to read again, is read, four at a time;
/// what a listing has so far shows at once, and its end replaces it.
fn follow_listings(w: &mut World, cx: &Cx) {
    let k = cx.k.clone();
    w.effect(move |w| {
        let (_, _) = (w.get(k.rev), w.get(k.listing_rev));
        let (expanded, ignored) = (w.get(k.expanded), w.get(k.ignored));
        if w.get(k.found).is_some() {
            return;
        }
        let wanted: Vec<Arc<str>> = {
            let (cache, stale, listing) = (k.cache.borrow(), k.stale.borrow(), k.listing.borrow());
            expanded
                .iter()
                .filter(|d| {
                    (!cache.contains_key(*d) || stale.contains(*d)) && !listing.contains_key(*d)
                })
                .take(LISTINGS.saturating_sub(listing.len()))
                .cloned()
                .collect()
        };
        if wanted.is_empty() {
            return;
        }
        w.untrack(|w| {
            for dir in wanted {
                let id = w.run(
                    Some(k.item),
                    None,
                    &FilesRun::List {
                        dir: dir.clone(),
                        ignored,
                    }
                    .spec(),
                );
                k.listing.borrow_mut().insert(dir, id);
            }
            bump(w, k.listing_rev);
        });
    });
    let k = cx.k.clone();
    w.effect(move |w| {
        let _ = w.get(k.listing_rev);
        let running: Vec<(Arc<str>, MutationId)> = k
            .listing
            .borrow()
            .iter()
            .map(|(d, id)| (d.clone(), *id))
            .collect();
        let (mut changed, mut ended) = (false, false);
        for (dir, id) in running {
            match w.run_state(id) {
                Some(RunState::Running(p)) | Some(RunState::Stopping(p)) => {
                    if let Some(partial) = p.partial.filter(|r| r.get::<Listing>().is_some()) {
                        let mut cache = k.cache.borrow_mut();
                        if cache.get(&dir) != Some(&partial) {
                            cache.insert(dir, partial);
                            changed = true;
                        }
                    }
                }
                Some(RunState::Done(reply)) => {
                    let reply = reply
                        .filter(|r| r.get::<Listing>().is_some())
                        .unwrap_or_else(|| Reply::new(Listing::default()));
                    let truncated = reply.get::<Listing>().is_some_and(|l| l.truncated);
                    k.cache.borrow_mut().insert(dir.clone(), reply);
                    k.stale.borrow_mut().remove(&dir);
                    k.listing.borrow_mut().remove(&dir);
                    w.untrack(|w| {
                        w.forget_run(id);
                        if truncated {
                            say(
                                w,
                                &k,
                                "Directory limited to 20,000 entries; use path search",
                            );
                        } else if w.peek(k.status).is_some_and(|s| &*s == OPENING) {
                            say(w, &k, look::tr(look::Tr::Ready));
                        }
                    });
                    (changed, ended) = (true, true);
                }
                Some(RunState::Failed(why)) => {
                    k.cache.borrow_mut().remove(&dir);
                    k.stale.borrow_mut().remove(&dir);
                    k.listing.borrow_mut().remove(&dir);
                    w.untrack(|w| {
                        w.forget_run(id);
                        let expanded: BTreeSet<Arc<str>> = w
                            .peek(k.expanded)
                            .map(|e| e.iter().filter(|p| **p != dir).cloned().collect())
                            .unwrap_or_default();
                        w.set(k.expanded, Rc::new(expanded));
                        let again = if place::rel_of(&dir).is_empty() {
                            " Remove the folder and add it again."
                        } else {
                            ""
                        };
                        say(w, &k, format!("{why}.{again}"));
                    });
                    (changed, ended) = (true, true);
                }
                Some(RunState::Stopped(_)) | None => {
                    k.listing.borrow_mut().remove(&dir);
                    ended = true;
                }
            }
        }
        w.untrack(|w| {
            if changed {
                bump(w, k.rev);
            }
            if ended {
                bump(w, k.listing_rev);
            }
        });
    });
}

/// The watch (FE50): the roots and the open folders are watched while the explorer shows; a
/// folder that changed on disk is read again in place.
fn follow_watch(w: &mut World, cx: &Cx) {
    let k = cx.k.clone();
    w.effect(move |w| {
        let (roots, expanded) = (w.get(k.roots), w.get(k.expanded));
        let dirs: BTreeSet<Arc<str>> = roots
            .iter()
            .map(|r| r.source.clone())
            .chain(expanded.iter().cloned())
            .collect();
        w.untrack(|w| {
            if let Some(old) = k.watch.take() {
                w.forget_run(old);
            }
            if !dirs.is_empty() {
                k.watch.set(Some(
                    w.run(
                        Some(k.item),
                        None,
                        &FilesRun::Watch {
                            dirs: dirs.into_iter().collect(),
                        }
                        .spec(),
                    ),
                ));
            }
            bump(w, k.watch_rev);
        });
    });
    let k = cx.k.clone();
    w.effect(move |w| {
        let _ = w.get(k.watch_rev);
        let Some(state) = k.watch.get().and_then(|id| w.run_state(id)) else {
            return;
        };
        if let RunState::Failed(why) = &state {
            let why = why.clone();
            return w.untrack(|w| {
                say(
                    w,
                    &k,
                    format!("File watching unavailable: {why}. Use Refresh."),
                )
            });
        }
        let Some(changes) = mailbox::<Change>(&state)
            .map(|m| m.take())
            .filter(|c| !c.is_empty())
        else {
            return;
        };
        let mut said = None;
        {
            let cache = k.cache.borrow();
            let mut stale = k.stale.borrow_mut();
            for c in changes {
                match c {
                    Change::Folder(dir) if cache.contains_key(&dir) => {
                        stale.insert(dir);
                    }
                    Change::Folder(_) => {}
                    Change::Rescan => stale.extend(cache.keys().cloned()),
                    Change::Unavailable(why) => {
                        said = Some(format!("Some paths cannot be watched: {why}. Use Refresh."))
                    }
                }
            }
        }
        w.untrack(|w| {
            if let Some(said) = said {
                say(w, &k, said);
            }
            bump(w, k.rev);
        });
    });
}

/// The builder of a file explorer item.
pub fn explorer(store: Rc<Store>, def: ExplorerDef) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let col = look::castle_frame(w, root, "File Explorer Castle");
        look::block_input(w, col);
        body(w, &store, item, col, &def);
    })
}

/// A File Explorer inside another Castle, item `item` (the old IDE's embedded explorer): the
/// explorer's controls, location, status and list without its title, in a column `width` wide
/// and as high as `parent`; a file opened in it goes to `on_open`. Its folders are granted to
/// `item` and kept with `store` under it.
pub fn embedded(
    store: &Rc<Store>,
    w: &mut World,
    item: ItemId,
    parent: NodeIdx,
    def: &ExplorerDef,
    width: f32,
    on_open: OpenHook,
) -> NodeIdx {
    let col = w.node(
        parent,
        NodeKind::Box,
        look::column_layout()
            .w(Sizing::Fixed(width))
            .h(Sizing::Fill(1.0))
            .gap(look::CASTLE_GAP)
            .clip(),
        Visual::NONE,
    );
    let k = store.kept(w, item, def);
    *k.on_open.borrow_mut() = Some(on_open);
    k.width.set(Some(width));
    body(w, store, item, col, def);
    col
}

impl Store {
    /// The folders of explorer `item`, once it was built: an embedding Castle follows them.
    pub fn roots(&self, w: &World, item: ItemId) -> Option<Signal<Rc<Vec<Root>>>> {
        self.kept.get(w, item).map(|k| k.roots)
    }

    /// The embedded explorer of `item`, the column [`embedded`] returned, is `width` wide now
    /// (the IDE's divider dragged).
    pub fn set_width(&self, w: &mut World, item: ItemId, col: NodeIdx, width: f32) {
        if let Some(k) = self.kept.get(w, item) {
            k.width.set(Some(width));
        }
        w.set_layout(
            col,
            look::column_layout()
                .w(Sizing::Fixed(width))
                .h(Sizing::Fill(1.0))
                .gap(look::CASTLE_GAP)
                .clip(),
        );
    }
}

fn body(w: &mut World, store: &Rc<Store>, item: ItemId, col: NodeIdx, def: &ExplorerDef) {
    {
        let k = store.kept(w, item, def);
        {
            let cache = k.cache.borrow();
            k.stale.borrow_mut().extend(cache.keys().cloned());
        }
        let k1 = k.clone();
        let rows = w.memo(move |w| build_rows(w, &k1));
        let k2 = k.clone();
        let sel = w.memo(move |w| {
            let s = w.get(k2.selected)?;
            w.read(rows)
                .iter()
                .position(|r| r.place == s)
                .map(|i| i as u32)
        });
        let cx = Cx {
            k: k.clone(),
            rows,
            sel,
        };
        follow_listings(w, &cx);
        follow_watch(w, &cx);
        toolbar(w, col, &cx);
        let k3 = k.clone();
        look::value_label(
            w,
            col,
            LayoutStyle::default().w(Sizing::Fill(1.0)).clip(),
            SMALL,
            INK,
            "Location",
            move |w| {
                let roots = w.get(k3.roots);
                match w.get(k3.directory) {
                    Some(dir) => cut(&shown(&roots, &dir), 96).into(),
                    None => "Selected roots".into(),
                }
            },
        );
        let panel = look::stack(w, col);
        let c = cx.clone();
        w.effect(move |w| {
            if !w.get(c.k.files_open) {
                return;
            }
            let c = c.clone();
            w.untrack(|w| files_panel(w, panel, &c));
        });
        search_row(w, col, &cx);
        let k4 = k.clone();
        let status = w.bound_label(
            col,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(SMALL, INK),
            move |w| w.get(k4.status),
        );
        w.semantics(
            status,
            Semantics {
                role: Role::Label,
                name: Some("Explorer status".into()),
                live: Some(Live::Polite),
                ..Default::default()
            },
        );
        list_host(w, col, &cx);
        let k5 = k.clone();
        w.on_cleanup(move |w| {
            if let Some(id) = k5.watch.take() {
                w.forget_run(id);
            }
            stop_search(w, &k5);
            let running: Vec<MutationId> =
                k5.listing.borrow_mut().drain().map(|(_, id)| id).collect();
            for id in running {
                w.forget_run(id);
            }
            k5.list.set(NIL);
        });
    }
}

/// The first row of buttons (FE2–FE9).
fn toolbar(w: &mut World, col: NodeIdx, cx: &Cx) {
    let row = look::wrap_row(w, col);
    let c = cx.clone();
    look::button(w, row, look::tr(look::Tr::NewFile), move |w| {
        new_entry(w, &c, false)
    });
    let k = cx.k.clone();
    look::button(w, row, look::tr(look::Tr::Choose), move |w| {
        if w.peek(k.roots).is_some_and(|r| r.len() >= MAX_ROOTS) {
            return say(w, &k, TOO_MANY);
        }
        w.pick_file(k.item, FileMode::ReadWrite, FileScope::Folder, true);
    });
    let k = cx.k.clone();
    look::button(w, row, look::tr(look::Tr::Refresh), move |w| refresh(w, &k));
    let k = cx.k.clone();
    look::button(w, row, look::tr(look::Tr::Back), move |w| back(w, &k));
    let c = cx.clone();
    look::button(w, row, look::tr(look::Tr::Up), move |w| up(w, &c));
    let c = cx.clone();
    look::button(w, row, "Open folder", move |w| match selected_row(w, &c) {
        Some(r) if r.directory => enter(w, &c.k, Some(r.place), true),
        _ => say(w, &c.k, "Select a folder first"),
    });
    let k = cx.k.clone();
    look::button(w, row, "Files…", move |w| {
        let open = w.peek(k.files_open).unwrap_or(false);
        w.set(k.files_open, !open);
    });
}

/// The "Files…" panel (FE20–FE26): the selection, the name field and the changes of files.
fn files_panel(w: &mut World, panel: NodeIdx, cx: &Cx) {
    let c = cx.clone();
    look::value_label(
        w,
        panel,
        LayoutStyle::default().w(Sizing::Fill(1.0)).clip(),
        SMALL,
        INK,
        "Selected entry",
        move |w| {
            let roots = w.get(c.k.roots);
            match w.get(c.k.selected) {
                Some(p) => cut(&shown(&roots, &p), 96).into(),
                None => "Select a file or folder".into(),
            }
        },
    );
    look::label(w, panel, SMALL, INK, "New name or destination: folder/name");
    let initial = cx.k.name_text.borrow().clone();
    let field = look::input(
        w,
        panel,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        "New name or destination",
        &initial,
        MAX_NAME_CHARS,
    );
    let k = cx.k.clone();
    w.effect(move |w| {
        let t: Arc<str> = w.field_value(field).map(|(t, _)| t).unwrap_or_default();
        *k.name_text.borrow_mut() = t;
    });
    let row = look::wrap_row(w, panel);
    let c = cx.clone();
    look::button(w, row, look::tr(look::Tr::NewFolder), move |w| {
        new_entry(w, &c, true)
    });
    let c = cx.clone();
    look::button(w, row, look::tr(look::Tr::Rename), move |w| rename(w, &c));
    let c = cx.clone();
    look::button(w, row, look::tr(look::Tr::Move), move |w| move_to(w, &c));
    let c = cx.clone();
    look::button(w, row, look::tr(look::Tr::DeletePrompt), move |w| {
        delete(w, &c)
    });
    let c = cx.clone();
    look::button(w, row, look::tr(look::Tr::UndoDelete), move |w| {
        undo_delete(w, &c)
    });
}

/// The search field on a line of its own, and below it the view's choices (FE40–FE43).
fn search_row(w: &mut World, col: NodeIdx, cx: &Cx) {
    let initial = cx.k.query_text.borrow().clone();
    let field = look::input(
        w,
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::tr(look::Tr::FindPath),
        &initial,
        MAX_QUERY_CHARS,
    );
    let row = look::wrap_row(w, col);
    let k = cx.k.clone();
    w.effect(move |w| {
        let t: Arc<str> = w.field_value(field).map(|(t, _)| t).unwrap_or_default();
        *k.query_text.borrow_mut() = t;
    });
    let c = cx.clone();
    look::on_submit(w, field, move |w| search(w, &c));
    let c = cx.clone();
    look::button(w, row, look::tr(look::Tr::Search), move |w| search(w, &c));
    let k = cx.k.clone();
    look::button(w, row, look::tr(look::Tr::Tree), move |w| {
        stop_search(w, &k);
        w.set(k.found, None);
        w.set(k.grid, false);
    });
    let k = cx.k.clone();
    look::button(w, row, look::tr(look::Tr::Grid), move |w| {
        w.set(k.grid, true)
    });
    let k = cx.k.clone();
    look::button(w, row, look::tr(look::Tr::Ignored), move |w| {
        let on = w.peek(k.ignored).unwrap_or(false);
        w.set(k.ignored, !on);
        refresh(w, &k);
    });
    if cx.k.width.get().is_some() {
        let k = cx.k.clone();
        look::button(w, row, look::tr(look::Tr::Extract), move |w| {
            let def = ExplorerDef {
                roots: w.peek(k.roots).map(|r| (*r).clone()).unwrap_or_default(),
                grid: w.peek(k.grid).unwrap_or(false),
                ignored: w.peek(k.ignored).unwrap_or(false),
            };
            let (root, name) = (w.rt.root(), w.rt.event_name(EXTRACT));
            w.emit(root, name, Rc::new(def));
        });
    }
}

/// The list (FE10–FE16): rebuilt when the view or its cells per row change, its length following
/// the rows.
fn list_host(w: &mut World, col: NodeIdx, cx: &Cx) {
    let host = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let k = cx.k.clone();
    let item = k.item;
    let cols = w.memo(move |w| {
        if !w.get(k.grid) {
            return 1u32;
        }
        let width = k.width.get().unwrap_or_else(|| w.item_size(item)[0] - 18.0);
        ((width / CELL[0]).floor().max(1.0) as u32).min(64)
    });
    let cx = cx.clone();
    w.effect(move |w| {
        let (grid, cols) = (w.get(cx.k.grid), w.read(cols));
        let cx = cx.clone();
        w.untrack(|w| build_list(w, host, &cx, grid, cols));
    });
}

fn build_list(w: &mut World, host: NodeIdx, cx: &Cx, grid: bool, cols: u32) {
    let k = cx.k.clone();
    k.cols.set(cols.max(1));
    let per_row = cols.max(1) as usize;
    let n = w.read(cx.rows).len();
    let c = cx.clone();
    let build: lince_content::list::RowBuilder =
        Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
            if grid {
                grid_row(w, list, index, &c, per_row)
            } else {
                tree_row(w, list, index, &c)
            }
        });
    let list = w.list(
        host,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0)),
        Visual::NONE,
        ListDef {
            count: n.div_ceil(per_row) as u32,
            row_h: if grid { CELL[1] } else { ROW_H },
            estimate: None,
        },
        build,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("Files".into()),
            ..Default::default()
        },
    );
    k.list.set(list);
    {
        let h = w.rows.handlers.entry(list).or_default();
        h.focusable = true;
        let c = cx.clone();
        h.key_mods = Some(Rc::new(
            move |w: &mut World, _n: NodeIdx, ks: u32, mods: Mods, repeat: bool| {
                list_key(w, &c, ks, mods, repeat)
            },
        ));
        let c = cx.clone();
        h.text = Some(Rc::new(move |w: &mut World, _n: NodeIdx, t: &str| {
            type_ahead(w, &c, t)
        }));
    }
    let rows = cx.rows;
    w.effect(move |w| {
        let n = w.read(rows).len();
        w.untrack(|w| w.set_list_count(list, n.div_ceil(per_row) as u32));
    });
    let k2 = k.clone();
    w.on_cleanup(move |_w| {
        if k2.list.get() == list {
            k2.list.set(NIL);
        }
    });
}

/// An entry's look: each entry is one of the Castle's buttons (the control border in the accent
/// colour, the control roundness), filled while it is selected.
fn entry_visual(on: bool) -> Visual {
    Visual {
        fill: if on { CHOSEN } else { 0 },
        ..look::button_visual()
    }
}

/// A selected entry's fill: the accent at the old highlight's 35 % opacity (the old explorer
/// drew it as a literal translucent blue).
const CHOSEN: u32 = look::faded(look::ACCENT, 89);

fn paint(w: &mut World, n: NodeIdx, on: bool) {
    w.set_visual(n, entry_visual(on));
}

/// What a press and a click on an entry do (FE13): the press records how many clicks it is; a
/// click selects the entry and acts at once — a file opens, a folder opens or closes in the tree
/// and is entered in the grid and from a search's results. The second click of a double click
/// does nothing more.
fn entry_input(w: &mut World, n: NodeIdx, cx: &Cx, at: impl Fn(&mut World) -> usize + 'static) {
    let k = cx.k.clone();
    w.rows.handlers.entry(n).or_default().press = Some(Rc::new(
        move |_w: &mut World, _n: NodeIdx, _p: [f32; 2], clicks: u8, _m: Mods| k.clicks.set(clicks),
    ));
    let at = Rc::new(at);
    let (c, at2) = (cx.clone(), at.clone());
    w.on_click(
        n,
        Action::Fn(Rc::new(move |w: &mut World, _n: NodeIdx| {
            let i = at2(w);
            let rows = w.untrack(|w| w.read(c.rows));
            let Some(row) = rows.get(i).cloned() else {
                return;
            };
            let list = c.k.list.get();
            if w.rows.is_live(list) {
                w.set_focus(Some(list));
            }
            select(w, &c, i);
            if c.k.clicks.get() < 2 {
                activate(w, &c, &row);
            }
        })),
    );
    let c = cx.clone();
    w.drag_out(
        n,
        Rc::new(move |w: &mut World, _n: NodeIdx| {
            let i = at(w);
            let rows = w.untrack(|w| w.read(c.rows));
            rows.get(i)
                .filter(|r| !r.root)
                .map(|r| DragOffer::file(&r.place))
        }),
        None,
    );
}

/// The tree's indent per level, and the width of a root's "×".
const INDENT: f32 = 14.0;
const REMOVE_W: f32 = 24.0;

/// One row of the tree (FE10): a button holding the indent, then the folder mark, the name and a
/// link's mark; a root's row ends in its own "×" button.
fn tree_row(w: &mut World, list: NodeIdx, index: Signal<u32>, cx: &Cx) -> NodeIdx {
    let row = w.owner_node(
        list,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(ROW_H))
            .align(Align::Start, Align::Centre)
            .pad(4.0)
            .clip(),
        entry_visual(false),
    );
    let indent = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::default().fixed(0.0, 1.0),
        Visual::NONE,
    );
    let name = w.label(
        row,
        LayoutStyle::default().w(Sizing::Fill(1.0)).clip(),
        look::text(BODY, INK),
        "",
    );
    let remove = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::default()
            .fixed(0.0, 0.0)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    let cross = w.label(remove, LayoutStyle::default(), look::text(BODY, INK), "");
    let c = cx.clone();
    let mut shown = true;
    w.effect(move |w| {
        let (rows, i, expanded) = (w.read(c.rows), w.get(index) as usize, w.get(c.k.expanded));
        w.untrack(|w| {
            let Some(r) = rows.get(i) else {
                w.set_text(name, Arc::from(""));
                w.set_text(cross, Arc::from(""));
                w.set_layout(remove, LayoutStyle::default().fixed(0.0, 0.0));
                w.set_visual(remove, Visual::NONE);
                if std::mem::replace(&mut shown, false) {
                    w.set_visual(row, Visual::NONE);
                }
                return w.semantics(
                    row,
                    Semantics {
                        role: Role::ListItem,
                        ..Default::default()
                    },
                );
            };
            if !std::mem::replace(&mut shown, true) {
                let on = w.read(c.sel) == Some(i as u32);
                paint(w, row, on);
            }
            let open = r.directory && expanded.contains(&r.place);
            let mark = if !r.directory {
                ""
            } else if open {
                "▾ "
            } else {
                "▸ "
            };
            w.set_layout(
                indent,
                LayoutStyle::default().fixed(f32::from(r.depth) * INDENT, 1.0),
            );
            w.set_text(
                name,
                format!(
                    "{mark}{}{}",
                    cut(&r.name, 96),
                    if r.link { " ↗" } else { "" }
                )
                .into(),
            );
            w.set_text(cross, Arc::from(if r.root { "×" } else { "" }));
            w.set_layout(
                remove,
                LayoutStyle::default()
                    .fixed(
                        if r.root { REMOVE_W } else { 0.0 },
                        if r.root { ROW_H - 8.0 } else { 0.0 },
                    )
                    .align(Align::Centre, Align::Centre),
            );
            w.set_visual(
                remove,
                if r.root {
                    entry_visual(false)
                } else {
                    Visual::NONE
                },
            );
            w.semantics(
                remove,
                Semantics {
                    role: if r.root { Role::Button } else { Role::Group },
                    name: r
                        .root
                        .then(|| format!("Remove {} from the explorer", r.name).into()),
                    ..Default::default()
                },
            );
            w.semantics(
                row,
                Semantics {
                    role: Role::ListItem,
                    name: Some(r.name.clone()),
                    set: Some((i as u32 + 1, rows.len() as u32)),
                    expanded: r.directory.then_some(open),
                    ..Default::default()
                },
            );
        });
    });
    let c = cx.clone();
    let mut was = false;
    w.effect(move |w| {
        let on = w.read(c.sel) == Some(w.get(index));
        if on != was {
            was = on;
            w.untrack(|w| paint(w, row, on));
        }
    });
    entry_input(w, row, cx, move |w| w.peek(index).unwrap_or(0) as usize);
    let c = cx.clone();
    w.on_click(
        remove,
        Action::Fn(Rc::new(move |w: &mut World, _n: NodeIdx| {
            let i = w.peek(index).unwrap_or(0) as usize;
            let rows = w.untrack(|w| w.read(c.rows));
            if let Some(r) = rows.get(i).filter(|r| r.root) {
                remove_root(w, &c.k, &r.place);
            }
        })),
    );
    row
}

/// One row of the grid (FE11): `cols` cells sharing the row's width, each a button with the mark
/// above the name.
fn grid_row(w: &mut World, list: NodeIdx, index: Signal<u32>, cx: &Cx, cols: usize) -> NodeIdx {
    let row = w.owner_node(
        list,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(CELL[1])),
        Visual::NONE,
    );
    for col in 0..cols {
        let cell = w.node(
            row,
            NodeKind::Box,
            LayoutStyle {
                padding: [6.0, 4.0, 4.0, 4.0],
                ..LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(CELL[1]))
                    .clip()
            },
            entry_visual(false),
        );
        let name = w.label(
            cell,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(BODY, INK),
            "",
        );
        let c = cx.clone();
        let mut shown = true;
        w.effect(move |w| {
            let (rows, i) = (w.read(c.rows), w.get(index) as usize * cols + col);
            w.untrack(|w| match rows.get(i) {
                Some(r) => {
                    if !std::mem::replace(&mut shown, true) {
                        let on = w.read(c.sel) == Some(i as u32);
                        paint(w, cell, on);
                    }
                    w.set_text(
                        name,
                        format!(
                            "{}\n{}{}",
                            if r.directory { "▣" } else { "▤" },
                            cut(&r.name, 96),
                            if r.link { " ↗" } else { "" }
                        )
                        .into(),
                    );
                    w.semantics(
                        cell,
                        Semantics {
                            role: Role::ListItem,
                            name: Some(r.name.clone()),
                            set: Some((i as u32 + 1, rows.len() as u32)),
                            ..Default::default()
                        },
                    );
                }
                None => {
                    if std::mem::replace(&mut shown, false) {
                        w.set_visual(cell, Visual::NONE);
                    }
                    w.set_text(name, Arc::from(""));
                    w.semantics(
                        cell,
                        Semantics {
                            role: Role::Group,
                            ..Default::default()
                        },
                    );
                }
            });
        });
        let c = cx.clone();
        let mut was = false;
        w.effect(move |w| {
            let on = w.read(c.sel) == Some((w.get(index) as usize * cols + col) as u32);
            if on != was {
                was = on;
                w.untrack(|w| paint(w, cell, on));
            }
        });
        entry_input(w, cell, cx, move |w| {
            w.peek(index).unwrap_or(0) as usize * cols + col
        });
    }
    row
}

/// The list's keys (FE14): the arrows, Home, End, Page Up and Page Down move the selection;
/// Left and Right close and open a folder of the tree; Return activates; Alt+Left goes back,
/// Alt+Up up; F5 refreshes.
fn list_key(w: &mut World, cx: &Cx, ks: u32, mods: Mods, repeat: bool) -> bool {
    if mods.has(Mods::CTRL) {
        return false;
    }
    let k = &cx.k;
    if mods.has(Mods::ALT) {
        match ks {
            keysym::LEFT => back(w, k),
            keysym::UP => up(w, cx),
            _ => return false,
        }
        return true;
    }
    if ks == F5 {
        refresh(w, k);
        return true;
    }
    let rows = w.untrack(|w| w.read(cx.rows));
    let Some(last) = rows.len().checked_sub(1) else {
        return false;
    };
    let index = w.untrack(|w| w.read(cx.sel)).map(|i| i as usize);
    let current = index.and_then(|i| rows.get(i));
    let grid = w.peek(k.grid).unwrap_or(false);
    let tree = !grid && w.peek(k.found).flatten().is_none();
    let cols = k.cols.get().max(1) as usize;
    let expanded = w.peek(k.expanded).unwrap_or_default();
    let page = {
        let list = k.list.get();
        let h = if w.rows.is_live(list) {
            w.rows.lbox[list as usize].h
        } else {
            0.0
        };
        (((h / if grid { CELL[1] } else { ROW_H }) as usize)
            .saturating_sub(1)
            .max(1))
            * cols
    };
    let next = match ks {
        keysym::RETURN | KP_ENTER => {
            if let (false, Some(row)) = (repeat, current.cloned()) {
                activate(w, cx, &row);
            }
            return true;
        }
        keysym::RIGHT
            if tree && current.is_some_and(|r| r.directory && !expanded.contains(&r.place)) =>
        {
            if let Some(r) = current {
                toggle(w, k, &r.place);
            }
            return true;
        }
        keysym::LEFT
            if tree && current.is_some_and(|r| r.directory && expanded.contains(&r.place)) =>
        {
            if let Some(r) = current {
                toggle(w, k, &r.place);
            }
            return true;
        }
        keysym::HOME => 0,
        keysym::END => last,
        keysym::UP => index.unwrap_or(0).saturating_sub(cols),
        keysym::DOWN => index.map_or(0, |i| (i + cols).min(last)),
        keysym::PAGE_UP => index.unwrap_or(0).saturating_sub(page),
        keysym::PAGE_DOWN => index.map_or(0, |i| (i + page).min(last)),
        keysym::RIGHT => index.map_or(0, |i| (i + 1).min(last)),
        keysym::LEFT if tree => current
            .and_then(|r| place::parent_of(&r.place))
            .and_then(|p| rows.iter().position(|r| &*r.place == p))
            .unwrap_or(0),
        keysym::LEFT => index.unwrap_or(0).saturating_sub(1),
        _ => return false,
    };
    select(w, cx, next);
    true
}

/// Typed letters select the first entry whose name starts with them, ignoring case (FE16); the
/// letters typed within a second of each other make one prefix.
fn type_ahead(w: &mut World, cx: &Cx, text: &str) -> bool {
    let now = w.now_ns;
    let prefix = {
        let mut t = cx.k.typed.borrow_mut();
        if now.saturating_sub(t.1) > TYPE_AHEAD_NS {
            t.0.clear();
            t.2 = false;
        }
        t.0.extend(text.chars().flat_map(char::to_lowercase));
        t.1 = now;
        if t.2 {
            return true;
        }
        t.0.clone()
    };
    let rows = w.untrack(|w| w.read(cx.rows));
    let found = rows.iter().position(|r| {
        let name = r.name.rsplit('/').next().unwrap_or(&r.name);
        let mut n = name.chars().flat_map(char::to_lowercase);
        prefix.chars().all(|c| n.next() == Some(c))
    });
    match found {
        Some(i) => select(w, cx, i),
        None => cx.k.typed.borrow_mut().2 = true,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "file:0123456789abcdef0123456789abcdef";

    /// A `.ailuros` opened in an explorer an embedding Castle hooked still reaches the project
    /// opener, whatever case its suffix is in; any other file, and a name that only contains the
    /// suffix, goes to the hook as before.
    #[test]
    fn a_project_opened_in_an_embedded_explorer_reaches_the_project_opener() {
        for project in ["Head.ailuros", "HEAD.AILUROS", "a.b.Ailuros"] {
            assert!(!goes_to_hook(project), "{project} goes to the project opener");
        }
        for other in ["main.rs", "notes.txt", "Head.ailuros.txt", "ailuros", "paper.pdf"] {
            assert!(goes_to_hook(other), "{other} goes to the embedding Castle");
        }
    }

    fn entry(name: &str, directory: bool) -> crate::runs::Entry {
        crate::runs::Entry {
            name: name.into(),
            directory,
            link: false,
            size: 3,
            modified_ms: 0,
        }
    }

    #[test]
    fn the_tree_shows_open_folders_entries_below_them() {
        let mut cache: FxHashMap<Arc<str>, Reply> = FxHashMap::default();
        cache.insert(
            ROOT.into(),
            Reply::new(Listing {
                entries: vec![entry("src", true), entry("a.txt", false)],
                truncated: false,
            }),
        );
        cache.insert(
            place::join(ROOT, "src"),
            Reply::new(Listing {
                entries: vec![entry("main.rs", false)],
                truncated: false,
            }),
        );
        let mut expanded: BTreeSet<Arc<str>> = BTreeSet::from([Arc::from(ROOT)]);
        let mut out = Vec::new();
        flatten(&cache, &expanded, ROOT, 1, &mut out);
        assert_eq!(
            out.iter().map(|r| (&*r.name, r.depth)).collect::<Vec<_>>(),
            [("src", 1), ("a.txt", 1)],
            "a closed folder shows alone"
        );
        expanded.insert(place::join(ROOT, "src"));
        out.clear();
        flatten(&cache, &expanded, ROOT, 1, &mut out);
        assert_eq!(
            out.iter().map(|r| (&*r.name, r.depth)).collect::<Vec<_>>(),
            [("src", 1), ("main.rs", 2), ("a.txt", 1)]
        );
        assert_eq!(
            &*out[1].place,
            "file:0123456789abcdef0123456789abcdef/src/main.rs"
        );
    }

    #[test]
    fn a_move_names_a_place_inside_a_root() {
        let roots = [
            Root {
                source: ROOT.into(),
                name: "Projects".into(),
            },
            Root {
                source: "file:ffffffffffffffffffffffffffffffff".into(),
                name: "Notes".into(),
            },
        ];
        let entry = place::join(ROOT, "src/main.rs");
        assert_eq!(
            destination(&roots, &entry, "docs/main.rs").as_deref(),
            Some("file:0123456789abcdef0123456789abcdef/docs/main.rs")
        );
        assert_eq!(
            destination(&roots, &entry, "/Notes/code/main.rs").as_deref(),
            Some("file:ffffffffffffffffffffffffffffffff/code/main.rs")
        );
        assert_eq!(
            destination(&roots, &entry, "/Elsewhere/main.rs"),
            None,
            "a root the explorer does not show"
        );
        assert_eq!(destination(&roots, &entry, "../main.rs"), None);
        assert_eq!(
            destination(&roots, &entry, "/Notes"),
            None,
            "a destination names the entry too"
        );
    }

    #[test]
    fn sizes_dates_and_cuts_read_plainly() {
        assert_eq!(
            (
                size_text(0),
                size_text(1023),
                size_text(1536),
                size_text(5 << 20)
            ),
            (
                "0 B".into(),
                "1023 B".into(),
                "1.5 KiB".into(),
                "5.0 MiB".into()
            )
        );
        assert_eq!(date_text(1_795_824_000_000), "2026-11-28");
        assert_eq!(date_text(951_782_400_000), "2000-02-29");
        assert_eq!(date_text(0), "");
        assert_eq!(
            (cut("abcdef", 4), cut("abc", 4)),
            ("abc…".into(), "abc".into())
        );
        let roots = [Root {
            source: ROOT.into(),
            name: "Projects".into(),
        }];
        assert_eq!(
            shown(&roots, &place::join(ROOT, "src/main.rs")),
            "Projects/src/main.rs"
        );
        assert_eq!(shown(&roots, ROOT), "Projects");
    }
}
