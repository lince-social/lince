//! The interface's file picker (`05u` #40; the Stage's side is stage DS-42, Content's C-93): no
//! component names a path. A component asks Content for a file or a folder
//! (`World::pick_file`); Content calls the opener the workspace components install
//! ([`crate::Workspace::open_picker`]), which declares this element — trusted, built-in code and an
//! ordinary element, built like any component — over the requester's output. It shows who asks and for
//! what ("Code editor wants to read and write a file"), lists folders through the Program's
//! [`Folders`] service on a worker, and lets the user browse and choose by mode and scope. Its
//! confirm button ("Open" to read, "Save" to read and write) and its entries carry the Stage's
//! confirm flag (`Handlers::pick`, published as `hit_flags::PICK` while the session is open); right
//! after the user's confirm — a click on one of them, or Return in the picker — it hands the choice
//! over (`World::file_picked`, honoured by the Stage only within a second of that gesture) and
//! closes; Cancel or Escape closes it without a choice (`World::file_picker_closed`, which tells the
//! requester it was cancelled). The Program mints the grant; the requester receives an opaque
//! handle and never the path.
//!
//! A large folder costs what shows: the entries are a virtual list (only the rows in view exist),
//! listed and sorted on a worker, never on the Content thread; moving the selection restyles two
//! rows. At rest the picker runs nothing. While it is open the Stage keeps it above everything but
//! the call UI, so popups and tooltips (lower layers) would hide under it: it opens none.

use crate::edit::cut;
use crate::model::{Model, Op};
use lince_content::files::PickerAsk;
use lince_content::jobs::JobId;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Action, NIL, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, Dir, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::vocab::{FileMode, FileScope, ItemId, Mods};
use lince_content::world::World;
use lince_controls::look::{self, BODY, BORDER, INK, MUTED, SELECTED, SMALL, SURFACE};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// The element's stored title.
pub const TITLE: &str = "File picker";
/// The card's largest size; on a smaller output it takes 95 % of the width and 90 % of the height.
pub const CARD: [f32; 2] = [720.0, 560.0];
/// An entry's row.
pub const ROW_H: f32 = 28.0;
/// The size the element is declared with before the Stage fills the output with it.
pub const NATURAL: [f32; 2] = [720.0, 560.0];
pub const CANCEL: &str = "Cancel";
/// The button that shows the folder above.
pub const UP: &str = "Parent folder";
/// The entries' list (its accessible name).
pub const LIST: &str = "Folder contents";
/// The line that names the folder shown.
pub const FOLDER: &str = "Folder shown";
/// The line that names what the confirm button would choose (where a name field goes when a new
/// file can be granted).
pub const CHOSEN: &str = "Chosen";
pub const STATUS: &str = "File picker status";
pub const LOADING: &str = "Loading…";
pub const CHOOSE_FILE: &str = "Choose a file first.";
pub const NO_FOLDERS: &str = "Files are not available here.";
/// Type-ahead: letters typed within this long of each other make one prefix.
pub const TYPE_AHEAD_NS: u64 = 1_000_000_000;

/// The Program's folder listing for the picker (trusted, read-only: names and kinds, never
/// contents). Called on a worker thread.
pub trait Folders: Send + Sync {
    /// Where the picker can start: home first, then the user's folders, the file system's root and
    /// mounted volumes.
    fn places(&self) -> Vec<Place>;
    /// The entries of folder `dir`, in any order; `Err` holds the message the picker shows.
    fn list(&self, dir: &Path) -> Result<Vec<Entry>, String>;
}

/// A place the picker offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub name: Arc<str>,
    pub path: PathBuf,
}

/// An entry of a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: Arc<str>,
    /// A folder (a link to one counts).
    pub folder: bool,
    /// Bytes, for a file.
    pub size: u64,
    /// When it last changed, in Unix seconds; 0 when unknown.
    pub modified: i64,
}

/// "Code editor wants to read and write a file" (`05u` #40: who asks and for what).
pub fn heading(name: &str, mode: FileMode, scope: FileScope) -> String {
    let verb = match mode {
        FileMode::Read => "read",
        FileMode::ReadWrite => "read and write",
        FileMode::Create => "create",
    };
    let what = match scope {
        FileScope::File => "a file",
        FileScope::Folder => "a folder",
    };
    format!("{name} wants to {verb} {what}")
}

/// What the grant gives, under the heading.
pub fn explanation(name: &str, scope: FileScope) -> String {
    match scope {
        FileScope::File => format!("Only the file you choose here is shared with {name}."),
        FileScope::Folder => format!(
            "This shares the folder and its contents with {name}. If commands are enabled, they can also affect files elsewhere."
        ),
    }
}

/// The confirm button: "Open" to read, "Save" to read and write.
pub fn confirm_caption(mode: FileMode) -> &'static str {
    match mode {
        FileMode::Read => look::tr(look::Tr::Open),
        FileMode::ReadWrite | FileMode::Create => look::tr(look::Tr::Save),
    }
}

/// A file's size as the list shows it (decimal units: 1 KB is 1,000 bytes).
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64 / 1000.0;
    let mut u = 0;
    while v >= 999.5 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if v < 9.95 {
        format!("{v:.1} {}", UNITS[u])
    } else {
        format!("{v:.0} {}", UNITS[u])
    }
}

/// A modification time (seconds since 1970) as the list shows it: its local date, at `offset_s`
/// seconds east of UTC (`World::local_offset_s`).
pub fn date_text(secs: i64, offset_s: i32) -> String {
    if secs <= 0 {
        return String::new();
    }
    let (y, m, d) = lince_controls::schedule::civil_from_days(
        secs.saturating_add(i64::from(offset_s)).div_euclid(86_400),
    );
    format!("{y:04}-{m:02}-{d:02}")
}

/// Natural order, ignoring case: "file2" before "file10".
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let run = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        s.push(c);
                        it.next();
                    }
                    s
                };
                let (s, t) = (run(&mut x), run(&mut y));
                let (s1, t1) = (s.trim_start_matches('0'), t.trim_start_matches('0'));
                match s1.len().cmp(&t1.len()).then_with(|| s1.cmp(t1)) {
                    Ordering::Equal => {}
                    o => return o,
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// Sorts a folder's entries as the list shows them: folders first, then natural order.
pub fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        b.folder
            .cmp(&a.folder)
            .then_with(|| natural_cmp(&a.name, &b.name))
    });
}

/// A folder's entries as listed, and which of them show.
#[derive(Default)]
struct Listing {
    entries: Vec<Entry>,
    /// Indices into `entries` of the rows that show, in order.
    shown: Vec<u32>,
    /// Why the folder could not be listed.
    error: Option<String>,
}

/// What a listing job brings back.
struct Listed {
    dir: PathBuf,
    entries: Result<Vec<Entry>, String>,
    /// The places, with the first listing.
    places: Option<Vec<Place>>,
    /// The entry to choose when the job itself found which (a typed file's name).
    choose: Option<Arc<str>>,
}

/// The typed location's accessible name (a folder to show, or a file to choose).
pub const LOCATION: &str = "Location";
/// The new file's name, when the picker is asked for a file to create (`FileMode::Create`).
pub const NAME: &str = "Name";
/// The status when the name is not one a new file can take.
pub const NAME_NEEDED: &str = "Type a name for the new file: one name, without / or . alone";
/// The status when a file of that name is already in the folder.
pub const NAME_TAKEN: &str = "A file with this name is already here";

/// Whether `name` can be a new file's own name: not empty, not `.` or `..`, no `/` and no NUL,
/// at most 255 bytes (what the Backend's create-only grant takes, Content's C-121).
pub fn new_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\0']) && name.len() <= 255
}

/// The key Content gave the components' picker opener (`World::set_file_picker`, C-102): a picker hands
/// over a choice only with it (`World::file_picked_with`).
pub type Key = Rc<RefCell<Option<lince_content::files::PickerKey>>>;

/// One open picker's state, kept apart from its rows.
pub struct PickerState {
    pub item: Cell<ItemId>,
    pub ask: PickerAsk,
    pub folders: Option<Arc<dyn Folders>>,
    /// The components' model: where each requester last chose ([`Model::last_folders`]).
    model: Rc<Model>,
    key: Key,
    /// The folder shown.
    pub dir: Signal<Option<PathBuf>>,
    /// The current folder has been listed successfully and can accept a confirmation.
    listing_ready: Signal<bool>,
    listing: RefCell<Listing>,
    /// The new file's name field (`FileMode::Create`).
    pub name_field: Cell<Option<NodeIdx>>,
    /// Bumped with each listing or filter: the rows that show read their entry again.
    pub generation: Signal<u64>,
    /// How many entries show.
    pub count: Signal<u32>,
    /// The entry chosen in the list (a position among those that show).
    pub selected: Signal<Option<u32>>,
    pub places: Signal<Vec<Place>>,
    /// Entries whose names start with a dot show.
    pub hidden: Signal<bool>,
    pub status: Signal<Arc<str>>,
    job: Cell<Option<JobId>>,
    list: Cell<NodeIdx>,
    /// The click count of the newest press on an entry (a double click opens it).
    clicks: Cell<u8>,
    /// The type-ahead prefix, when its last letter came, and whether it matched nothing.
    typed: RefCell<(String, u64, bool)>,
    closed: Cell<bool>,
}

impl PickerState {
    pub fn new(
        w: &mut World,
        ask: PickerAsk,
        folders: Option<Arc<dyn Folders>>,
        model: Rc<Model>,
        key: Key,
    ) -> PickerState {
        PickerState {
            item: Cell::new(0),
            ask,
            folders,
            model,
            key,
            dir: w.signal(None),
            listing_ready: w.signal(false),
            listing: RefCell::new(Listing::default()),
            name_field: Cell::new(None),
            generation: w.signal(0),
            count: w.signal(0),
            selected: w.signal(None),
            places: w.signal(Vec::new()),
            hidden: w.signal(false),
            status: w.signal(Arc::from("")),
            job: Cell::new(None),
            list: Cell::new(NIL),
            clicks: Cell::new(1),
            typed: RefCell::new((String::new(), 0, false)),
            closed: Cell::new(false),
        }
    }

    /// The next typed letter starts a new prefix (a new listing does this too).
    pub fn restart_type_ahead(&self) {
        let mut t = self.typed.borrow_mut();
        t.0.clear();
        t.2 = false;
    }

    /// The entry at position `i` among those that show.
    pub fn entry(&self, i: u32) -> Option<Entry> {
        let l = self.listing.borrow();
        l.shown
            .get(i as usize)
            .and_then(|&k| l.entries.get(k as usize))
            .cloned()
    }

    fn position_of(&self, name: &str) -> Option<u32> {
        let l = self.listing.borrow();
        l.shown
            .iter()
            .position(|&k| &*l.entries[k as usize].name == name)
            .map(|p| p as u32)
    }

    /// The path of the entry at position `i`.
    pub fn path_of(&self, w: &World, i: u32) -> Option<PathBuf> {
        let dir = w.peek(self.dir).flatten()?;
        self.entry(i).map(|e| dir.join(&*e.name))
    }

    /// What the confirm button would choose now: the chosen file (File scope); the chosen folder,
    /// else the folder shown (Folder scope).
    pub fn choice(&self, w: &World) -> Option<PathBuf> {
        let sel = w.peek(self.selected).flatten();
        match self.ask.scope {
            FileScope::File => sel.and_then(|i| {
                self.entry(i)
                    .filter(|e| !e.folder)
                    .and_then(|_| self.path_of(w, i))
            }),
            FileScope::Folder => sel
                .and_then(|i| self.path_of(w, i))
                .or_else(|| w.peek(self.dir).flatten()),
        }
    }
}

thread_local! {
    /// Closed pickers' ids, with the turn time they closed at (the Stage never recycles a
    /// placement's row: the next picker takes a closed one's id, not in the turn that closed it).
    static FREE: RefCell<Vec<(ItemId, u64)>> = const { RefCell::new(Vec::new()) };
}

/// An id for a new picker: a closed picker's, else a fresh one from the Stage's blocks.
pub fn take_id(w: &mut World) -> ItemId {
    let now = w.now_ns;
    let reused = FREE.with(|f| {
        let mut f = f.borrow_mut();
        let i = f.iter().position(|&(_, t)| t != now)?;
        Some(f.swap_remove(i).0)
    });
    reused
        .or_else(|| w.alloc_item())
        .unwrap_or_else(lince_controls::screen::next_item)
}

/// Starts the first listing: the places, and the folder this requester last chose in, else the
/// first place.
pub fn start(w: &mut World, st: &Rc<PickerState>) {
    let Some(folders) = st.folders.clone() else {
        w.set(st.status, Arc::from(NO_FOLDERS));
        return;
    };
    let last = w.untrack(|w| w.with(st.model.last_folders, |l| l.get(&st.ask.name).cloned()));
    let only_folders = st.ask.scope == FileScope::Folder;
    run(w, st, None, move || {
        let places = folders.places();
        let mut tried = last
            .into_iter()
            .chain(places.first().map(|p| p.path.clone()))
            .chain(std::iter::once(PathBuf::from("/")))
            .collect::<Vec<_>>();
        tried.dedup();
        let mut out = None;
        for dir in tried {
            let entries = list_sorted(&*folders, &dir, only_folders);
            let ok = entries.is_ok();
            out = Some(Listed {
                dir,
                entries,
                places: None,
                choose: None,
            });
            if ok {
                break;
            }
        }
        let mut l = out.unwrap_or(Listed {
            dir: PathBuf::from("/"),
            entries: Err(NO_FOLDERS.into()),
            places: None,
            choose: None,
        });
        l.places = Some(places);
        l
    });
}

/// Lists `dir` on a worker and shows it; `select` names the entry to choose when it arrives (the
/// folder just left, going up).
pub fn go(w: &mut World, st: &Rc<PickerState>, dir: PathBuf, select: Option<Arc<str>>) {
    let Some(folders) = st.folders.clone() else {
        return;
    };
    let only_folders = st.ask.scope == FileScope::Folder;
    run(w, st, select, move || {
        let entries = list_sorted(&*folders, &dir, only_folders);
        Listed {
            dir,
            entries,
            places: None,
            choose: None,
        }
    });
}

/// A location the user typed (the Location field's Enter): a folder is shown; a file is chosen in
/// the folder that holds it; `~` stands for the first place (home) and a relative path starts at
/// the folder shown. Listed on a worker like any folder: when the path does not list, the folder
/// above it is listed and its last part chosen, if it is there; otherwise the path's own error
/// shows.
pub fn go_typed(w: &mut World, st: &Rc<PickerState>, text: &str) {
    let t = text.trim();
    let Some(folders) = st.folders.clone().filter(|_| !t.is_empty()) else {
        return;
    };
    let home = w.with(st.places, |p| p.first().map(|p| p.path.clone()));
    let path = match (t.strip_prefix('~'), home) {
        (Some(rest), Some(h)) if rest.is_empty() || rest.starts_with('/') => {
            h.join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(t),
    };
    let path = match w.peek(st.dir).flatten() {
        Some(d) if path.is_relative() => d.join(path),
        _ => path,
    };
    let only_folders = st.ask.scope == FileScope::Folder;
    run(w, st, None, move || {
        match list_sorted(&*folders, &path, only_folders) {
            Ok(entries) => Listed {
                dir: path,
                entries: Ok(entries),
                places: None,
                choose: None,
            },
            Err(e) => {
                let name: Option<Arc<str>> = path
                    .file_name()
                    .map(|n| Arc::from(n.to_string_lossy().as_ref()));
                let above = path
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(Path::to_path_buf);
                match (above, name) {
                    (Some(dir), Some(name)) => match list_sorted(&*folders, &dir, only_folders) {
                        Ok(v) if v.iter().any(|x| x.name == name) => Listed {
                            dir,
                            entries: Ok(v),
                            places: None,
                            choose: Some(name),
                        },
                        _ => Listed {
                            dir: path,
                            entries: Err(e),
                            places: None,
                            choose: None,
                        },
                    },
                    _ => Listed {
                        dir: path,
                        entries: Err(e),
                        places: None,
                        choose: None,
                    },
                }
            }
        }
    });
}

fn list_sorted(
    folders: &dyn Folders,
    dir: &Path,
    only_folders: bool,
) -> Result<Vec<Entry>, String> {
    let mut v = folders.list(dir)?;
    if only_folders {
        v.retain(|e| e.folder);
    }
    sort(&mut v);
    Ok(v)
}

/// Runs a listing job, replacing the one in flight.
fn run(
    w: &mut World,
    st: &Rc<PickerState>,
    select: Option<Arc<str>>,
    work: impl FnOnce() -> Listed + Send + 'static,
) {
    if let Some(j) = st.job.take() {
        w.cancel_job(j);
    }
    w.set(st.listing_ready, false);
    w.set(st.status, Arc::from(look::tr(look::Tr::Loading)));
    let s = st.clone();
    let id = w.job(work, move |w, l: Listed| {
        if s.closed.get() {
            return;
        }
        s.job.set(None);
        let select = select.clone().or_else(|| l.choose.clone());
        shown_listing(w, &s, l, select);
    });
    st.job.set(Some(id));
}

/// A listing arrived: the folder, its entries and the status line.
fn shown_listing(w: &mut World, st: &Rc<PickerState>, l: Listed, select: Option<Arc<str>>) {
    let ready = l.entries.is_ok();
    if let Some(p) = l.places {
        w.set(st.places, p);
    }
    {
        let mut listing = st.listing.borrow_mut();
        match l.entries {
            Ok(v) => {
                listing.entries = v;
                listing.error = None;
            }
            Err(e) => {
                listing.entries = Vec::new();
                listing.error = Some(e);
            }
        }
    }
    w.set(st.dir, Some(l.dir));
    st.restart_type_ahead();
    refilter(w, st, select);
    w.set(st.listing_ready, ready);
}

/// Recomputes which entries show (names starting with a dot only while hidden files show), keeps
/// the chosen entry by name, and rebinds the rows in view.
fn refilter(w: &mut World, st: &Rc<PickerState>, keep: Option<Arc<str>>) {
    let hidden = w.peek(st.hidden).unwrap_or(false);
    let n = {
        let mut l = st.listing.borrow_mut();
        let shown: Vec<u32> = l
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| hidden || !e.name.starts_with('.'))
            .map(|(k, _)| k as u32)
            .collect();
        l.shown = shown;
        l.shown.len() as u32
    };
    let sel = keep.and_then(|name| st.position_of(&name));
    let status: Arc<str> = match &st.listing.borrow().error {
        Some(e) => format!("This folder cannot be opened: {e}").into(),
        None => match n {
            0 => "This folder is empty.".into(),
            1 => "1 item".into(),
            n => format!("{n} items").into(),
        },
    };
    w.set(st.status, status);
    w.set(st.count, n);
    w.set(st.selected, sel);
    let g = w.peek(st.generation).unwrap_or(0);
    w.set(st.generation, g + 1);
    let list = st.list.get();
    if w.rows.is_live(list) {
        w.set_list_count(list, n);
        if let Some(i) = sel {
            w.list_scroll_to(list, i);
        }
    }
}

/// Chooses entry `i` and brings it into view.
fn select(w: &mut World, st: &PickerState, i: Option<u32>) {
    w.set(st.selected, i);
    let list = st.list.get();
    if let Some(i) = i
        && w.rows.is_live(list)
    {
        w.list_scroll_to(list, i);
    }
}

/// Opens entry `i` (a double click, Return): a folder is shown; a file is chosen (File scope).
fn activate(w: &mut World, st: &Rc<PickerState>, i: u32) {
    let Some(e) = st.entry(i) else { return };
    if e.folder {
        if let Some(path) = st.path_of(w, i) {
            go(w, st, path, None);
        }
    } else if st.ask.scope == FileScope::File {
        w.set(st.selected, Some(i));
        choose(w, st);
    }
}

/// Shows the folder above the one shown, with the folder left chosen.
fn up(w: &mut World, st: &Rc<PickerState>) {
    let Some(dir) = w.peek(st.dir).flatten() else {
        return;
    };
    if let Some(parent) = dir.parent() {
        let left = dir
            .file_name()
            .map(|n| Arc::<str>::from(n.to_string_lossy().as_ref()));
        go(w, st, parent.to_path_buf(), left);
    }
}

/// The confirm: hands the Stage what is chosen (right after the user's click or Return, which the
/// Stage saw on the picker) and closes. Nothing chosen yet (File scope): the status says so.
pub fn choose(w: &mut World, st: &Rc<PickerState>) {
    // Return and a second click in the same turn can precede the button's next effect.
    if st.closed.get() || w.peek(st.listing_ready) != Some(true) {
        return;
    }
    if st.ask.mode == FileMode::Create {
        choose_new(w, st);
        return;
    }
    let Some(path) = st.choice(w) else {
        w.set(st.status, Arc::from(CHOOSE_FILE));
        return;
    };
    let folder = match st.ask.scope {
        FileScope::File => path.parent().map(Path::to_path_buf),
        FileScope::Folder => w.peek(st.dir).flatten(),
    };
    if let Some(f) = folder {
        remember(w, &st.model, &st.ask.name, f);
    }
    let item = st.item.get();
    let key = st.key.borrow();
    if let Some(k) = key.as_ref() {
        w.file_picked_with(k, item, vec![path]);
    }
    drop(key);
    close(w, st);
}

/// The confirm of a picker asked for a file to create (`FileMode::Create`): the folder shown and
/// the name typed — a name of its own, not taken in that folder — handed over as one path, for
/// which the Program mints a create-only grant (the file is made by the requester's first save).
fn choose_new(w: &mut World, st: &Rc<PickerState>) {
    let name = st
        .name_field
        .get()
        .map(|n| look::field_text(w, n))
        .unwrap_or_default();
    let name = name.trim();
    let Some(dir) = w.peek(st.dir).flatten() else {
        return;
    };
    if !new_name(name) {
        w.set(st.status, Arc::from(NAME_NEEDED));
        return;
    }
    if st.listing.borrow().entries.iter().any(|e| &*e.name == name) {
        w.set(st.status, Arc::from(NAME_TAKEN));
        return;
    }
    remember(w, &st.model, &st.ask.name, dir.clone());
    let item = st.item.get();
    let key = st.key.borrow();
    if let Some(k) = key.as_ref() {
        w.file_picked_with(k, item, vec![dir.join(name)]);
    }
    drop(key);
    close(w, st);
}

/// Keeps `folder` as the one `requester` last chose in: at once in the model, so this session's
/// next picker opens there, and for the Program to keep across restarts (`Op::FolderChosen`,
/// EL-49). The same folder again changes nothing and asks nothing.
fn remember(w: &mut World, m: &Model, requester: &Arc<str>, folder: PathBuf) {
    if w.untrack(|w| w.with(m.last_folders, |l| l.get(requester) == Some(&folder))) {
        return;
    }
    let mut l = w.peek(m.last_folders).unwrap_or_default();
    l.insert(requester.clone(), folder.clone());
    w.set(m.last_folders, l);
    m.push(Op::FolderChosen {
        requester: requester.clone(),
        folder,
    });
}

/// Closes the picker (done, Cancel, Escape): its session ends — without a choice the requester
/// hears it was cancelled — its rows go, and its id serves the next picker.
pub fn close(w: &mut World, st: &PickerState) {
    if st.closed.replace(true) {
        return;
    }
    if let Some(j) = st.job.take() {
        w.cancel_job(j);
    }
    let item = st.item.get();
    w.file_picker_closed(item);
    w.dismiss(item);
    w.remove_item(item);
    FREE.with(|f| f.borrow_mut().push((item, w.now_ns)));
}

/// The list's keys: Up, Down, Home, End, Page Up and Page Down move the choice; Return opens it;
/// Backspace or Alt+Up shows the folder above; Escape cancels.
fn list_key(w: &mut World, st: &Rc<PickerState>, ks: u32, mods: Mods, repeat: bool) -> bool {
    let n = w.peek(st.count).unwrap_or(0);
    let sel = w.peek(st.selected).flatten();
    let page = {
        let list = st.list.get();
        let h = if w.rows.is_live(list) {
            w.rows.lbox[list as usize].h
        } else {
            0.0
        };
        ((h / ROW_H) as u32).saturating_sub(1).max(1)
    };
    let last = n.saturating_sub(1);
    let to = match ks {
        keysym::UP if mods.has(Mods::ALT) => {
            up(w, st);
            return true;
        }
        keysym::BACKSPACE => {
            up(w, st);
            return true;
        }
        keysym::DOWN => Some(sel.map_or(0, |i| (i + 1).min(last))),
        keysym::UP => Some(sel.map_or(0, |i| i.saturating_sub(1))),
        keysym::HOME => Some(0),
        keysym::END => Some(last),
        keysym::PAGE_DOWN => Some(sel.map_or(0, |i| (i + page).min(last))),
        keysym::PAGE_UP => Some(sel.map_or(0, |i| i.saturating_sub(page))),
        keysym::RETURN | KP_ENTER => {
            if !repeat {
                match sel {
                    Some(i) => activate(w, st, i),
                    None => choose(w, st),
                }
            }
            return true;
        }
        keysym::ESCAPE => {
            close(w, st);
            return true;
        }
        _ => return false,
    };
    if n > 0 {
        select(w, st, to);
    }
    true
}

/// The keypad's Enter.
pub const KP_ENTER: u32 = 0xff8d;

/// Typed letters on the list choose the first entry whose name starts with them, ignoring case (the
/// letters typed within [`TYPE_AHEAD_NS`] of each other make one prefix). One pass over the names
/// that show, allocating nothing; a prefix that matched nothing is not looked for again longer.
fn type_ahead(w: &mut World, st: &PickerState, text: &str) -> bool {
    let now = w.now_ns;
    let prefix = {
        let mut t = st.typed.borrow_mut();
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
    let found = {
        let l = st.listing.borrow();
        l.shown
            .iter()
            .position(|&k| starts_with_folded(&l.entries[k as usize].name, &prefix))
    };
    match found {
        Some(p) => select(w, st, Some(p as u32)),
        None => st.typed.borrow_mut().2 = true,
    }
    true
}

/// Whether `name` starts with `prefix` (already lower case), ignoring case.
fn starts_with_folded(name: &str, prefix: &str) -> bool {
    if name.is_ascii() && prefix.is_ascii() {
        return name.len() >= prefix.len()
            && name.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes());
    }
    let mut n = name.chars().flat_map(char::to_lowercase);
    prefix.chars().all(|c| n.next() == Some(c))
}

/// A button of the picker: a bordered control whose Escape cancels.
fn button(
    w: &mut World,
    parent: NodeIdx,
    l: LayoutStyle,
    s: &str,
    st: &Rc<PickerState>,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = look::boxed_button(w, parent, l, s, f);
    escape_cancels(w, b, st);
    b
}

fn escape_cancels(w: &mut World, n: NodeIdx, st: &Rc<PickerState>) {
    let s = st.clone();
    look::on_key(w, n, move |w, _n, ks, _r| {
        if ks == keysym::ESCAPE {
            close(w, &s);
            return true;
        }
        false
    });
}

/// Paints entry row `row` chosen or not.
fn paint_row(w: &mut World, row: NodeIdx, on: bool) {
    w.set_visual(
        row,
        if on {
            Visual {
                fill: SELECTED,
                radius: 4.0,
                ..Visual::NONE
            }
        } else {
            Visual::NONE
        },
    );
    if let Some(sem) = w.rows.semantics.get_mut(&row) {
        sem.selected = Some(on);
    }
    w.sem_dirty.insert(row);
}

/// The picker's builder: the screen behind dimmed, and a card with who asks and for what, the
/// places, the folder shown, its entries, what is chosen, the status line, Cancel and the confirm.
pub fn picker(st: Rc<PickerState>) -> lince_content::world::Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| build(w, item, root, &st))
}

fn build(w: &mut World, item: ItemId, root: NodeIdx, st: &Rc<PickerState>) {
    st.item.set(item);
    let ask = st.ask.clone();
    w.set_layout(
        root,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .align(Align::Centre, Align::Centre),
    );
    w.set_visual(
        root,
        Visual {
            fill: look::SCRIM,
            ..Visual::NONE
        },
    );
    let card = w.node(
        root,
        NodeKind::Box,
        LayoutStyle {
            max: CARD,
            padding: [16.0; 4],
            ..LayoutStyle::column()
                .w(Sizing::Fill(0.95))
                .h(Sizing::Fill(0.9))
                .gap(8.0)
        },
        look::floating_visual(),
    );
    let window = match ask.scope {
        FileScope::File => "Choose a file",
        FileScope::Folder => "Choose a folder",
    };
    w.semantics(
        card,
        Semantics {
            role: Role::Window,
            name: Some(window.into()),
            modal: true,
            ..Default::default()
        },
    );
    look::block_input(w, card);
    let head = heading(&ask.name, ask.mode, ask.scope);
    let h = w.label(
        card,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(look::SECTION, INK),
        &head,
    );
    w.semantics(
        h,
        Semantics {
            role: Role::Label,
            name: Some(head.as_str().into()),
            ..Default::default()
        },
    );
    look::paragraph(w, card, SMALL, MUTED, &explanation(&ask.name, ask.scope));
    let strip = w.node(
        card,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Grid { cols: 3 },
            ..LayoutStyle::default()
        }
        .w(Sizing::Fill(1.0))
        .gap(4.0),
        Visual::NONE,
    );
    w.semantics(
        strip,
        Semantics {
            role: Role::Group,
            name: Some("Places".into()),
            ..Default::default()
        },
    );
    let s = st.clone();
    w.effect(move |w| {
        let places = w.get(s.places);
        w.untrack(|w| {
            for p in places {
                let (s2, path) = (s.clone(), p.path.clone());
                button(
                    w,
                    strip,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(30.0)),
                    &p.name,
                    &s,
                    move |w| go(w, &s2, path.clone(), None),
                );
            }
        });
    });
    let bar = look::row(w, card, 8.0);
    let s = st.clone();
    button(
        w,
        bar,
        LayoutStyle::row().h(Sizing::Fixed(30.0)).pad(6.0),
        UP,
        st,
        move |w| up(w, &s),
    );
    let s = st.clone();
    look::value_label(
        w,
        bar,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        SMALL,
        INK,
        FOLDER,
        move |w| {
            w.with(s.dir, |d| {
                d.as_ref()
                    .map(|d| cut_left(&d.to_string_lossy(), 72))
                    .unwrap_or_default()
            })
            .into()
        },
    );
    let s = st.clone();
    let s2 = st.clone();
    let hidden = look::toggle(
        w,
        bar,
        move |w| {
            if w.get(s.hidden) {
                "Hidden files: shown".into()
            } else {
                "Hidden files: not shown".into()
            }
        },
        move |w| {
            let on = w.peek(s2.hidden).unwrap_or(false);
            w.set(s2.hidden, !on);
            let keep = w
                .peek(s2.selected)
                .flatten()
                .and_then(|i| s2.entry(i))
                .map(|e| e.name);
            refilter(w, &s2, keep);
        },
    );
    escape_cancels(w, hidden, st);
    let loc = look::input(
        w,
        card,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        LOCATION,
        "",
        4096,
    );
    let s = st.clone();
    look::on_submit(w, loc, move |w| {
        let t = look::field_text(w, loc);
        go_typed(w, &s, &t);
    });
    escape_cancels(w, loc, st);
    if st.ask.mode == FileMode::Create {
        let nf = look::input(
            w,
            card,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::tr(look::Tr::Name),
            "",
            255,
        );
        st.name_field.set(Some(nf));
        let s = st.clone();
        look::on_submit(w, nf, move |w| choose(w, &s));
        escape_cancels(w, nf, st);
    }
    let s = st.clone();
    let build_row: lince_content::list::RowBuilder =
        Rc::new(move |w: &mut World, list: NodeIdx, index: Signal<u32>| {
            entry_row(w, list, index, &s)
        });
    let list = w.list(
        card,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0)),
        Visual {
            fill: SURFACE,
            border: 1.0,
            border_colour: BORDER,
            radius: 4.0,
            shadow: None,
        },
        lince_content::list::ListDef {
            count: 0,
            row_h: ROW_H,
            estimate: None,
        },
        build_row,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some(LIST.into()),
            ..Default::default()
        },
    );
    st.list.set(list);
    follow_selection(w, st);
    {
        let h = w.rows.handlers.entry(list).or_default();
        h.focusable = true;
        let s = st.clone();
        h.key_mods = Some(Rc::new(
            move |w: &mut World, _n: NodeIdx, ks: u32, mods: Mods, repeat: bool| {
                list_key(w, &s, ks, mods, repeat)
            },
        ));
        let s = st.clone();
        h.text = Some(Rc::new(move |w: &mut World, _n: NodeIdx, t: &str| {
            type_ahead(w, &s, t)
        }));
    }
    let n = w.peek(st.count).unwrap_or(0);
    if n > 0 {
        w.set_list_count(list, n);
    }
    let chosen = look::row(w, card, 8.0);
    look::label(w, chosen, SMALL, MUTED, look::tr(look::Tr::Name));
    let s = st.clone();
    look::value_label(
        w,
        chosen,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        BODY,
        INK,
        CHOSEN,
        move |w| {
            w.get(s.generation);
            w.get(s.selected);
            w.get(s.dir);
            w.untrack(|w| s.choice(w))
                .and_then(|p| p.file_name().map(|n| cut(&n.to_string_lossy(), 60)))
                .unwrap_or_default()
                .into()
        },
    );
    let s = st.clone();
    look::status(w, card, STATUS, move |w| w.get(s.status));
    let row = look::row(w, card, 8.0);
    w.node(
        row,
        NodeKind::Box,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let s = st.clone();
    button(
        w,
        row,
        LayoutStyle::row()
            .h(Sizing::Fixed(36.0))
            .min_w(96.0)
            .pad(8.0),
        look::tr(look::Tr::Cancel),
        st,
        move |w| close(w, &s),
    );
    let s = st.clone();
    let confirm = button(
        w,
        row,
        LayoutStyle::row()
            .h(Sizing::Fixed(36.0))
            .min_w(96.0)
            .pad(8.0),
        confirm_caption(ask.mode),
        st,
        move |w| choose(w, &s),
    );
    w.rows.handlers.entry(confirm).or_default().pick = true;
    let s = st.clone();
    w.effect(move |w| {
        // Confirmation also validates a typed name or explains a missing selection.
        let can = w.get(s.listing_ready);
        w.set_visual(
            confirm,
            if can {
                look::control_visual()
            } else {
                look::field_visual()
            },
        );
        if let Some(sem) = w.rows.semantics.get_mut(&confirm) {
            sem.disabled = !can;
        }
        w.sem_dirty.insert(confirm);
    });
    let s = st.clone();
    w.rows.handlers.entry(root).or_default().key = Some(Rc::new(
        move |w: &mut World, _n: NodeIdx, ks: u32, _r: bool| {
            if ks == keysym::ESCAPE {
                close(w, &s);
                return true;
            }
            false
        },
    ));
    w.set_focus(Some(list));
    let s = st.clone();
    w.on_cleanup(move |_w| s.list.set(NIL));
}

/// One entry's row: its name (a folder's ends in "/"), then its size or "Folder", and its date. A
/// press chooses it; a double click opens it.
fn entry_row(w: &mut World, list: NodeIdx, index: Signal<u32>, st: &Rc<PickerState>) -> NodeIdx {
    let row = w.owner_node(
        list,
        NodeKind::Box,
        LayoutStyle {
            padding: [8.0, 0.0, 8.0, 0.0],
            ..LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(ROW_H))
                .align(Align::Start, Align::Centre)
                .gap(12.0)
        },
        Visual::NONE,
    );
    w.semantics(
        row,
        Semantics {
            role: Role::ListItem,
            ..Default::default()
        },
    );
    let name = w.label(
        row,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(BODY, INK),
        "",
    );
    let size = w.label(
        row,
        LayoutStyle::default().min_w(72.0),
        look::text(SMALL, MUTED),
        "",
    );
    let date = w.label(
        row,
        LayoutStyle::default().min_w(84.0),
        look::text(SMALL, MUTED),
        "",
    );
    let s = st.clone();
    w.effect(move |w| {
        w.get(s.generation);
        let i = w.get(index);
        w.untrack(|w| {
            let e = s.entry(i);
            let local = |w: &mut World, secs: i64| {
                date_text(secs, w.local_offset_s(secs.saturating_mul(1000)))
            };
            let (n, sz, d) = match &e {
                Some(e) if e.folder => (
                    format!("{}/", cut(&e.name, 64)),
                    "Folder".to_string(),
                    local(w, e.modified),
                ),
                Some(e) => (cut(&e.name, 64), size_text(e.size), local(w, e.modified)),
                None => (String::new(), String::new(), String::new()),
            };
            w.set_text(name, n.into());
            w.set_text(size, sz.into());
            w.set_text(date, d.into());
            let count = w.peek(s.count).unwrap_or(0);
            let on = w.peek(s.selected).flatten() == Some(i);
            w.semantics(
                row,
                Semantics {
                    role: Role::ListItem,
                    name: e.map(|e| e.name),
                    set: Some((i + 1, count)),
                    selected: Some(on),
                    ..Default::default()
                },
            );
            paint_row(w, row, on);
        });
    });
    let s = st.clone();
    w.rows.handlers.entry(row).or_default().press = Some(Rc::new(
        move |_w: &mut World, _n: NodeIdx, _p: [f32; 2], clicks: u8, _m: Mods| s.clicks.set(clicks),
    ));
    let s = st.clone();
    w.on_click(
        row,
        Action::Fn(Rc::new(move |w: &mut World, _n: NodeIdx| {
            let i = w.peek(index).unwrap_or(0);
            if s.entry(i).is_none() {
                return;
            }
            let list = s.list.get();
            if w.rows.is_live(list) {
                w.set_focus(Some(list));
            }
            if s.clicks.get() >= 2 {
                activate(w, &s, i);
            } else {
                w.set(s.selected, Some(i));
            }
        })),
    );
    w.rows.handlers.entry(row).or_default().pick = true;
    row
}

/// The chosen row is restyled when the choice moves: the old and the new rows only, if they show.
pub fn follow_selection(w: &mut World, st: &Rc<PickerState>) {
    let s = st.clone();
    let mut was: Option<u32> = None;
    w.effect(move |w| {
        let now = w.get(s.selected);
        w.untrack(|w| {
            let list = s.list.get();
            for i in [was, now].into_iter().flatten() {
                let row = w
                    .lists
                    .get(&list)
                    .and_then(|l| l.rows.get(&i))
                    .map(|r| r.root);
                if let Some(row) = row {
                    paint_row(w, row, Some(i) == now);
                }
            }
        });
        was = now;
    });
}

/// `s` cut from the left to `n` characters, with "…" in front.
fn cut_left(s: &str, n: usize) -> String {
    let k = s.chars().count();
    if k <= n {
        return s.to_string();
    }
    let tail: String = s.chars().skip(k - (n - 1)).collect();
    format!("…{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heading_says_who_asks_and_for_what() {
        assert_eq!(
            heading("Code editor", FileMode::ReadWrite, FileScope::File),
            "Code editor wants to read and write a file"
        );
        assert_eq!(
            heading("Pictures", FileMode::Read, FileScope::Folder),
            "Pictures wants to read a folder"
        );
        assert_eq!(
            (
                confirm_caption(FileMode::Read),
                confirm_caption(FileMode::ReadWrite)
            ),
            ("Open", "Save")
        );
    }

    #[test]
    fn entries_sort_folders_first_in_natural_order() {
        let e = |name: &str, folder| Entry {
            name: name.into(),
            folder,
            size: 0,
            modified: 0,
        };
        let mut v = vec![
            e("file10.txt", false),
            e("b", true),
            e("File2.txt", false),
            e("A", true),
            e("file1.txt", false),
        ];
        sort(&mut v);
        let names: Vec<&str> = v.iter().map(|e| &*e.name).collect();
        assert_eq!(names, ["A", "b", "file1.txt", "File2.txt", "file10.txt"]);
        assert_eq!(
            natural_cmp("a01", "a1"),
            "a01".cmp("a1"),
            "equal numbers fall back to the text"
        );
    }

    #[test]
    fn sizes_and_dates_read_as_the_list_shows_them() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(4_200), "4.2 KB");
        assert_eq!(size_text(13_000_000), "13 MB");
        assert_eq!(size_text(999_999), "1.0 MB");
        assert_eq!(date_text(0, 0), "");
        assert_eq!(date_text(1_764_115_200, 0), "2025-11-26");
        assert_eq!(date_text(1_764_115_200, -10_800), "2025-11-25");
        assert_eq!(
            cut_left("/home/someone/a/very/long/path", 12),
            "…y/long/path"
        );
    }
}
