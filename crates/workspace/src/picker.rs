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

pub const TITLE: &str = "File picker";
pub const CARD: [f32; 2] = [720.0, 560.0];
pub const ROW_H: f32 = 28.0;
pub const NATURAL: [f32; 2] = [720.0, 560.0];
pub const CANCEL: &str = "Cancel";
pub const UP: &str = "Parent folder";
pub const LIST: &str = "Folder contents";
pub const FOLDER: &str = "Folder shown";
pub const CHOSEN: &str = "Chosen";
pub const STATUS: &str = "File picker status";
pub const LOADING: &str = "Loading…";
pub const CHOOSE_FILE: &str = "Choose a file first.";
pub const NO_FOLDERS: &str = "Files are not available here.";
pub const TYPE_AHEAD_NS: u64 = 1_000_000_000;

pub trait Folders: Send + Sync {
    fn places(&self) -> Vec<Place>;
    fn list(&self, dir: &Path) -> Result<Vec<Entry>, String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub name: Arc<str>,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: Arc<str>,
    pub folder: bool,
    pub size: u64,
    pub modified: i64,
}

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

pub fn explanation(name: &str, scope: FileScope) -> String {
    match scope {
        FileScope::File => format!("Only the file you choose here is shared with {name}."),
        FileScope::Folder => format!(
            "This shares the folder and its contents with {name}. If commands are enabled, they can also affect files elsewhere."
        ),
    }
}

pub fn confirm_caption(mode: FileMode) -> &'static str {
    match mode {
        FileMode::Read => look::tr(look::Tr::Open),
        FileMode::ReadWrite | FileMode::Create => look::tr(look::Tr::Save),
    }
}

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

pub fn date_text(secs: i64, offset_s: i32) -> String {
    if secs <= 0 {
        return String::new();
    }
    let (y, m, d) = lince_controls::schedule::civil_from_days(
        secs.saturating_add(i64::from(offset_s)).div_euclid(86_400),
    );
    format!("{y:04}-{m:02}-{d:02}")
}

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

pub fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        b.folder
            .cmp(&a.folder)
            .then_with(|| natural_cmp(&a.name, &b.name))
    });
}

#[derive(Default)]
struct Listing {
    entries: Vec<Entry>,
    shown: Vec<u32>,
    error: Option<String>,
}

struct Listed {
    dir: PathBuf,
    entries: Result<Vec<Entry>, String>,
    places: Option<Vec<Place>>,
    choose: Option<Arc<str>>,
}

pub const LOCATION: &str = "Location";
pub const NAME: &str = "Name";
pub const NAME_NEEDED: &str = "Type a name for the new file: one name, without / or . alone";
pub const NAME_TAKEN: &str = "A file with this name is already here";

pub fn new_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\0']) && name.len() <= 255
}

pub type Key = Rc<RefCell<Option<lince_content::files::PickerKey>>>;

pub struct PickerState {
    pub item: Cell<ItemId>,
    pub ask: PickerAsk,
    pub folders: Option<Arc<dyn Folders>>,
    model: Rc<Model>,
    key: Key,
    pub dir: Signal<Option<PathBuf>>,
    listing_ready: Signal<bool>,
    listing: RefCell<Listing>,
    pub name_field: Cell<Option<NodeIdx>>,
    pub generation: Signal<u64>,
    pub count: Signal<u32>,
    pub selected: Signal<Option<u32>>,
    pub places: Signal<Vec<Place>>,
    pub hidden: Signal<bool>,
    pub status: Signal<Arc<str>>,
    job: Cell<Option<JobId>>,
    list: Cell<NodeIdx>,
    clicks: Cell<u8>,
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

    pub fn restart_type_ahead(&self) {
        let mut t = self.typed.borrow_mut();
        t.0.clear();
        t.2 = false;
    }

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

    pub fn path_of(&self, w: &World, i: u32) -> Option<PathBuf> {
        let dir = w.peek(self.dir).flatten()?;
        self.entry(i).map(|e| dir.join(&*e.name))
    }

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
    static FREE: RefCell<Vec<(ItemId, u64)>> = const { RefCell::new(Vec::new()) };
}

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

fn select(w: &mut World, st: &PickerState, i: Option<u32>) {
    w.set(st.selected, i);
    let list = st.list.get();
    if let Some(i) = i
        && w.rows.is_live(list)
    {
        w.list_scroll_to(list, i);
    }
}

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

pub fn choose(w: &mut World, st: &Rc<PickerState>) {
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

pub const KP_ENTER: u32 = 0xff8d;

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

fn starts_with_folded(name: &str, prefix: &str) -> bool {
    if name.is_ascii() && prefix.is_ascii() {
        return name.len() >= prefix.len()
            && name.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes());
    }
    let mut n = name.chars().flat_map(char::to_lowercase);
    prefix.chars().all(|c| n.next() == Some(c))
}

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
