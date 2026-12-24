//! The handbook reader (I1–I30): the chapter list, one page at a time, moving around, and the
//! page's lesson started in Free or Assisted. Under it the handbook import (I31), and on the
//! "Karma" page the daily habit helper (I19).
//!
//! Its view state — the open entry, the filter, the import's status, the habit form — is kept
//! apart from its rows, per item (I22, I41, I48 changed): nothing the user sees is lost while the
//! reader is not built. Only what changed is built again (I24 changed): opening an entry swaps
//! the page (shown from its top) and moves the mark; the filter rebuilds the chapter list; the
//! import's status leaves the page alone (a preview hides the chapter list and the page while it
//! shows, without building them again).

use crate::book::{self, Book, Target};
use crate::{
    OPEN_RECORD, OPEN_REFERENCE, ReaderDef, START_LESSON, Shared, StartLesson, habit, import,
};
use lince_content::markdown::{self, MdLook};
use lince_content::reactive::{Memo, RtExt, ScopeId, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::text::keys::keysym;
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look;
use lince_controls::theme::Token;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// I2.
pub const TITLE: &str = "Instinct";
pub const INTRODUCTION: &str = "Suggested basics: Welcome → Interface → Areas → Records → Protein. Start any page freely; the remaining chapters are optional.";
/// Until the Program has read the handbook (I8 changed: it is read on the Program's worker).
pub const READING: &str = "Reading the handbook…";
/// I6.
pub const NOT_LOADED: &str = "Instinct could not be loaded.";
/// I7.
pub const NO_HANDBOOK: &str = "No external handbook is installed. Open a content folder in the source reader, or place content beside Lince.";
pub const NO_RECORDS: &str = "No Instinct Records are embedded.";

/// A body of at most this many blocks is a column in the page; a longer one a measured virtual
/// list of [`LONG_HEIGHT`], so only the blocks in view exist.
const SHORT_BLOCKS: usize = 96;
const LONG_HEIGHT: f32 = 420.0;
/// A page's text up to this many bytes is cut into blocks at once; a longer one on a worker.
const INLINE_BYTES: usize = markdown::INLINE_PARSE_BYTES * 4;
/// The margin kept around what is brought into view (TU14's).
const REVEAL: f32 = 6.0;

/// What a reader keeps apart from its rows.
pub(crate) struct Kept {
    /// The open entry, by name; none: the first (I26).
    pub(crate) page: Signal<Option<Arc<str>>>,
    /// The filter "Find" applied (I13).
    pub(crate) query: Signal<Arc<str>>,
    /// The search field's text, kept while the reader is not built.
    typed: RefCell<Arc<str>>,
    pub(crate) import: Rc<import::Kept>,
    pub(crate) habit: Rc<habit::Kept>,
}

/// The readers' kept state, by item.
#[derive(Default)]
pub(crate) struct Store {
    kept: PerItem<Kept>,
}

impl Store {
    fn kept(&self, w: &mut World, item: ItemId, def: &ReaderDef) -> Rc<Kept> {
        self.kept.get_or_make(w, item, |w| Kept {
            page: w.signal(def.page.clone().filter(|p| book::valid_page(p))),
            query: w.signal(Arc::<str>::from("")),
            typed: RefCell::new(Arc::from("")),
            import: Rc::new(import::Kept::new(w)),
            habit: Rc::new(habit::Kept::new(w)),
        })
    }

    pub(crate) fn settings(&self, w: &World, item: ItemId) -> Option<ReaderDef> {
        let k = self.kept.get(w, item)?;
        Some(ReaderDef {
            page: w.peek(k.page)?,
        })
    }

    pub(crate) fn open(&self, w: &mut World, item: ItemId, page: Arc<str>) -> bool {
        match self.kept.get(w, item) {
            Some(k) => {
                w.set(k.page, Some(page));
                true
            }
            None => false,
        }
    }

    pub(crate) fn forget(&self, w: &mut World, item: ItemId) {
        self.kept.forget(w, item);
    }
}

/// How a page's text looks.
fn md_look(w: &World) -> MdLook {
    MdLook {
        body: look::text(look::BODY, look::INK),
        mono: TextStyle {
            face: w.mono_face,
            size: 13.0,
            line_height: 1.35,
            colour: look::INK,
        },
        strong: look::INK,
        emphasis: look::mixed(Token::Ink, Token::Surface, 3),
        link: look::ACCENT,
        code: look::WARNING,
        muted: look::MUTED,
        code_fill: look::mixed(Token::Surface, Token::Ink, 2),
        rule: look::mixed(Token::Surface, Token::Ink, 3),
    }
}

/// What a reader's parts share while it is built.
#[derive(Clone)]
struct Ctx {
    item: ItemId,
    /// The scope events are emitted from.
    scope: ScopeId,
    shared: Rc<Shared>,
    k: Rc<Kept>,
    book: Rc<Book>,
    /// The open entry's index in the book.
    index: Memo<usize>,
}

impl Ctx {
    fn open(&self, w: &mut World, i: usize) {
        if let Some(p) = self.book.pages.get(i) {
            w.set(self.k.page, Some(p.id.clone()));
        }
    }
}

/// The reader's builder.
pub(crate) fn reader(shared: Rc<Shared>, def: ReaderDef) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        let k = shared.readers.kept(w, item, &def);
        let scope = w.current_scope();
        let frame = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(12.0)
                .gap(12.0)
                .clip(),
            Visual {
                fill: look::PANEL,
                ..Visual::NONE
            },
        );
        look::block_input(w, frame);
        look::label(w, frame, look::SECTION, look::INK, TITLE);
        look::paragraph(w, frame, look::SMALL, look::INK, INTRODUCTION);
        let body = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .gap(12.0),
            Visual::NONE,
        );
        let shared = shared.clone();
        w.effect(move |w| {
            let book = w.get(shared.book);
            let (shared, k) = (shared.clone(), k.clone());
            w.untrack(|w| build(w, body, item, scope, shared, k, book));
        });
    })
}

fn build(
    w: &mut World,
    body: NodeIdx,
    item: ItemId,
    scope: ScopeId,
    shared: Rc<Shared>,
    k: Rc<Kept>,
    book: Rc<Book>,
) {
    if !book.loaded {
        look::status(w, body, "Handbook", |_| Arc::from(READING));
        return;
    }
    if let Some(error) = &book.error {
        look::label(w, body, look::LEAD, look::INK, NOT_LOADED);
        look::paragraph(w, body, look::BODY, look::DANGER, error);
        return;
    }
    if book.pages.is_empty() {
        look::paragraph(w, body, look::BODY, look::INK, NO_HANDBOOK);
    }
    search_row(w, body, &k);
    if book.pages.is_empty() {
        look::label(w, body, look::LEAD, look::INK, NO_RECORDS);
        return;
    }
    let (b, page) = (book.clone(), k.page);
    let index = w.memo(move |w| b.open(w.get(page).as_deref()));
    let c = Ctx {
        item,
        scope,
        shared,
        k,
        book,
        index,
    };
    let main = w.node(body, NodeKind::Box, main_layout(false), Visual::NONE);
    chapter_list(w, main, &c);
    let holder = w.node(
        main,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(0.72))
            .h(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let c2 = c.clone();
    w.effect(move |w| {
        let i = w.read(c2.index);
        let c = c2.clone();
        w.untrack(|w| page_pane(w, holder, &c, i));
    });
    footer(w, body, &c);
    let import_col = import::controls(w, body, item, scope, c.k.import.clone());
    let kept = c.k.import.clone();
    w.effect(move |w| {
        let taken = import::previewing(w, &kept);
        w.untrack(|w| {
            w.set_layout(main, main_layout(taken));
            w.set_layout(import_col, import::column_layout(taken));
        });
    });
}

/// The chapter list and the page's row: the body's height left by the other parts; none, and
/// nothing of it drawn, while an import preview takes the body (`taken`).
fn main_layout(taken: bool) -> LayoutStyle {
    let l = LayoutStyle::row().w(Sizing::Fill(1.0)).gap(16.0);
    if taken {
        l.h(Sizing::Fixed(0.0)).clip()
    } else {
        l.h(Sizing::Fill(1.0))
    }
}

/// I3, I13, I14 (changed: one line, Enter runs "Find").
fn search_row(w: &mut World, body: NodeIdx, k: &Rc<Kept>) {
    let row = look::row(w, body, 8.0);
    let typed = k.typed.borrow().clone();
    let field = w.field(
        row,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::field_visual(),
        look::text(22.0, look::INK),
        lince_content::world::FieldBinding::Local,
        false,
    );
    w.semantics(
        field,
        Semantics {
            role: Role::TextInput,
            name: Some("Search Instinct".into()),
            ..Default::default()
        },
    );
    if let Some(fs) = w.fields.get_mut(&field) {
        fs.field.max_chars = 256;
    }
    if !typed.is_empty() {
        w.set_field_text(field, &typed);
    }
    let k1 = k.clone();
    let find = move |w: &mut World| {
        let text = look::field_text(w, field);
        w.set(k1.query, Arc::from(text));
    };
    look::on_submit(w, field, find.clone());
    let b = look::button(w, row, look::tr(look::Tr::Find), find);
    w.semantics(
        b,
        Semantics {
            role: Role::Button,
            name: Some("Find a page or concept".into()),
            ..Default::default()
        },
    );
    look::tip(w, b, "Find a page or concept", false);
    let k2 = k.clone();
    let b = look::button(w, row, "All", move |w| {
        w.set_field_text(field, "");
        w.set(k2.query, Arc::from(""));
    });
    w.semantics(
        b,
        Semantics {
            role: Role::Button,
            name: Some("Show every page".into()),
            ..Default::default()
        },
    );
    look::tip(w, b, "Show every page", false);
    let k3 = k.clone();
    w.on_cleanup(move |w| {
        if let Some(t) = w.field_text(field) {
            *k3.typed.borrow_mut() = Arc::from(t);
        }
    });
}

/// A heading of the reader (the old reader's: bold, the line's full width).
fn heading(w: &mut World, parent: NodeIdx, s: &str, size: f32) -> NodeIdx {
    let n = w.label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(size, look::INK),
        s,
    );
    w.set_text_faces(
        n,
        Some(Arc::from([(
            0..s.len(),
            lince_content::text::face_bits::BOLD,
        )])),
    );
    w.semantics(
        n,
        Semantics {
            role: Role::Label,
            name: Some(s.into()),
            ..Default::default()
        },
    );
    n
}

/// I11–I13: a heading before each run of entries of one chapter, each entry a full-width button;
/// the open one marked and brought into view.
fn chapter_list(w: &mut World, main: NodeIdx, c: &Ctx) {
    let nav = w.node(
        main,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(0.28))
            .h(Sizing::Fill(1.0))
            .gap(10.0)
            .scroll_y(),
        Visual::NONE,
    );
    w.semantics(
        nav,
        Semantics {
            role: Role::List,
            name: Some("Instinct Records".into()),
            ..Default::default()
        },
    );
    let c = c.clone();
    w.effect(move |w| {
        let query = w.get(c.k.query);
        let c = c.clone();
        w.untrack(|w| {
            let mut chapter: Option<Arc<str>> = None;
            for (i, p) in c.book.pages.iter().enumerate() {
                if !c.book.matches(i, &query) {
                    continue;
                }
                if chapter.as_ref() != Some(&p.chapter) {
                    heading(w, nav, &p.chapter, 16.0);
                    chapter = Some(p.chapter.clone());
                }
                entry(w, nav, &c, i);
            }
        });
    });
}

fn entry(w: &mut World, nav: NodeIdx, c: &Ctx, i: usize) {
    let p = &c.book.pages[i];
    let b = w.node(
        nav,
        NodeKind::Box,
        LayoutStyle {
            min: [0.0, 32.0],
            padding: [0.0, 4.0, 8.0, 4.0],
            ..LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .align(Align::Start, Align::Stretch)
        },
        Visual {
            border: look::EDGE,
            border_colour: look::ACCENT,
            radius: look::RADIUS,
            ..Visual::NONE
        },
    );
    let bar = w.node(
        b,
        NodeKind::Box,
        LayoutStyle::row().w(Sizing::Fixed(3.0)),
        Visual::NONE,
    );
    w.label(
        b,
        LayoutStyle {
            padding: [5.0, 2.0, 0.0, 2.0],
            ..LayoutStyle::default().w(Sizing::Fill(1.0))
        },
        look::text(look::BODY, look::INK),
        &p.title,
    );
    let c1 = c.clone();
    look::make_button(w, b, Some(p.title.clone()), move |w| c1.open(w, i));
    look::tip(w, b, &p.title, false);
    let (index, title) = (c.index, p.title.clone());
    let first = Cell::new(true);
    w.effect(move |w| {
        let open = w.read(index) == i;
        w.untrack(|w| {
            w.set_visual(
                bar,
                if open {
                    Visual {
                        fill: look::ACCENT,
                        ..Visual::NONE
                    }
                } else {
                    Visual::NONE
                },
            );
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(title.clone()),
                    selected: Some(open),
                    ..Default::default()
                },
            );
            if !open {
                first.set(false);
                return;
            }
            if first.replace(false) {
                w.after(1, move |w: &mut World| w.scroll_into_view(b, REVEAL));
            } else {
                w.scroll_into_view(b, REVEAL);
            }
        });
    });
}

/// I15–I19: one entry's page, shown from its top.
fn page_pane(w: &mut World, holder: NodeIdx, c: &Ctx, i: usize) {
    let Some(p) = c.book.pages.get(i) else { return };
    let pane = w.node(
        holder,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(10.0)
            .align(Align::Stretch, Align::Start)
            .scroll_y(),
        Visual::NONE,
    );
    w.semantics(
        pane,
        Semantics {
            role: Role::Group,
            name: Some(p.title.clone()),
            ..Default::default()
        },
    );
    heading(w, pane, &p.title, 26.0);
    if p.lesson {
        let slot = w.node(
            pane,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)),
            Visual::NONE,
        );
        let (progress, id) = (c.shared.progress, p.id.clone());
        w.effect(move |w| {
            let state = w.get(progress).get(&id).cloned();
            if let Some(state) = state {
                w.untrack(|w| {
                    look::label(
                        w,
                        slot,
                        look::SMALL,
                        look::INK,
                        &format!("Learning progress: {state}"),
                    )
                });
            }
        });
        let start = w.rt.event_name(START_LESSON);
        for (name, assisted) in [("Free", false), ("Assisted", true)] {
            let (scope, page) = (c.scope, p.id.clone());
            look::button(w, pane, name, move |w| {
                w.emit(
                    scope,
                    start,
                    Rc::new(StartLesson {
                        page: page.clone(),
                        assisted,
                    }),
                )
            });
        }
    }
    let text = w.node(
        pane,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let look = md_look(w);
    if p.body.len() <= INLINE_BYTES {
        show_text(w, text, &markdown::parse(&p.body), &look);
    } else {
        let (body, scope, shown) = (p.body.clone(), w.current_scope(), Rc::new(Cell::new(true)));
        let gone = shown.clone();
        w.on_cleanup(move |_| gone.set(false));
        w.job(
            move || markdown::parse(&body),
            move |w: &mut World, blocks| {
                if shown.get() {
                    w.within(scope, |w| show_text(w, text, &blocks, &look));
                }
            },
        );
    }
    for f in &p.foundations {
        if let Some(j) = c.book.pages.iter().position(|e| e.id == *f) {
            jump(w, pane, c, "Earlier idea", j);
        }
    }
    if let Some(j) = p
        .reference
        .as_ref()
        .and_then(|r| c.book.pages.iter().position(|e| e.id == *r))
    {
        jump(w, pane, c, "Related reference", j);
    }
    let links = book::links(&p.body);
    if !links.is_empty() {
        let row = look::column(w, pane, 2.0);
        for (words, destination) in links {
            link(w, row, c, &words, &destination);
        }
    }
    if p.habit {
        habit::panel(w, pane, c.item, c.scope, c.k.habit.clone());
    }
    scroll_keys(w, pane, text);
}

/// The page's text as rows: a column of blocks, or a virtual list for a long page.
fn show_text(w: &mut World, parent: NodeIdx, blocks: &[markdown::Block], look: &MdLook) {
    if blocks.len() <= SHORT_BLOCKS {
        w.markdown(
            parent,
            LayoutStyle::column().w(Sizing::Fill(1.0)),
            blocks,
            look,
            None,
        );
    } else {
        let blocks = w.signal(Arc::<[markdown::Block]>::from(blocks));
        w.markdown_list(
            parent,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(LONG_HEIGHT)),
            Visual::NONE,
            blocks,
            *look,
            None,
        );
    }
}

/// A button that opens entry `j`: `words` shown, the entry's title as its name and tooltip (I17).
fn jump(w: &mut World, pane: NodeIdx, c: &Ctx, words: &str, j: usize) {
    let title = c.book.pages[j].title.clone();
    let c1 = c.clone();
    let b = look::button(w, pane, words, move |w| c1.open(w, j));
    w.semantics(
        b,
        Semantics {
            role: Role::Button,
            name: Some(title.clone()),
            ..Default::default()
        },
    );
    look::tip(w, b, &title, false);
}

/// One link of the text (I18): an entry opens here; another Record's full view and the source
/// view are asked of the Program by a named event.
fn link(w: &mut World, parent: NodeIdx, c: &Ctx, words: &str, destination: &str) {
    let shown = if words.is_empty() { destination } else { words };
    match book::target(&c.book, destination) {
        Target::Entry(j) => {
            let c1 = c.clone();
            let b = look::button(w, parent, &format!("→ {shown}"), move |w| c1.open(w, j));
            look::tip(w, b, &c.book.pages[j].title, false);
        }
        Target::Record(reference) => {
            let (scope, name) = (c.scope, w.rt.event_name(OPEN_RECORD));
            let b = look::button(w, parent, &format!("→ {shown}"), move |w| {
                w.emit(scope, name, Rc::new(reference.clone()))
            });
            look::tip(w, b, "Open this Record", false);
        }
        Target::Source(address) => {
            let (scope, name) = (c.scope, w.rt.event_name(OPEN_REFERENCE));
            let tip = address.clone();
            let b = look::button(w, parent, &format!("→ {shown}"), move |w| {
                w.emit(scope, name, Rc::new(address.clone()))
            });
            look::tip(w, b, &tip, false);
        }
    }
}

/// I23: the page takes Tab focus; the arrows bring the next or the previous part of the page into
/// view, Page Up and Page Down six parts, Home and End its ends. (The wheel is the scroll
/// container's own.) The offset is the Stage's: a key asks for a part to be shown.
fn scroll_keys(w: &mut World, pane: NodeIdx, text: NodeIdx) {
    let at = Cell::new(0usize);
    look::on_key(w, pane, move |w: &mut World, _, key, _| {
        let step: isize = match key {
            keysym::DOWN => 1,
            keysym::UP => -1,
            keysym::PAGE_DOWN => 6,
            keysym::PAGE_UP => -6,
            keysym::HOME => isize::MIN,
            keysym::END => isize::MAX,
            _ => return false,
        };
        let mut stops: Vec<NodeIdx> = Vec::new();
        for n in w.rows.children(pane) {
            if n != text {
                stops.push(n);
                continue;
            }
            for column in w.rows.children(text) {
                let before = stops.len();
                stops.extend(w.rows.children(column));
                if stops.len() == before {
                    stops.push(column);
                }
            }
        }
        if stops.is_empty() {
            return true;
        }
        let last = stops.len() - 1;
        let next = match step {
            isize::MIN => 0,
            isize::MAX => last,
            s => at.get().min(last).saturating_add_signed(s).min(last),
        };
        at.set(next);
        w.scroll_into_view(stops[next], REVEAL);
        true
    });
}

/// I5, I20: "‹", "{n} / {N}" and "›" over the whole book, whatever the filter.
fn footer(w: &mut World, body: NodeIdx, c: &Ctx) {
    let row = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .gap(8.0)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    let total = c.book.pages.len();
    let step =
        |w: &mut World, row: NodeIdx, words: &'static str, name: &'static str, forward: bool| {
            let c1 = c.clone();
            let b = look::button(w, row, words, move |w| {
                let i = w.untrack(|w| w.read(c1.index));
                let to = if forward { i + 1 } else { i.wrapping_sub(1) };
                if to < c1.book.pages.len() {
                    c1.open(w, to);
                }
            });
            look::tip(w, b, name, false);
            let index = c.index;
            w.effect(move |w| {
                let i = w.read(index);
                let disabled = if forward { i + 1 >= total } else { i == 0 };
                w.untrack(|w| {
                    w.semantics(
                        b,
                        Semantics {
                            role: Role::Button,
                            name: Some(name.into()),
                            disabled,
                            ..Default::default()
                        },
                    )
                });
            });
        };
    step(w, row, "‹", "Previous chapter", false);
    w.node(
        row,
        NodeKind::Box,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let index = c.index;
    look::value_label(
        w,
        row,
        LayoutStyle::default(),
        look::BODY,
        look::INK,
        "Position",
        move |w| Arc::from(format!("{} / {total}", w.read(index) + 1)),
    );
    w.node(
        row,
        NodeKind::Box,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    step(w, row, "›", "Next chapter", true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_import_preview_hides_the_chapter_list_and_the_page() {
        let open = main_layout(false);
        assert_eq!(open.size[1], Sizing::Fill(1.0));
        let taken = main_layout(true);
        assert_eq!(
            taken.size[1],
            Sizing::Fixed(0.0),
            "no height while a preview takes the body"
        );
        assert_eq!(
            taken.overflow,
            [lince_content::style::Overflow::Clip; 2],
            "nothing of it drawn"
        );
        assert_eq!(
            (taken.dir, taken.gap),
            (open.dir, open.gap),
            "it comes back as it was"
        );
    }
}
