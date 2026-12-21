//! What an IDE keeps apart from its rows, and what its controls do: the tabs and the documents
//! they show, saving, closing, what changed on disk, autosave.
//!
//! A tab is a file's source (a grant's `file:<token>`, or a place inside a granted folder) and
//! its name. Its text is the code editor's document of that source
//! (`lince_components::editor::DocStore`), shared with every other editor that shows the file:
//! the IDE never holds text of its own.

use crate::runs::{Draft, Drafts, IdeRun, MAX_DRAFT_BYTES, Mailbox, place};
use crate::{IdeDef, LangTools, MAX_ROOTS, MAX_TABS, OP_SAVE, Root, Tab, lang, project};
use lince_components::editor::{self, Disk, Doc, DocStore, EditorDef, Syntax};
use lince_content::bus::MutationId;
use lince_content::reactive::{RtExt, Signal};
use lince_content::runs::RunState;
use lince_content::vocab::{FileGrant, FileMode, FileScope, ItemId};
use lince_content::world::{ShellEvent, TimerId, World};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

/// The size of the editor's text.
pub(crate) const TEXT_SIZE: f32 = 14.0;
/// A file's unsaved text is kept beside the workspace this long after its last edit.
const DRAFT_AFTER_NS: u64 = 2_000_000_000;
/// A reload of a file larger than this is not shown line by line in the review.
pub(crate) const REVIEW_LINES: usize = 200;
/// The old Explorer's width beside the text, and how far its divider resizes it.
pub(crate) const SIDEBAR: f32 = 270.0;
pub(crate) const SIDEBAR_MIN: f32 = 180.0;
pub(crate) const SIDEBAR_MAX: f32 = 600.0;

/// Which panel shows under the toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Panel {
    None,
    Settings,
    Tools,
    Search,
    Info,
}

/// One IDE's kept state.
pub(crate) struct Kept {
    pub firmware: RefCell<crate::firmware::State>,
    pub item: ItemId,
    pub face: u16,
    pub docs: Rc<DocStore>,
    pub tabs: Signal<Rc<Vec<Tab>>>,
    pub active: Signal<Option<Arc<str>>>,
    pub roots: Signal<Rc<Vec<Root>>>,
    pub ignored: Signal<bool>,
    /// Seconds after the last edit a file is saved by itself; 0: never.
    pub autosave: Signal<u16>,
    pub tools: Signal<Rc<BTreeMap<Arc<str>, LangTools>>>,
    pub status: Signal<Arc<str>>,
    pub panel: Signal<Panel>,
    /// The tab asked to close while it holds unsaved edits, and the one whose save is awaited.
    pub closing: Signal<Option<Arc<str>>>,
    pub close_wait: Signal<Option<Arc<str>>>,
    /// "Discard…" was pressed once for this tab.
    pub discard: RefCell<Option<Arc<str>>>,
    /// The disk version under review.
    pub review: Signal<Option<Rc<Disk>>>,
    /// The tab "Save as…" asked a new file for.
    pub save_as: RefCell<Option<Arc<str>>>,
    /// Where to put the caret once this file's text is there (a project search's match).
    pub target: RefCell<Option<(Arc<str>, u32, u32)>>,
    /// The user chose a tab: the editor takes the keyboard when it is built.
    pub want_focus: Cell<bool>,
    /// Autosave's timers, by file, with the revision each waits for.
    pub timers: RefCell<FxHashMap<Arc<str>, (u64, TimerId)>>,
    /// Recovery drafts: the timer of each file whose newest edits are not kept yet (with the
    /// revision it waits for), and the revision each kept draft holds.
    pub draft_timers: RefCell<FxHashMap<Arc<str>, (u64, TimerId)>>,
    pub drafted: RefCell<FxHashMap<Arc<str>, u64>>,
    /// The drafts found when the IDE started, until "Recover drafts" takes them.
    pub found: Signal<Rc<Vec<Draft>>>,
    /// The drafts being recovered: each waits for its file's first read to end.
    pub restoring: RefCell<FxHashMap<Arc<str>, Arc<str>>>,
    pub restore_rev: Signal<u64>,
    pub watch: Signal<Option<MutationId>>,
    /// Bumped when what the IDE saves with the workspace changes.
    pub revision: Cell<u64>,
    pub project: project::State,
    pub lang: lang::State,
    /// The old find row shows, and the field it focused; what its fields hold while hidden.
    pub finding: Signal<Option<editor::FindFocus>>,
    pub find_text: RefCell<Arc<str>>,
    pub replace_text: RefCell<Arc<str>>,
    pub line_text: RefCell<Arc<str>>,
    /// The embedded Explorer's width (its divider dragged), saved with the IDE.
    pub sidebar: Cell<f32>,
}

impl Kept {
    pub(crate) fn make(w: &mut World, item: ItemId, def: &IdeDef, docs: Rc<DocStore>) -> Kept {
        let roots: Vec<Root> = def
            .roots
            .iter()
            .filter(|r| place::is_place(&r.source))
            .take(MAX_ROOTS)
            .cloned()
            .collect();
        let tabs: Vec<Tab> = def
            .tabs
            .iter()
            .filter(|t| place::is_place(&t.source) || editor::is_project_member(&t.source))
            .take(MAX_TABS)
            .cloned()
            .collect();
        let active = def
            .active
            .clone()
            .filter(|a| tabs.iter().any(|t| t.source == *a))
            .or_else(|| tabs.first().map(|t| t.source.clone()));
        let tools: BTreeMap<Arc<str>, LangTools> = def
            .tools
            .iter()
            .filter(|(l, t)| l.len() <= 64 && t.valid())
            .take(32)
            .cloned()
            .collect();
        let k = Kept {
            item,
            face: def.face,
            docs,
            tabs: w.signal(Rc::new(tabs.clone())),
            active: w.signal(active),
            roots: w.signal(Rc::new(roots)),
            ignored: w.signal(def.ignored),
            autosave: w.signal(if matches!(def.autosave, 2 | 5) {
                def.autosave
            } else {
                0
            }),
            tools: w.signal(Rc::new(tools)),
            status: w.signal(Arc::from(if tabs.is_empty() {
                "Open a file, or add a folder and choose one · Ctrl+S saves · Ctrl+Z undoes"
            } else {
                ""
            })),
            panel: w.signal(Panel::None),
            closing: w.signal(None),
            close_wait: w.signal(None),
            discard: RefCell::default(),
            firmware: RefCell::default(),
            review: w.signal(None),
            save_as: RefCell::default(),
            target: RefCell::default(),
            want_focus: Cell::new(false),
            timers: RefCell::default(),
            draft_timers: RefCell::default(),
            drafted: RefCell::default(),
            found: w.signal(Rc::default()),
            restoring: RefCell::default(),
            restore_rev: w.signal(0),
            watch: w.signal(None),
            revision: Cell::new(0),
            project: project::State::new(w),
            lang: lang::State::new(w),
            finding: w.signal(None),
            find_text: RefCell::new(Arc::from("")),
            replace_text: RefCell::new(Arc::from("")),
            line_text: RefCell::new(Arc::from("1")),
            sidebar: Cell::new(if def.sidebar == 0 {
                SIDEBAR
            } else {
                f32::from(def.sidebar).clamp(SIDEBAR_MIN, SIDEBAR_MAX)
            }),
        };
        for t in &tabs {
            k.document(w, t);
        }
        k
    }

    /// The document of tab `t`, opened through its grant the first time; a project member's from
    /// its project's session, with no grant ([`editor::DocStore::open_own`]).
    fn document(&self, w: &mut World, t: &Tab) -> Rc<RefCell<Doc>> {
        let def = EditorDef {
            doc: t.source.clone(),
            text: Arc::from(""),
            syntax: Syntax::for_name(&t.name),
            tab: 4,
            face: self.face,
            size: TEXT_SIZE,
        };
        if editor::is_project_member(&t.source) {
            return self.docs.open_own(w, &def);
        }
        self.docs.open_file(w, &def, t.source.clone())
    }

    /// What the IDE saves with the workspace.
    pub(crate) fn def(&self, w: &World) -> IdeDef {
        IdeDef {
            roots: w.peek(self.roots).map(|r| (*r).clone()).unwrap_or_default(),
            tabs: w.peek(self.tabs).map(|t| (*t).clone()).unwrap_or_default(),
            active: w.peek(self.active).flatten(),
            ignored: w.peek(self.ignored).unwrap_or(false),
            autosave: w.peek(self.autosave).unwrap_or(0),
            tools: w
                .peek(self.tools)
                .map(|t| t.iter().map(|(l, t)| (l.clone(), t.clone())).collect())
                .unwrap_or_default(),
            face: self.face,
            sidebar: self.sidebar.get().round() as u16,
        }
    }

    /// The active tab and its document.
    pub(crate) fn current(&self, w: &World) -> Option<(Tab, Rc<RefCell<Doc>>)> {
        let source = w.peek(self.active).flatten()?;
        let tab = w
            .peek(self.tabs)?
            .iter()
            .find(|t| t.source == source)
            .cloned()?;
        let doc = self.docs.doc(&source)?;
        Some((tab, doc))
    }

    /// The item is closed: its tabs leave their documents, and a document nothing else shows goes.
    pub(crate) fn release(&self, w: &mut World) {
        for t in w.peek(self.tabs).map(|t| (*t).clone()).unwrap_or_default() {
            self.leave(&t.source);
        }
        for (_, (_, id)) in self.timers.borrow_mut().drain() {
            w.cancel_timer(id);
        }
        for (_, (_, id)) in self.draft_timers.borrow_mut().drain() {
            w.cancel_timer(id);
        }
        self.lang.release(w);
    }

    /// This IDE no longer shows `source`: the document goes when no other editor shows it.
    fn leave(&self, source: &str) {
        let Some(doc) = self.docs.doc(source) else {
            return;
        };
        let others = {
            let mut d = doc.borrow_mut();
            d.leave(self.item);
            d.others(self.item)
        };
        if !others {
            self.docs.close(source);
        }
    }
}

pub(crate) fn say(w: &mut World, k: &Kept, msg: &str) {
    w.set(k.status, Arc::from(msg));
}

/// Opens `source` (named `name`) in a tab and shows it; a file already in a tab is shown.
pub(crate) fn open(w: &mut World, k: &Rc<Kept>, source: Arc<str>, name: Arc<str>) {
    let tabs = w.peek(k.tabs).unwrap_or_default();
    if !tabs.iter().any(|t| t.source == source) {
        if tabs.len() >= MAX_TABS {
            return say(w, k, "At most 16 tabs can be open");
        }
        let tab = Tab {
            source: source.clone(),
            name,
        };
        k.document(w, &tab);
        let mut next = (*tabs).clone();
        next.push(tab);
        w.set(k.tabs, Rc::new(next));
    }
    activate(w, k, source);
    w.report_operation(k.item, "open a file");
}

/// Shows the tab of `source`.
pub(crate) fn activate(w: &mut World, k: &Rc<Kept>, source: Arc<str>) {
    k.want_focus.set(true);
    k.discard.borrow_mut().take();
    w.set(k.review, None);
    w.set(k.closing, None);
    w.set(k.active, Some(source.clone()));
    say(w, k, "");
    // The workspace hears which tab shows (a project member's tab selects it in its project).
    if let Some(shown) = w.ext::<crate::TabShown>() {
        (shown.0)(w, k.item, &*source);
    }
}

/// Shows the tab of `source` without taking the keyboard: another view's selection followed.
pub(crate) fn show(w: &mut World, k: &Rc<Kept>, source: &str) {
    let tabs = w.peek(k.tabs).unwrap_or_default();
    let Some(tab) = tabs.iter().find(|t| &*t.source == source) else {
        return;
    };
    if w.peek(k.active).flatten().as_deref() != Some(source) {
        w.set(k.active, Some(tab.source.clone()));
    }
}

/// The next tab (or the one before).
pub(crate) fn cycle(w: &mut World, k: &Rc<Kept>, back: bool) {
    let tabs = w.peek(k.tabs).unwrap_or_default();
    if tabs.is_empty() {
        return;
    }
    let at = w
        .peek(k.active)
        .flatten()
        .and_then(|a| tabs.iter().position(|t| t.source == a))
        .unwrap_or(0);
    let next = (at + if back { tabs.len() - 1 } else { 1 }) % tabs.len();
    activate(w, k, tabs[next].source.clone());
}

/// The keyboard goes to the text.
pub(crate) fn focus_editor(w: &mut World, k: &Kept) {
    if let Some(node) = k.current(w).and_then(|(_, d)| d.borrow().view_node(k.item)) {
        w.set_focus(Some(node));
    }
}

/// Removes the tab of `source` and shows the one that takes its place.
fn close_now(w: &mut World, k: &Rc<Kept>, source: &str) {
    let tabs = w.peek(k.tabs).unwrap_or_default();
    let Some(at) = tabs.iter().position(|t| &*t.source == source) else {
        return;
    };
    let mut next = (*tabs).clone();
    next.remove(at);
    let shown = w.peek(k.active).flatten();
    if shown.as_deref() == Some(source) {
        let to = next
            .get(at.min(next.len().saturating_sub(1)))
            .map(|t| t.source.clone());
        w.set(k.active, to);
    }
    w.set(k.tabs, Rc::new(next));
    w.set(k.closing, None);
    w.set(k.close_wait, None);
    w.set(k.review, None);
    k.discard.borrow_mut().take();
    if let Some((_, id)) = k.timers.borrow_mut().remove(source) {
        w.cancel_timer(id);
    }
    lang::closed(w, k, source);
    if k.docs.doc(source).is_some_and(|d| d.borrow().dirty()) {
        if let Some((_, id)) = k.draft_timers.borrow_mut().remove(source) {
            w.cancel_timer(id);
        }
        k.drafted.borrow_mut().remove(source);
    } else {
        drop_draft(w, k, source);
    }
    k.restoring.borrow_mut().remove(source);
    k.leave(source);
    say(w, k, "");
}

/// A file or a folder was moved or renamed (the file explorer did it): the tabs at or under
/// `from` follow to `to` with their documents, so unsaved edits and the history stay; the
/// folders' tree is read again.
pub(crate) fn moved(w: &mut World, k: &Rc<Kept>, from: &str, to: &str) {
    let relocate = |source: &str| -> Option<Arc<str>> {
        if source == from {
            return Some(Arc::from(to));
        }
        source
            .strip_prefix(from)
            .filter(|rest| rest.starts_with('/'))
            .map(|rest| Arc::from(format!("{to}{rest}")))
    };
    let tabs = w.peek(k.tabs).unwrap_or_default();
    if tabs.iter().any(|t| relocate(&t.source).is_some()) {
        let mut next: Vec<Tab> = Vec::with_capacity(tabs.len());
        for t in tabs.iter() {
            let Some(new) = relocate(&t.source) else {
                next.push(t.clone());
                continue;
            };
            if k.docs.doc(&new).is_none() {
                editor::moved(&k.docs, &t.source, new.clone());
            }
            if let Some((_, id)) = k.timers.borrow_mut().remove(&t.source) {
                w.cancel_timer(id);
            }
            drop_draft(w, k, &t.source);
            lang::closed(w, k, &t.source);
            let name: Arc<str> = if &*t.source == from && !place::name_of(&new).is_empty() {
                Arc::from(place::name_of(&new))
            } else {
                t.name.clone()
            };
            next.push(Tab { source: new, name });
        }
        if let Some(shown) = w.peek(k.active).flatten().and_then(|a| relocate(&a)) {
            w.set(k.active, Some(shown));
        }
        w.set(k.tabs, Rc::new(next));
    }
}

/// Asks the Program to drop the draft kept for `source`.
fn send_drop(w: &mut World, k: &Kept, source: &str) {
    let id = w.run(
        Some(k.item),
        None,
        &IdeRun::DraftDrop {
            file: Arc::from(source),
        }
        .spec(),
    );
    w.on_run_end(id, move |w, _| w.forget_run(id));
}

/// The draft this IDE kept for `source` is no longer needed.
fn drop_draft(w: &mut World, k: &Kept, source: &str) {
    if let Some((_, id)) = k.draft_timers.borrow_mut().remove(source) {
        w.cancel_timer(id);
    }
    if k.drafted.borrow_mut().remove(source).is_some() {
        send_drop(w, k, source);
    }
}

/// A save of `source` landed: a draft found at start for it is older than the file now.
fn forget_found(w: &mut World, k: &Kept, source: &str) {
    let found = w.peek(k.found).unwrap_or_default();
    if found.iter().any(|d| &*d.file == source) {
        w.set(
            k.found,
            Rc::new(
                found
                    .iter()
                    .filter(|d| &*d.file != source)
                    .cloned()
                    .collect::<Vec<Draft>>(),
            ),
        );
        send_drop(w, k, source);
    }
}

/// Keeps the text of `source` at `revision` beside the workspace, if it is still what the
/// document holds unsaved. The text is copied and encoded off the thread.
fn write_draft(w: &mut World, k: &Rc<Kept>, source: &Arc<str>, revision: u64) {
    let Some(doc) = k.docs.doc(source) else {
        return;
    };
    let rope = {
        let d = doc.borrow();
        if !d.dirty() || d.revision != revision || d.rope.len_bytes() > MAX_DRAFT_BYTES {
            return;
        }
        d.rope.clone()
    };
    let name = w
        .peek(k.tabs)
        .and_then(|t| {
            t.iter()
                .find(|t| t.source == *source)
                .map(|t| t.name.clone())
        })
        .unwrap_or_else(|| Arc::from(place::name_of(source)));
    let file = source.clone();
    let (k2, s2) = (k.clone(), source.clone());
    w.job(
        move || {
            IdeRun::DraftSave {
                file,
                name,
                text: Arc::from(rope.to_string()),
            }
            .spec()
        },
        move |w: &mut World, spec: String| {
            let id = w.run(Some(k2.item), None, &spec);
            k2.drafted.borrow_mut().insert(s2, revision);
            w.on_run_end(id, move |w, _| w.forget_run(id));
        },
    );
}

/// Follows one file for its recovery draft: unsaved edits are kept a moment after the last one;
/// a file that holds its edits has its draft dropped.
fn draft(w: &mut World, k: &Rc<Kept>, source: &Arc<str>, unsaved: bool, revision: u64) {
    if !unsaved {
        return drop_draft(w, k, source);
    }
    let waiting = k.draft_timers.borrow().get(source).map(|t| t.0);
    if waiting == Some(revision) || k.drafted.borrow().get(source) == Some(&revision) {
        return;
    }
    if let Some((_, id)) = k.draft_timers.borrow_mut().remove(source) {
        w.cancel_timer(id);
    }
    let (k2, s2) = (k.clone(), source.clone());
    let id = w.after(DRAFT_AFTER_NS, move |w: &mut World| {
        k2.draft_timers.borrow_mut().remove(&s2);
        write_draft(w, &k2, &s2, revision);
    });
    k.draft_timers
        .borrow_mut()
        .insert(source.clone(), (revision, id));
}

/// "Recover drafts": each draft found at start opens in a tab (its file's own, when it is open),
/// and its text replaces the tab's once the file was read — one undo step, so what the file holds
/// is one undo away. A file whose grant is gone shows the draft alone: "Save as…" gives it a new
/// file.
pub(crate) fn recover(w: &mut World, k: &Rc<Kept>) {
    let found = w.peek(k.found).unwrap_or_default();
    if found.is_empty() {
        return say(w, k, "No unsaved drafts are kept");
    }
    let mut left: Vec<Draft> = Vec::new();
    let mut taken = 0;
    for d in found.iter() {
        let tabs = w.peek(k.tabs).unwrap_or_default();
        if !tabs.iter().any(|t| t.source == d.file) && tabs.len() >= MAX_TABS {
            left.push(d.clone());
            continue;
        }
        k.restoring
            .borrow_mut()
            .insert(d.file.clone(), d.text.clone());
        open(w, k, d.file.clone(), d.name.clone());
        taken += 1;
    }
    let waits = left.len();
    w.set(k.found, Rc::new(left));
    let n = w.peek(k.restore_rev).unwrap_or(0);
    w.set(k.restore_rev, n + 1);
    let more = if waits > 0 {
        format!(" · {waits} more wait for a free tab")
    } else {
        String::new()
    };
    say(
        w,
        k,
        &format!(
            "Recovered {taken} unsaved draft(s): save each, or use Save as… where the original file is no longer granted{more}"
        ),
    );
}

/// "Close tab": a file with unsaved edits that nothing else shows asks first.
pub(crate) fn close(w: &mut World, k: &Rc<Kept>) {
    let Some((tab, doc)) = k.current(w) else {
        return;
    };
    let (busy, unsaved, others) = {
        let d = doc.borrow();
        (d.saving(), d.dirty() || d.conflict(), d.others(k.item))
    };
    if busy {
        return say(w, k, "Wait for this save to finish");
    }
    if unsaved && !others {
        w.set(k.closing, Some(tab.source));
        return;
    }
    close_now(w, k, &tab.source);
}

/// The answer to "Save changes before closing?".
pub(crate) fn close_answer(w: &mut World, k: &Rc<Kept>, save: Option<bool>) {
    let Some(source) = w.peek(k.closing).flatten() else {
        return;
    };
    match save {
        None => w.set(k.closing, None),
        Some(true) => {
            if let Some(doc) = k.docs.doc(&source) {
                if editor::is_project_member(&source) {
                    // Its project answers on the status line, after this turn: cleared now so
                    // the answer read is this save's.
                    editor::set_status(w, &k.docs, &source, None);
                }
                editor::save(w, &doc);
                w.set(k.close_wait, Some(source));
            }
        }
        Some(false) => revert_and_close(w, k, source),
    }
}

/// The file's unsaved edits go (the document takes what is on disk again) and its tab closes.
fn revert_and_close(w: &mut World, k: &Rc<Kept>, source: Arc<str>) {
    let Some(doc) = k.docs.doc(&source) else {
        return close_now(w, k, &source);
    };
    let (k2, d2) = (k.clone(), doc.clone());
    editor::read_disk(w, &doc, move |w, got| {
        if let Ok(disk) = got {
            editor::use_disk(w, &d2, &disk);
        } else if !d2.borrow().others(k2.item) {
            k2.docs.close(&source);
        }
        close_now(w, &k2, &source);
    });
}

/// "Discard…": the first press says what a second one does.
pub(crate) fn discard(w: &mut World, k: &Rc<Kept>) {
    let Some((tab, doc)) = k.current(w) else {
        return;
    };
    if doc.borrow().saving() {
        return say(w, k, "Wait for this save to finish");
    }
    if !(doc.borrow().dirty() || doc.borrow().conflict()) {
        return close_now(w, k, &tab.source);
    }
    let armed = k.discard.borrow().as_deref() == Some(&*tab.source);
    if !armed {
        *k.discard.borrow_mut() = Some(tab.source);
        return say(
            w,
            k,
            "Unsaved edits. Save first, or press Discard… again to drop this file's edits in every editor that shows it.",
        );
    }
    revert_and_close(w, k, tab.source);
}

/// "Save": the active file is written back, guarded by what was read.
pub(crate) fn save(w: &mut World, k: &Rc<Kept>) {
    let Some((_, doc)) = k.current(w) else {
        return;
    };
    if !w.operation_allowed(OP_SAVE) {
        return;
    }
    if doc.borrow().saving() {
        return say(w, k, "Waiting for file access; try saving again shortly");
    }
    editor::save(w, &doc);
}

/// "Save as…": the interface's picker gives a new file, and the document becomes that file's.
pub(crate) fn ask_save_as(w: &mut World, k: &Rc<Kept>) {
    let Some((tab, doc)) = k.current(w) else {
        return;
    };
    if doc.borrow().saving() {
        return say(w, k, "Waiting for file access; try again shortly");
    }
    *k.save_as.borrow_mut() = Some(tab.source);
    w.pick_file(k.item, FileMode::Create, FileScope::File, true);
}

/// "Open…": the interface's picker gives a file.
pub(crate) fn ask_open(w: &mut World, k: &Rc<Kept>) {
    w.pick_file(k.item, FileMode::ReadWrite, FileScope::File, true);
}

/// "Add folder": the interface's picker gives a project folder.
/// What the picker granted: a folder joins the project, a new file takes the document "Save
/// as…" asked for, any other file opens in a tab.
fn granted(w: &mut World, k: &Rc<Kept>, grants: &[FileGrant]) {
    for g in grants {
        let (source, name): (Arc<str>, Arc<str>) = (Arc::from(&*g.source), Arc::from(&*g.name));
        if g.scope == FileScope::Folder {
            let roots = w.peek(k.roots).unwrap_or_default();
            if roots.len() < MAX_ROOTS && !roots.iter().any(|r| r.source == source) {
                let mut next = (*roots).clone();
                next.push(Root {
                    source: source.clone(),
                    name,
                });
                w.set(k.roots, Rc::new(next));
            }
        } else if g.mode == FileMode::Create {
            let Some(old) = k.save_as.borrow_mut().take() else {
                continue;
            };
            let Some(doc) = k.docs.doc(&old) else {
                continue;
            };
            say(
                w,
                k,
                lince_content::lang::tr(lince_content::lang::Token::Saving),
            );
            let (k2, to) = (k.clone(), source.clone());
            editor::save_as(w, &k.docs, &doc, source, move |w, result| match result {
                Ok(()) => {
                    let tabs = w.peek(k2.tabs).unwrap_or_default();
                    let next: Vec<Tab> = tabs
                        .iter()
                        .filter(|t| t.source != to)
                        .map(|t| {
                            if t.source == old {
                                Tab {
                                    source: to.clone(),
                                    name: name.clone(),
                                }
                            } else {
                                t.clone()
                            }
                        })
                        .collect();
                    w.set(k2.tabs, Rc::new(next));
                    if w.peek(k2.active).flatten().as_deref() == Some(&*old) {
                        w.set(k2.active, Some(to.clone()));
                    }
                    say(w, &k2, "Saved to the new file");
                }
                Err(why) => say(w, &k2, &format!("Not saved: {why}")),
            });
        } else {
            // A project file is offered its own opener first (the workspace's
            // [`editor::GrantedFile`]); opening it in a tab here is the choice kept for later,
            // and only while this IDE still exists.
            let k2 = k.clone();
            let as_text: editor::AsText = Rc::new(move |w: &mut World| {
                if w.items.contains_key(&k2.item) {
                    open(w, &k2, source.clone(), name.clone());
                }
            });
            if !editor::taken_elsewhere(w, g, as_text.clone()) {
                as_text(w);
            }
        }
    }
}

/// Refresh from the same owner that opened the tab. Only a file on disk has a disk stamp
/// and a conflict review. Never replace unsaved changes to a project member.
pub(crate) fn refresh(w: &mut World, k: &Rc<Kept>) {
    let Some((tab, doc)) = k.current(w) else {
        return;
    };
    if doc.borrow().saving() {
        return say(w, k, "Waiting for file access; try again shortly");
    }
    if editor::is_project_member(&tab.source) {
        if doc.borrow().dirty() || doc.borrow().conflict() {
            return say(w, k, "Save or discard your edits before refreshing this project member.");
        }
        let owner = w.ext::<editor::OwnDocuments>();
        match owner.and_then(|owner| (owner.0)(w, &tab.source)) {
            Some(Ok(text)) => {
                if doc.borrow().loading() || doc.borrow().text() != text {
                    editor::fill(w, &doc, &text);
                }
                say(w, k, "Read from the open project.")
            }
            Some(Err(why)) => say(w, k, &format!("Project member unavailable. {why}")),
            None => say(w, k, "Open the project to refresh this member."),
        }
        return;
    }
    let (k2, d2) = (k.clone(), doc.clone());
    editor::read_disk(w, &doc, move |w, got| match got {
        Ok(disk) => {
            let (same, dirty) = {
                let d = d2.borrow();
                (d.disk_stamp() == Some(disk.stamp), d.dirty())
            };
            if same {
                say(w, &k2, "The file on disk is what was read");
            } else if dirty {
                editor::mark_conflict(w, &d2);
                say(
                    w,
                    &k2,
                    "The file changed on disk under your edits: review it, then keep one version",
                );
            } else {
                editor::use_disk(w, &d2, &disk);
                say(w, &k2, "Read again from disk");
            }
        }
        Err(why) => say(w, &k2, &format!("Disk unavailable; edits retained: {why}")),
    });
}

/// A watched file changed on disk: a document without unsaved edits follows it; one with them is
/// in conflict.
fn disk_changed(w: &mut World, k: &Rc<Kept>, file: &str) {
    let Some(doc) = k.docs.doc(file) else {
        return;
    };
    if doc.borrow().saving() || doc.borrow().disk_stamp().is_none() {
        return;
    }
    let d2 = doc.clone();
    editor::read_disk(w, &doc, move |w, got| {
        let Ok(disk) = got else {
            return;
        };
        let (same, dirty, saving) = {
            let d = d2.borrow();
            (d.disk_stamp() == Some(disk.stamp), d.dirty(), d.saving())
        };
        if same || saving {
            return;
        }
        if dirty {
            editor::mark_conflict(w, &d2);
        } else {
            editor::use_disk(w, &d2, &disk);
        }
    });
}

/// "Review disk": shows (or hides) what the file holds now.
pub(crate) fn review(w: &mut World, k: &Rc<Kept>) {
    if w.peek(k.review).flatten().is_some() {
        return w.set(k.review, None);
    }
    let Some((_, doc)) = k.current(w) else {
        return;
    };
    let k2 = k.clone();
    editor::read_disk(w, &doc, move |w, got| match got {
        Ok(disk) => w.set(k2.review, Some(Rc::new(disk))),
        Err(why) => say(w, &k2, &format!("Disk unavailable; edits retained: {why}")),
    });
}

/// "Keep local version" or "Use disk version": the conflict is settled against what the file
/// holds now.
pub(crate) fn resolve(w: &mut World, k: &Rc<Kept>, disk: bool) {
    let Some((_, doc)) = k.current(w) else {
        return;
    };
    let (k2, d2) = (k.clone(), doc.clone());
    editor::read_disk(w, &doc, move |w, got| match got {
        Ok(now) => {
            w.set(k2.review, None);
            if disk {
                editor::use_disk(w, &d2, &now);
                say(w, &k2, "The disk version replaced your edits");
            } else {
                editor::keep_local(w, &d2, &now);
            }
        }
        Err(why) => say(w, &k2, &format!("Disk unavailable; edits retained: {why}")),
    });
}

/// Puts the caret where a project search's match is, once its file shows and its text is there.
pub(crate) fn seek(w: &mut World, k: &Kept) {
    let Some((source, line, col)) = k.target.borrow().clone() else {
        return;
    };
    let Some((tab, doc)) = k.current(w) else {
        return;
    };
    if tab.source != source || doc.borrow().view_node(k.item).is_none() {
        return;
    }
    let at = {
        let d = doc.borrow();
        let lines = d.rope.len_lines();
        if d.disk_stamp().is_none() && lines <= line as usize {
            None
        } else {
            let l = (line as usize).min(lines.saturating_sub(1));
            Some(
                d.rope.line_to_char(l)
                    + (col as usize).min(editor::line_text(&d.rope, l).chars().count()),
            )
        }
    };
    if let Some(at) = at {
        k.target.borrow_mut().take();
        editor::select(w, &doc, k.item, at..at);
    }
}

/// "Find", "Replace" and "Go to line" (Ctrl+F, Ctrl+H, Ctrl+G): the old find row over the
/// text, the field asked for focused.
pub(crate) fn find(w: &mut World, k: &Kept, focus: editor::FindFocus) {
    if w.peek(k.finding).flatten() == Some(focus) {
        w.set(k.finding, None);
    }
    w.set(k.finding, Some(focus));
}

pub(crate) fn undo(w: &mut World, k: &Rc<Kept>, redo: bool) {
    if let Some((_, doc)) = k.current(w) {
        editor::undo(w, &doc, k.item, redo);
    }
}

/// Arms (or drops) the autosave timer of `source` for revision `revision`.
fn arm(w: &mut World, k: &Rc<Kept>, source: &Arc<str>, want: bool, revision: u64, seconds: u16) {
    let waiting = k.timers.borrow().get(source).map(|t| t.0);
    if want && waiting == Some(revision) {
        return;
    }
    if let Some((_, id)) = k.timers.borrow_mut().remove(source) {
        w.cancel_timer(id);
    }
    if !want {
        return;
    }
    let (k2, s2) = (k.clone(), source.clone());
    let id = w.after(u64::from(seconds) * 1_000_000_000, move |w: &mut World| {
        k2.timers.borrow_mut().remove(&s2);
        let Some(doc) = k2.docs.doc(&s2) else {
            return;
        };
        let go = {
            let d = doc.borrow();
            d.dirty() && d.revision == revision && !d.conflict() && !d.saving() && d.file.is_some()
        };
        if go {
            editor::save(w, &doc);
        }
    });
    k.timers.borrow_mut().insert(source.clone(), (revision, id));
}

// The worker refuses an entire watch containing even one source outside a grant.
fn watched_files(tabs: &[Tab]) -> Vec<Arc<str>> {
    tabs.iter()
        .filter(|t| place::is_place(&t.source))
        .map(|t| t.source.clone())
        .collect()
}

#[test]
fn project_tabs_leave_the_watch_for_granted_files_intact() {
    let file = "file:0123456789abcdef0123456789abcdef/src/main.rs";
    let tab = |source: &str| Tab {
        source: Arc::from(source),
        name: Arc::from("source"),
    };
    let member = tab("ailuros:board/logic/samples.sv");
    assert!(editor::is_project_member(&member.source));
    assert!(watched_files(std::slice::from_ref(&member)).is_empty());
    assert_eq!(watched_files(&[member, tab(file)]), [Arc::<str>::from(file)]);
}

/// What an IDE does whether or not it has rows, made once in its kept scope: it hears the
/// picker's answers, closes a tab when its save lands, saves by itself, and follows its files on
/// disk.
pub(crate) fn wire(w: &mut World, k: &Rc<Kept>) {
    let k1 = k.clone();
    w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
        ShellEvent::FileGranted { item, grants } if *item == k1.item => granted(w, &k1, grants),
        ShellEvent::FileRefused { item, reason } if *item == k1.item => {
            k1.save_as.borrow_mut().take();
            if &**reason != lince_content::files::CANCELLED {
                say(w, &k1, reason);
            }
        }
        _ => {}
    }));
    let k1 = k.clone();
    w.effect(move |w| {
        let Some(source) = w.get(k1.close_wait) else {
            return;
        };
        let Some(doc) = k1.docs.doc(&source) else {
            return;
        };
        let p = editor::pulse(w, &doc);
        w.get(p);
        let (dirty, saving, conflict, status) = {
            let d = doc.borrow();
            (d.dirty(), d.saving(), d.conflict(), d.status_signal())
        };
        // A project member's save is answered by its project through the status line (no file
        // save is in flight to wait on): until it answers, the tab waits.
        let answered = !editor::is_project_member(&source)
            || status.is_some_and(|s| w.get(s).is_some());
        let k2 = k1.clone();
        w.untrack(|w| {
            if !dirty && !conflict {
                close_now(w, &k2, &source);
            } else if !saving && answered {
                w.set(k2.close_wait, None);
            }
        });
    });
    let k1 = k.clone();
    w.effect(move |w| {
        let seconds = w.get(k1.autosave);
        let tabs = w.get(k1.tabs);
        for t in tabs.iter() {
            let Some(doc) = k1.docs.doc(&t.source) else {
                continue;
            };
            let (want, revision) = if seconds == 0 {
                (false, 0)
            } else {
                let p = editor::pulse(w, &doc);
                w.get(p);
                let d = doc.borrow();
                (
                    d.dirty() && !d.conflict() && !d.saving() && d.file.is_some(),
                    d.revision,
                )
            };
            let k2 = k1.clone();
            w.untrack(|w| arm(w, &k2, &t.source, want, revision, seconds));
        }
    });
    let k1 = k.clone();
    w.effect(move |w| {
        let tabs = w.get(k1.tabs);
        let k2 = k1.clone();
        w.untrack(|w| {
            if let Some(id) = w.peek(k2.watch).flatten() {
                w.forget_run(id);
            }
            let files = watched_files(&tabs);
            let id = (!files.is_empty())
                .then(|| w.run(Some(k2.item), None, &IdeRun::Watch { files }.spec()));
            w.set(k2.watch, id);
        });
    });
    let k1 = k.clone();
    w.effect(move |w| {
        let Some(id) = w.get(k1.watch) else {
            return;
        };
        let Some(state) = w.run_state(id) else {
            return;
        };
        let changed: Vec<Arc<str>> = state
            .progress()
            .and_then(|p| p.partial.as_ref())
            .and_then(|r| r.get::<Arc<Mailbox<Arc<str>>>>())
            .map(|m| m.take())
            .unwrap_or_default();
        let k2 = k1.clone();
        w.untrack(|w| {
            for file in changed {
                disk_changed(w, &k2, &file);
            }
            if let RunState::Failed(why) = &state {
                say(
                    w,
                    &k2,
                    &format!("File watching failed: {why}. Use Refresh."),
                );
            }
        });
    });
    let k1 = k.clone();
    let mut seen: Option<(Arc<str>, u64)> = None;
    w.effect(move |w| {
        let Some(source) = w.get(k1.active) else {
            return;
        };
        let Some(doc) = k1.docs.doc(&source) else {
            return;
        };
        let p = editor::pulse(w, &doc);
        w.get(p);
        let saves = doc.borrow().saves();
        let landed = matches!(&seen, Some((s, n)) if *s == source && *n < saves);
        seen = Some((source.clone(), saves));
        if landed {
            let k2 = k1.clone();
            w.untrack(|w| {
                w.report_operation(k2.item, OP_SAVE);
                forget_found(w, &k2, &source);
            });
        }
    });
    let k1 = k.clone();
    w.effect(move |w| {
        let tabs = w.get(k1.tabs);
        for t in tabs.iter() {
            let Some(doc) = k1.docs.doc(&t.source) else {
                continue;
            };
            let p = editor::pulse(w, &doc);
            w.get(p);
            let (unsaved, revision) = {
                let d = doc.borrow();
                (d.dirty() && !d.loading(), d.revision)
            };
            if k1.restoring.borrow().contains_key(&t.source) {
                continue;
            }
            let k2 = k1.clone();
            w.untrack(|w| draft(w, &k2, &t.source, unsaved, revision));
        }
    });
    let k1 = k.clone();
    w.effect(move |w| {
        w.get(k1.restore_rev);
        let waiting: Vec<(Arc<str>, Arc<str>)> = k1
            .restoring
            .borrow()
            .iter()
            .map(|(s, t)| (s.clone(), t.clone()))
            .collect();
        for (source, text) in waiting {
            let Some(doc) = k1.docs.doc(&source) else {
                continue;
            };
            let p = editor::pulse(w, &doc);
            w.get(p);
            if doc.borrow().loading() {
                continue;
            }
            let k2 = k1.clone();
            w.untrack(|w| {
                k2.restoring.borrow_mut().remove(&source);
                let (len, same) = {
                    let d = doc.borrow();
                    (
                        d.rope.len_chars(),
                        d.rope.len_bytes() == text.len() && d.rope.to_string() == *text,
                    )
                };
                if !same {
                    editor::replace(w, &doc, k2.item, 0..len, &text);
                }
                k2.drafted.borrow_mut().insert(source.clone(), 0);
                let n = w.peek(k2.restore_rev).unwrap_or(0);
                w.set(k2.restore_rev, n + 1);
            });
        }
    });
    let id = w.run(Some(k.item), None, &IdeRun::Drafts.spec());
    let k1 = k.clone();
    w.on_run_end(id, move |w, state| {
        if let Some(found) = state.reply().and_then(|r| r.get::<Drafts>())
            && !found.0.is_empty()
        {
            let n = found.0.len();
            w.set(k1.found, Rc::new(found.0.clone()));
            say(w, &k1, &format!("{n} unsaved draft(s) kept from an earlier run: “Recover drafts” brings them back"));
        }
        w.forget_run(id);
    });
    let k1 = k.clone();
    w.effect(move |w| {
        w.with(k1.roots, |_| ());
        w.with(k1.tabs, |_| ());
        w.with(k1.active, |_| ());
        w.with(k1.tools, |_| ());
        w.get(k1.ignored);
        w.get(k1.autosave);
        k1.revision.set(k1.revision.get() + 1);
    });
    lang::wire(w, k);
}
