//! The ontology (O1–O83): Vocabularies (Linguas), concepts and their hierarchy, Record assertions,
//! terms and definitions, and Record history. Knowledge sources (O66–O71) are not built in this
//! round (DECISIONS B-31).
//!
//! **Data.** Each list is a live query ([`BoardQuery`]): Linguas, concepts (with `parents` and
//! `linguas` as Record ids), a subject's assertions (every assertion while none is chosen), a
//! concept's terms and definitions, a Record's history; Records are found by a search of at most
//! 12 rows. **Writes are shown at once:** renames, inclusions, parent links and term edits are field
//! writes (an overlay at once, reverted with its reason on refusal, `05f` §8); creations and
//! deletions are actions and Record deletions whose rows appear or leave at once. Nothing waits for
//! another change (O72 changed); every list is one continuous list (O78 changed) with a filter
//! (O79 changed); concepts show as a tree indented by depth (O45 changed).

use crate::kit;
use crate::outbox::{Action, Outbox, Outcome};
use crate::queries::BoardQuery;
use lince_content::bus::{FieldId, RecordId, Request, SubDemand, SubId, Value};
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use rustc_hash::FxHashSet;
use std::rc::Rc;
use std::sync::Arc;

mod knowledge;
mod more;

pub use knowledge::{EXAMPLE, KnowledgeChange, KnowledgeRead, MAX_SOURCES, STORAGE_LIMIT};
pub use more::{FEATURES, PACKAGE_TYPED, RESERVED};

/// The refusal for publishing Local or Lince (O29).
pub fn more_reserved() -> &'static str {
    RESERVED
}

pub const TABS: [&str; 6] = [
    "Vocabularies",
    "Concepts and hierarchy",
    "Record assertions",
    "Terms and translations",
    "Record history",
    "Knowledge sources",
];
pub const NAME_RULE: &str = "Enter a name of 1–256 characters";
pub const PERMANENT: &str = "The local Lingua is permanent";
pub const ACYCLIC: &str = "concept hierarchy must remain acyclic";
pub const CHOOSE_LINGUA: &str = "Choose a Vocabulary first";
pub const CHOOSE_CONCEPT: &str = "Choose an existing entry first";
pub const DEFINITION_RULE: &str = "Describe the meaning in 1–16384 bytes";
/// The ontology's named operations the tutorial sees (O81): checked before, reported after.
pub const OP_CREATE_LINGUA: &str = "create a vocabulary";
pub const OP_CREATE_CONCEPT: &str = "create a concept";
pub const OP_CONNECT_PARENT: &str = "connect a parent concept";
pub const OP_ASSERT: &str = "assert on a Record";
pub const OP_IDENTITY: &str = "set an identity";

/// The settings of an ontology item: eight consecutive subscriptions from `sub` (Linguas,
/// concepts, assertions, terms, definitions, history, and two Record searches).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OntologyDef {
    pub sub: SubId,
}

/// The view state kept apart from the rows; a selection is shared by every tab using it (O17).
pub struct State {
    pub tab: Signal<usize>,
    pub lingua: Signal<Option<RecordId>>,
    pub concept: Signal<Option<RecordId>>,
    pub parent: Signal<Option<RecordId>>,
    pub subject: Signal<Option<RecordId>>,
    pub object: Signal<Option<RecordId>>,
    pub term: Signal<Option<RecordId>>,
    pub history: Signal<Option<RecordId>>,
    /// The Organ a new Vocabulary or an adoption goes into (this Cell's at first).
    pub organ: Signal<Option<RecordId>>,
    pub status: Signal<Arc<str>>,
    pub preferred: Signal<bool>,
    pub personal: Signal<bool>,
    /// The page of the tab's list, 30 entries a page (O14, O22: "Previous", "Next").
    pub page: Signal<usize>,
    /// Linguas and concepts created here, shown until their rows arrive: (action, name).
    creating: Signal<Vec<(u64, Arc<str>)>>,
    /// Rows deleted here, hidden until the rows drop them.
    hidden: Signal<Vec<RecordId>>,
}

impl State {
    pub fn new(w: &mut World) -> State {
        State {
            tab: w.signal(0),
            lingua: w.signal(None),
            concept: w.signal(None),
            parent: w.signal(None),
            subject: w.signal(None),
            object: w.signal(None),
            term: w.signal(None),
            history: w.signal(None),
            organ: w.signal(None),
            status: w.signal(Arc::from(kit::tr(kit::Tr::LoadingOntology))),
            preferred: w.signal(false),
            personal: w.signal(false),
            page: w.signal(0),
            creating: w.signal(Vec::new()),
            hidden: w.signal(Vec::new()),
        }
    }
}

/// How a chooser row describes its entry.
type Describe = Rc<dyn Fn(&mut World, &O, RecordId) -> Arc<str>>;

struct O {
    item: lince_content::vocab::ItemId,
    st: Rc<State>,
    outbox: Rc<Outbox>,
    sub: SubId,
    f: [Option<FieldId>; 16],
}

const NAME: usize = 0;
const VISIBILITY: usize = 1;
const CONCEPTS: usize = 2;
const ORGANS: usize = 3;
const PERMANENT_F: usize = 4;
const PARENTS: usize = 5;
const LINGUAS: usize = 6;
const LANGUAGE: usize = 7;
const PREFERRED: usize = 8;
const PERSONAL: usize = 9;
const DEFINITION: usize = 10;
const REVISION: usize = 11;
const CREATED: usize = 12;
const HEAD: usize = 13;
const BODY: usize = 14;
const AMOUNT: usize = 15;
const FIELD_NAMES: [&str; 16] = [
    "name",
    "visibility",
    "concept_count",
    "organ_count",
    "permanent",
    "parents",
    "linguas",
    "language",
    "preferred",
    "personal",
    "definition",
    "revision",
    "created_at",
    "head",
    "body",
    "amount",
];

impl O {
    fn text(&self, w: &mut World, r: RecordId, k: usize) -> Arc<str> {
        self.f[k].map_or_else(|| Arc::from(""), |f| w.cell(r, f).display())
    }

    fn ids(&self, w: &mut World, r: RecordId, k: usize) -> Vec<RecordId> {
        match self.f[k].map(|f| w.cell(r, f)) {
            Some(Value::Ids(v)) => v.to_vec(),
            _ => Vec::new(),
        }
    }

    fn flag(&self, w: &mut World, r: RecordId, k: usize) -> bool {
        self.f[k].is_some_and(|f| w.cell(r, f) == Value::Bool(true))
    }

    /// The rows of subscription `sub + off`, without the ones deleted here.
    fn rows(&self, w: &mut World, off: u32) -> Vec<RecordId> {
        let sub = self.sub + off;
        let keys = w.sub_keys(sub);
        let hidden = w.get(self.st.hidden);
        let recs = w
            .store
            .subs
            .get(&sub)
            .map(|s| s.records.clone())
            .unwrap_or_default();
        keys.into_iter()
            .map(|k| recs.get(&k).copied().unwrap_or(k))
            .filter(|r| !hidden.contains(r))
            .collect()
    }

    fn subscribe(&self, w: &mut World, off: u32, q: Option<BoardQuery>, fields: &[usize]) {
        let sub = self.sub + off;
        if w.store.subs.remove(&sub).is_some() {
            w.store.out.push(Request::Unsubscribe { sub });
        }
        if let Some(q) = q {
            let ids: Vec<FieldId> = fields.iter().filter_map(|k| self.f[*k]).collect();
            w.subscribe(
                sub,
                q.to_query(),
                SubDemand {
                    live: true,
                    window: 0..u32::MAX,
                    fields: ids.into(),
                    keys_only: false,
                },
            );
        }
    }

    fn name_of(&self, w: &mut World, r: RecordId) -> Arc<str> {
        let n = self.text(w, r, NAME);
        if n.is_empty() {
            Arc::from(format!("#{r}"))
        } else {
            n
        }
    }
}

/// The concept tree (O45 changed): roots by name, each child under every parent, indented by
/// depth; a concept under a second parent is marked "also under …".
fn tree(o: &O, w: &mut World, concepts: &[RecordId]) -> Vec<(RecordId, u32, Option<RecordId>)> {
    let set: FxHashSet<RecordId> = concepts.iter().copied().collect();
    let mut named: Vec<(Arc<str>, RecordId, Vec<RecordId>)> = concepts
        .iter()
        .map(|&r| {
            (
                o.name_of(w, r),
                r,
                o.ids(w, r, PARENTS)
                    .into_iter()
                    .filter(|p| set.contains(p))
                    .collect(),
            )
        })
        .collect();
    named.sort();
    let mut out = Vec::new();
    let mut placed: FxHashSet<RecordId> = FxHashSet::default();
    fn walk(
        named: &[(Arc<str>, RecordId, Vec<RecordId>)],
        r: RecordId,
        depth: u32,
        path: &mut Vec<RecordId>,
        placed: &mut FxHashSet<RecordId>,
        out: &mut Vec<(RecordId, u32, Option<RecordId>)>,
    ) {
        let first = placed.insert(r);
        let also = if first { None } else { path.last().copied() };
        out.push((r, depth, also));
        if !first || out.len() > 20_000 {
            return;
        }
        path.push(r);
        for (_, c, ps) in named {
            if ps.contains(&r) && !path.contains(c) {
                walk(named, *c, depth + 1, path, placed, out);
            }
        }
        path.pop();
    }
    for (_, r, ps) in &named {
        if ps.is_empty() {
            walk(&named, *r, 0, &mut Vec::new(), &mut placed, &mut out);
        }
    }
    for (_, r, _) in &named {
        if !placed.contains(r) {
            walk(&named, *r, 0, &mut Vec::new(), &mut placed, &mut out);
        }
    }
    out
}

/// Whether connecting `concept` under `parent` would make a cycle (O43).
fn makes_cycle(o: &O, w: &mut World, concept: RecordId, parent: RecordId) -> bool {
    let mut stack = vec![parent];
    let mut seen = FxHashSet::default();
    while let Some(x) = stack.pop() {
        if x == concept {
            return true;
        }
        if seen.insert(x) {
            stack.extend(o.ids(w, x, PARENTS));
        }
    }
    false
}

/// The ontology's rows under the item's root.
pub fn ontology(
    w: &mut World,
    item: lince_content::vocab::ItemId,
    root: NodeIdx,
    def: OntologyDef,
    st: Rc<State>,
    outbox: Rc<Outbox>,
) {
    let f = FIELD_NAMES.map(|n| w.schema.id(n));
    let o = Rc::new(O {
        item,
        st,
        outbox,
        sub: def.sub,
        f,
    });
    o.subscribe(
        w,
        0,
        Some(BoardQuery::Linguas),
        &[NAME, VISIBILITY, CONCEPTS, ORGANS, PERMANENT_F],
    );
    o.subscribe(w, 1, Some(BoardQuery::Concepts), &[NAME, PARENTS, LINGUAS]);
    catalog(w, &o);
    let o2 = o.clone();
    let picked = std::cell::Cell::new(false);
    w.effect(move |w| {
        if picked.get() {
            return;
        }
        let rows = o2.rows(w, CATALOG);
        if let Some(r) = rows.into_iter().find(|r| o2.flag(w, *r, PERMANENT_F)) {
            picked.set(true);
            w.untrack(|w| {
                if w.peek(o2.st.organ).flatten().is_none() {
                    w.set(o2.st.organ, Some(r));
                }
            });
        }
    });
    let o2 = o.clone();
    let picked = std::cell::Cell::new(false);
    w.effect(move |w| {
        if picked.get() {
            return;
        }
        let rows = o2.rows(w, 0);
        if let Some(r) = rows.into_iter().find(|r| o2.flag(w, *r, PERMANENT_F)) {
            picked.set(true);
            w.untrack(|w| {
                if w.peek(o2.st.lingua).flatten().is_none() {
                    w.set(o2.st.lingua, Some(r));
                }
            });
        }
    });
    let col = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(10.0)
            .gap(8.0)
            .clip(),
        lince_controls::look::sand_visual(),
    );
    let title = kit::tr(kit::Tr::Ontology);
    let t = w.label(
        col,
        LayoutStyle::default(),
        kit::text(20.0, kit::INK),
        title,
    );
    w.semantics(
        t,
        Semantics {
            role: Role::Label,
            name: Some(title.into()),
            ..Default::default()
        },
    );
    let tabs = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.0))
            .gaps(8.0, 6.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    for (i, t) in TABS.iter().enumerate() {
        let t = kit::tr_text(t);
        let o2 = o.clone();
        let b = panel_button(w, tabs, t, move |w| w.set(o2.st.tab, i));
        let o3 = o.clone();
        w.effect(move |w| {
            let on = w.get(o3.st.tab) == i;
            w.set_visual(
                b,
                Visual {
                    fill: if on { kit::ACCENT } else { 0 },
                    ..kit::button_visual()
                },
            );
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(t.into()),
                    checked: Some(on),
                    ..Default::default()
                },
            );
        });
    }
    let o2 = o.clone();
    panel_button(w, tabs, kit::tr(kit::Tr::Refresh), move |w| {
        o2.subscribe(
            w,
            0,
            Some(BoardQuery::Linguas),
            &[NAME, VISIBILITY, CONCEPTS, ORGANS, PERMANENT_F],
        );
        o2.subscribe(w, 1, Some(BoardQuery::Concepts), &[NAME, PARENTS, LINGUAS]);
        catalog(w, &o2);
        say(w, &o2, REFRESHING);
    });
    let o2 = o.clone();
    kit::status(w, col, move |w| {
        let loaded = [0u32, 1]
            .iter()
            .all(|k| w.store.subs.get(&(o2.sub + k)).is_some_and(|s| s.rev > 0));
        let _ = (w.sub_keys(o2.sub), w.sub_keys(o2.sub + 1));
        let m = w.get(o2.st.status);
        if (&*m == kit::tr(kit::Tr::LoadingOntology) || &*m == REFRESHING) && loaded {
            Arc::from("Live")
        } else {
            m
        }
    });
    receipts(w, &o);
    let body = w.node(
        col,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(8.0)
            .scroll_y(),
        Visual::NONE,
    );
    let nav = panel_row(w, col);
    let o2 = o.clone();
    panel_button(w, nav, kit::tr(kit::Tr::Previous), move |w| {
        let p = w.peek(o2.st.page).unwrap_or(0);
        w.set(o2.st.page, p.saturating_sub(1));
    });
    let o2 = o.clone();
    panel_button(w, nav, kit::tr(kit::Tr::Next), move |w| {
        let p = w.peek(o2.st.page).unwrap_or(0);
        w.set(o2.st.page, p + 1);
    });
    let o2 = o.clone();
    w.effect(move |w| {
        let _ = w.get(o2.st.tab);
        w.untrack(|w| w.set(o2.st.page, 0));
    });
    let o2 = o.clone();
    w.effect(move |w| match w.get(o2.st.tab) {
        0 => vocabularies(w, body, &o2),
        1 => concepts(w, body, &o2),
        2 => assertions(w, body, &o2),
        3 => terms(w, body, &o2),
        4 => history(w, body, &o2),
        _ => knowledge::knowledge(w, body, &o2),
    });
}

/// A row of the product's Sand panels: wrapping, 8 px between controls and 6 px between lines,
/// centred on each line.
pub(crate) fn panel_row(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.0))
            .gaps(8.0, 6.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    )
}

/// The product's field: its 13 px caption above its one-line editor; the editor is returned.
pub(crate) fn field(w: &mut World, parent: NodeIdx, caption: &str, max_chars: usize) -> NodeIdx {
    let col = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(8.0),
        Visual::NONE,
    );
    kit::label(w, col, 13.0, kit::INK, caption);
    kit::input(w, col, caption, max_chars)
}

/// Entries per page of a list (O22).
const PAGE: usize = 30;

/// A panel button named by its own (changing) text.
fn panel_text_button(
    w: &mut World,
    parent: NodeIdx,
    label: impl FnMut(&mut World) -> Arc<str> + 'static,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            min: [0.0, 30.0],
            ..kit::pad_xy(
                LayoutStyle::row().align(Align::Start, Align::Centre),
                8.0,
                5.0,
            )
        },
        kit::button_visual(),
    );
    w.bound_label(b, LayoutStyle::default(), kit::text(14.0, kit::INK), label);
    lince_controls::look::make_button(w, b, None, f);
    b
}

/// The status while "Refresh" waits for the catalogs (O10).
const REFRESHING: &str = "Refreshing…";

/// A button of the product's Sand panels: bordered, 8 × 5 px padding, at least 30 px tall, a 14 px
/// label.
pub(crate) fn panel_button(
    w: &mut World,
    parent: NodeIdx,
    s: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            min: [0.0, 30.0],
            ..kit::pad_xy(
                LayoutStyle::row().align(Align::Start, Align::Centre),
                8.0,
                5.0,
            )
        },
        kit::button_visual(),
    );
    w.label(b, LayoutStyle::default(), kit::text(14.0, kit::INK), s);
    lince_controls::look::make_button(w, b, Some(s.into()), f);
    b
}

fn say(w: &mut World, o: &O, m: &str) {
    w.set(o.st.status, Arc::from(m));
}

/// A list of rows that choose `target` when pressed, in pages of thirty, as the product's (no
/// filter: the rebuild's filter field is gone again).
fn chooser_list(
    w: &mut World,
    parent: NodeIdx,
    o: &Rc<O>,
    name: &str,
    rows: Memo<Vec<RecordId>>,
    target: Signal<Option<RecordId>>,
    describe: Describe,
) {
    let shown = rows;
    let page = paged(w, o, shown);
    let count = w.bound_label(
        parent,
        LayoutStyle::default(),
        kit::text(12.0, kit::INK),
        move |w| {
            let (n, p) = (w.read(shown).len(), w.read(page));
            format!("{n} entries · page {}", p + 1).into()
        },
    );
    w.semantics(
        count,
        Semantics {
            role: Role::Label,
            name: Some(format!("{name} count").into()),
            ..Default::default()
        },
    );
    let list = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    let o3 = o.clone();
    w.effect(move |w| {
        let all = w.read(shown);
        let p = w.read(page);
        for r in all.into_iter().skip(p * PAGE).take(PAGE) {
            let row = w.node(
                list,
                NodeKind::Box,
                LayoutStyle {
                    padding: [0.0, 0.0, 0.0, 8.0],
                    ..LayoutStyle::column().w(Sizing::Fill(1.0)).gap(8.0)
                },
                Visual::NONE,
            );
            let (o4, o5) = (o3.clone(), o3.clone());
            let b = panel_text_button(
                w,
                row,
                move |w| o4.name_of(w, r),
                move |w| w.set(target, Some(r)),
            );
            let d = describe.clone();
            let desc = w.bound_label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                kit::text(12.0, kit::INK),
                move |w| d(w, &o5, r),
            );
            w.semantics(
                desc,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
            w.effect(move |w| {
                let sel = w.get(target) == Some(r);
                w.set_visual(
                    b,
                    Visual {
                        fill: if sel { kit::ACCENT } else { 0 },
                        ..kit::button_visual()
                    },
                );
            });
        }
    });
}

/// The page of `rows` shown: the tab's page, at most the last one.
fn paged(w: &mut World, o: &Rc<O>, rows: Memo<Vec<RecordId>>) -> Memo<usize> {
    let page = o.st.page;
    w.memo(move |w| {
        let n = w.read(rows).len();
        w.get(page).min(n.saturating_sub(1) / PAGE)
    })
}

/// What a chooser offers, as the product's choosers: a catalog's entries by name.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    /// The Vocabularies (Linguas).
    Linguas,
    /// The concepts.
    Concepts,
    /// Every Record, by title.
    Records,
    /// The Records that are Organs.
    Organs,
    /// "No object — tag", then every Record.
    Objects,
}

/// The subscription of the Record catalog (the ontology's sixth; the seventh is unused).
const CATALOG: u32 = 6;
/// The first choice of the object chooser: no object, a tag.
const NO_OBJECT: &str = "No object — tag";

impl O {
    /// A Record's title, else its slug, else its id.
    fn record_name(&self, w: &mut World, r: RecordId) -> Arc<str> {
        let field = |w: &mut World, n: &str| {
            w.schema
                .id(n)
                .map(|f| w.cell(r, f).display())
                .unwrap_or_default()
        };
        let h = field(w, "head");
        if !h.is_empty() {
            return h;
        }
        let s = field(w, "slug");
        if s.is_empty() {
            Arc::from(format!("#{r}"))
        } else {
            s
        }
    }

    /// The entries a chooser offers, in order (`None`: "No object — tag").
    fn choices(&self, w: &mut World, source: Source) -> Vec<Option<RecordId>> {
        match source {
            Source::Linguas => self.rows(w, 0).into_iter().map(Some).collect(),
            Source::Concepts => self.rows(w, 1).into_iter().map(Some).collect(),
            Source::Records => self.rows(w, CATALOG).into_iter().map(Some).collect(),
            Source::Organs => {
                let kind = w.schema.id("kind");
                self.rows(w, CATALOG)
                    .into_iter()
                    .filter(|r| kind.is_some_and(|f| &*w.cell(*r, f).display() == "organ"))
                    .map(Some)
                    .collect()
            }
            Source::Objects => std::iter::once(None)
                .chain(self.rows(w, CATALOG).into_iter().map(Some))
                .collect(),
        }
    }

    fn choice_name(&self, w: &mut World, source: Source, r: Option<RecordId>) -> Arc<str> {
        match (source, r) {
            (_, None) => Arc::from(NO_OBJECT),
            (Source::Linguas | Source::Concepts, Some(r)) => self.name_of(w, r),
            (_, Some(r)) => self.record_name(w, r),
        }
    }
}

/// The product's chooser: its 13 px caption above a dropdown of `source`'s entries by name, thirty
/// a page, showing and setting `target` ("Choose…" while none is; the object chooser shows "No
/// object — tag" then). Past thirty entries, "Previous choices", "a–b of N" and "Next choices"
/// under it.
fn chooser(
    w: &mut World,
    body: NodeIdx,
    o: &Rc<O>,
    caption: &'static str,
    source: Source,
    target: Signal<Option<RecordId>>,
) {
    kit::label(w, body, 13.0, kit::INK, caption);
    let holder = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(8.0),
        Visual::NONE,
    );
    let o2 = o.clone();
    let entries = w.memo(move |w| o2.choices(w, source));
    let page: Signal<usize> = w.signal(0);
    let shown = w.memo(move |w| {
        let n = w.read(entries).len();
        w.get(page).min(n.saturating_sub(1) / PAGE)
    });
    let in_page = move |w: &mut World| -> Vec<Option<RecordId>> {
        let p = w.read(shown);
        w.read(entries)
            .into_iter()
            .skip(p * PAGE)
            .take(PAGE)
            .collect()
    };
    let o3 = o.clone();
    let placeholder = if source == Source::Objects {
        NO_OBJECT
    } else {
        "Choose…"
    };
    lince_controls::dropdown::dropdown(
        w,
        holder,
        lince_controls::dropdown::DropdownDef {
            name: caption,
            placeholder,
        },
        move |w| {
            in_page(w)
                .into_iter()
                .map(|r| o3.choice_name(w, source, r))
                .collect()
        },
        move |w| {
            let t = w.get(target);
            if t.is_none() && source != Source::Objects {
                return None;
            }
            in_page(w).iter().position(|r| *r == t)
        },
        move |w, i| {
            if let Some(r) = w.untrack(|w| in_page(w)).get(i).copied() {
                w.set(target, r);
            }
        },
    );
    w.effect(move |w| {
        let t = w.get(target);
        let at = w.read(entries).iter().position(|r| *r == t);
        if let Some(i) = at {
            w.untrack(|w| w.set(page, i / PAGE));
        }
    });
    let many = w.memo(move |w| w.read(entries).len() > PAGE);
    w.effect(move |w| {
        if !w.read(many) {
            return;
        }
        let nav = panel_row(w, holder);
        panel_button(w, nav, "Previous choices", move |w| {
            let p = w.untrack(|w| w.read(shown));
            w.set(page, p.saturating_sub(1));
        });
        kit::value_label(
            w,
            nav,
            LayoutStyle::default(),
            12.0,
            kit::INK,
            &format!("{caption} choices"),
            move |w| {
                let (n, p) = (w.read(entries).len(), w.read(shown));
                format!("{}–{} of {n}", p * PAGE + 1, ((p + 1) * PAGE).min(n)).into()
            },
        );
        panel_button(w, nav, "Next choices", move |w| {
            let p = w.untrack(|w| w.read(shown));
            w.set(page, p + 1);
        });
    });
}

/// The name field shared by create and rename.
fn name_field(w: &mut World, parent: NodeIdx) -> NodeIdx {
    crate::ontology::field(w, parent, "Name (for create or rename)", 256)
}

fn valid_name(s: &str) -> bool {
    let n = s.chars().count();
    (1..=256).contains(&n) && !s.chars().any(char::is_control)
}

/// Vocabularies (O21–O26).
fn vocabularies(w: &mut World, body: NodeIdx, o: &Rc<O>) {
    chooser(w, body, o, "Vocabulary", Source::Linguas, o.st.lingua);
    let name = name_field(w, body);
    chooser(
        w,
        body,
        o,
        "Organ (create or adopt into)",
        Source::Organs,
        o.st.organ,
    );
    kit::label(
        w,
        body,
        12.0,
        kit::INK,
        "New Vocabularies are private. Publish a saved collection to share it.",
    );
    let row = crate::ontology::panel_row(w, body);
    let o2 = o.clone();
    kit::button(w, row, "Create", move |w| {
        let n = kit::field_text(w, name);
        if !valid_name(&n) {
            return say(w, &o2, NAME_RULE);
        }
        if !w.operation_allowed(OP_CREATE_LINGUA) {
            return;
        }
        let organ = w.peek(o2.st.organ).flatten();
        let a = o2.outbox.send(
            w,
            Action::CreateLingua {
                name: n.as_str().into(),
                organ,
            },
        );
        w.report_operation(o2.item, OP_CREATE_LINGUA);
        let mut c = w.peek(o2.st.creating).unwrap_or_default();
        c.push((a, n.as_str().into()));
        w.set(o2.st.creating, c);
        say(w, &o2, "Saved");
    });
    let o2 = o.clone();
    kit::button(w, row, "Rename selected", move |w| {
        let (n, Some(l)) = (kit::field_text(w, name), w.peek(o2.st.lingua).flatten()) else {
            return say(w, &o2, CHOOSE_CONCEPT);
        };
        if !valid_name(&n) {
            return say(w, &o2, NAME_RULE);
        }
        if let Some(f) = o2.f[NAME] {
            w.mutate(l, f, Value::Text(n.as_str().into()));
        }
        say(w, &o2, "Saved");
    });
    let o2 = o.clone();
    kit::button(w, row, "Delete selected", move |w| {
        let Some(l) = w.peek(o2.st.lingua).flatten() else {
            return say(w, &o2, CHOOSE_CONCEPT);
        };
        if w.untrack(|w| o2.flag(w, l, PERMANENT_F)) {
            return say(w, &o2, PERMANENT);
        }
        hide(w, &o2, l);
        w.set(o2.st.lingua, None);
    });
    more::publishing(w, body, o);
    pending(w, body, o);
    let o2 = o.clone();
    let rows = w.memo(move |w| o2.rows(w, 0));
    let describe: Describe = Rc::new(|w, o, r| {
        let vis = o.text(w, r, VISIBILITY);
        let vis = if vis.is_empty() {
            Arc::from("private")
        } else {
            vis
        };
        let (c, g) = (o.text(w, r, CONCEPTS), o.text(w, r, ORGANS));
        let mut s = format!(
            "{vis} · {} concepts · {} Organs",
            if c.is_empty() { "0" } else { &c },
            if g.is_empty() { "0" } else { &g }
        );
        if o.flag(w, r, PERMANENT_F) {
            s.push_str(" · permanent");
        }
        s.into()
    });
    chooser_list(w, body, o, "vocabularies", rows, o.st.lingua, describe);
}

/// Concepts and the hierarchy (O37–O45).
fn concepts(w: &mut World, body: NodeIdx, o: &Rc<O>) {
    chooser(w, body, o, "Vocabulary", Source::Linguas, o.st.lingua);
    chooser(w, body, o, "Concept", Source::Concepts, o.st.concept);
    let name = name_field(w, body);
    let row = crate::ontology::panel_row(w, body);
    let o2 = o.clone();
    kit::button(w, row, "Create", move |w| {
        let n = kit::field_text(w, name);
        if !valid_name(&n) {
            return say(w, &o2, NAME_RULE);
        }
        let Some(l) = w.peek(o2.st.lingua).flatten() else {
            return say(w, &o2, CHOOSE_LINGUA);
        };
        if !w.operation_allowed(OP_CREATE_CONCEPT) {
            return;
        }
        let a = o2.outbox.send(
            w,
            Action::CreateConcept {
                lingua: l,
                name: n.as_str().into(),
            },
        );
        w.report_operation(o2.item, OP_CREATE_CONCEPT);
        let mut c = w.peek(o2.st.creating).unwrap_or_default();
        c.push((a, n.as_str().into()));
        w.set(o2.st.creating, c);
        say(w, &o2, "Saved");
    });
    let o2 = o.clone();
    kit::button(w, row, "Rename selected", move |w| {
        let (n, Some(c)) = (kit::field_text(w, name), w.peek(o2.st.concept).flatten()) else {
            return say(w, &o2, CHOOSE_CONCEPT);
        };
        if !valid_name(&n) {
            return say(w, &o2, NAME_RULE);
        }
        if let Some(f) = o2.f[NAME] {
            w.mutate(c, f, Value::Text(n.as_str().into()));
        }
        say(w, &o2, "Saved");
    });
    let o2 = o.clone();
    kit::button(w, row, "Delete selected", move |w| {
        let Some(c) = w.peek(o2.st.concept).flatten() else {
            return say(w, &o2, CHOOSE_CONCEPT);
        };
        hide(w, &o2, c);
        w.set(o2.st.concept, None);
    });
    let links = crate::ontology::panel_row(w, body);
    for (label, include) in [("Include in Lingua", true), ("Remove from Lingua", false)] {
        let o2 = o.clone();
        kit::button(w, links, label, move |w| {
            let (Some(c), Some(l)) = (
                w.peek(o2.st.concept).flatten(),
                w.peek(o2.st.lingua).flatten(),
            ) else {
                return say(w, &o2, CHOOSE_CONCEPT);
            };
            let mut v = w.untrack(|w| o2.ids(w, c, LINGUAS));
            v.retain(|x| *x != l);
            if include {
                v.push(l);
            }
            if let Some(f) = o2.f[LINGUAS] {
                w.mutate(c, f, Value::Ids(v.into()));
            }
            say(w, &o2, "Saved");
        });
    }
    chooser(
        w,
        body,
        o,
        "Parent concept (selected concept is a…)",
        Source::Concepts,
        o.st.parent,
    );
    let hierarchy = crate::ontology::panel_row(w, body);
    for (label, connect) in [("Connect parent", true), ("Disconnect parent", false)] {
        let o2 = o.clone();
        kit::button(w, hierarchy, label, move |w| {
            let (Some(c), Some(p)) = (
                w.peek(o2.st.concept).flatten(),
                w.peek(o2.st.parent).flatten(),
            ) else {
                return say(w, &o2, CHOOSE_CONCEPT);
            };
            if connect && w.untrack(|w| makes_cycle(&o2, w, c, p)) {
                return say(w, &o2, ACYCLIC);
            }
            if connect && !w.operation_allowed(OP_CONNECT_PARENT) {
                return;
            }
            let mut v = w.untrack(|w| o2.ids(w, c, PARENTS));
            v.retain(|x| *x != p);
            if connect {
                v.push(p);
            }
            if let Some(f) = o2.f[PARENTS] {
                w.mutate(c, f, Value::Ids(v.into()));
            }
            if connect {
                w.report_operation(o2.item, OP_CONNECT_PARENT);
            }
            say(w, &o2, "Saved");
        });
    }
    pending(w, body, o);
    let o2 = o.clone();
    let shape = w.memo(move |w| {
        let rows = o2.rows(w, 1);
        tree(&o2, w, &rows)
    });
    let o3 = o.clone();
    let rows = w.memo(move |w| w.read(shape).into_iter().map(|x| x.0).collect::<Vec<_>>());
    let describe: Describe = Rc::new(move |w, o, r| {
        let depth = w
            .read(shape)
            .into_iter()
            .find(|x| x.0 == r)
            .map_or(0, |x| x.1);
        let parents: Vec<String> = o
            .ids(w, r, PARENTS)
            .into_iter()
            .map(|p| o.name_of(w, p).to_string())
            .collect();
        let linguas: Vec<String> = o
            .ids(w, r, LINGUAS)
            .into_iter()
            .map(|l| o.name_of(w, l).to_string())
            .collect();
        let indent = "  ".repeat(depth as usize);
        let what = if parents.is_empty() {
            "Root concept".to_string()
        } else {
            format!("Is a {}", parents.join(", "))
        };
        format!("{indent}{what} · Linguas: {}", linguas.join(", ")).into()
    });
    let _ = &o3;
    chooser_list(w, body, o, "concepts", rows, o.st.concept, describe);
}

/// Record assertions (O46–O50): the subject's assertions, or every one while none is chosen.
fn assertions(w: &mut World, body: NodeIdx, o: &Rc<O>) {
    chooser(w, body, o, "Subject Record", Source::Records, o.st.subject);
    chooser(
        w,
        body,
        o,
        "Predicate concept",
        Source::Concepts,
        o.st.concept,
    );
    chooser(
        w,
        body,
        o,
        "Object Record (optional for tags)",
        Source::Objects,
        o.st.object,
    );
    let row = crate::ontology::panel_row(w, body);
    let o2 = o.clone();
    kit::button(w, row, "Assert", move |w| {
        let (Some(s), Some(c)) = (
            w.peek(o2.st.subject).flatten(),
            w.peek(o2.st.concept).flatten(),
        ) else {
            return say(w, &o2, CHOOSE_CONCEPT);
        };
        let concept = w.untrack(|w| o2.name_of(w, c));
        let target = w
            .peek(o2.st.object)
            .flatten()
            .map(|r| Arc::from(format!("#{r}")));
        if !w.operation_allowed(OP_ASSERT) {
            return;
        }
        o2.outbox.send(
            w,
            Action::Assert {
                record: s,
                concept,
                pinned: None,
                target,
                address: None,
                amount: None,
                unit: None,
            },
        );
        w.report_operation(o2.item, OP_ASSERT);
        say(w, &o2, "Saved");
    });
    let o2 = o.clone();
    kit::button(w, row, "Set identity", move |w| {
        let (Some(s), Some(c)) = (
            w.peek(o2.st.subject).flatten(),
            w.peek(o2.st.concept).flatten(),
        ) else {
            return say(w, &o2, CHOOSE_CONCEPT);
        };
        if !w.operation_allowed(OP_IDENTITY) {
            return;
        }
        o2.outbox.send(
            w,
            Action::SetIdentity {
                record: s,
                concept: c,
            },
        );
        w.report_operation(o2.item, OP_IDENTITY);
        say(w, &o2, "Saved");
    });
    kit::label(
        w,
        body,
        12.0,
        kit::INK,
        "Set identity uses only the subject and concept.",
    );
    let o2 = o.clone();
    w.effect(move |w| {
        let q = match w.get(o2.st.subject) {
            Some(r) => BoardQuery::Assertions { record: r },
            None => BoardQuery::AllAssertions,
        };
        w.untrack(|w| o2.subscribe(w, 2, Some(q), &[]));
    });
    let o2 = o.clone();
    let rows = w.memo(move |w| o2.rows(w, 2));
    let page = paged(w, o, rows);
    let list = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(8.0),
        Visual::NONE,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("assertions".into()),
            ..Default::default()
        },
    );
    let o3 = o.clone();
    w.effect(move |w| {
        let all = w.read(rows);
        let p = w.read(page);
        for r0 in all.into_iter().skip(p * PAGE).take(PAGE) {
            let row = w.node(
                list,
                NodeKind::Box,
                LayoutStyle::wrap()
                    .w(Sizing::Fill(1.0))
                    .gaps(8.0, 6.0)
                    .align(Align::Start, Align::Centre),
                Visual::NONE,
            );
            let at = move |_: &mut World| Some(r0);
            let ids = |w: &World, n: &str| w.schema.id(n);
            let (pred, target, amount) = (ids(w, "predicate"), ids(w, "target"), ids(w, "amount"));
            let label = w.bound_label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                kit::text(13.0, kit::INK),
                move |w| {
                    let Some(r) = at(w) else { return Arc::from("") };
                    let t = |w: &mut World, f: Option<FieldId>| {
                        f.map(|f| w.cell(r, f).display()).unwrap_or_default()
                    };
                    let (p, tg, q) = (t(w, pred), t(w, target), t(w, amount));
                    let mut s = format!("@{p}");
                    if !tg.is_empty() {
                        s.push_str(&format!(" [{tg}]"));
                    }
                    if !q.is_empty() {
                        s.push_str(&format!(": {q}"));
                    }
                    s.into()
                },
            );
            w.semantics(
                label,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
            let o4 = o3.clone();
            kit::button(w, row, "Retract", move |w| {
                let Some(r) = w.untrack(|w| at(w)) else {
                    return say(w, &o4, "This assertion is no longer available");
                };
                let subject = w.peek(o4.st.subject).flatten().unwrap_or(r);
                o4.outbox.send(
                    w,
                    Action::Retract {
                        record: subject,
                        assertion: r,
                    },
                );
                hide(w, &o4, r);
            });
        }
    });
}

/// Asks for every Record (the Record and Organ choosers' catalog), as the product's fourth
/// catalog.
fn catalog(w: &mut World, o: &O) {
    let sub = o.sub + CATALOG;
    if w.store.subs.remove(&sub).is_some() {
        w.store.out.push(Request::Unsubscribe { sub });
    }
    let ids: Vec<FieldId> = ["head", "slug", "kind", "permanent"]
        .iter()
        .filter_map(|n| w.schema.id(n))
        .collect();
    w.subscribe(
        sub,
        BoardQuery::RecordCatalog.to_query(),
        SubDemand {
            live: true,
            window: 0..u32::MAX,
            fields: ids.into(),
            keys_only: false,
        },
    );
}

/// Terms and definitions of the chosen concept (O51–O61).
fn terms(w: &mut World, body: NodeIdx, o: &Rc<O>) {
    let o2 = o.clone();
    w.effect(move |w| {
        let c = w.get(o2.st.concept);
        w.untrack(|w| {
            o2.subscribe(
                w,
                3,
                c.map(|concept| BoardQuery::Terms { concept }),
                &[NAME, LANGUAGE, PREFERRED, PERSONAL],
            );
            o2.subscribe(
                w,
                4,
                c.map(|concept| BoardQuery::Definitions { concept }),
                &[DEFINITION, REVISION, CREATED],
            );
        });
    });
    let inspect = more::context(w, body, o);
    chooser(
        w,
        body,
        o,
        "Source Vocabulary (Lingua)",
        Source::Linguas,
        o.st.lingua,
    );
    chooser(w, body, o, "Stable Concept", Source::Concepts, o.st.concept);
    let term = crate::ontology::field(w, body, kit::tr(kit::Tr::TermName), 256);
    let lang = crate::ontology::field(w, body, kit::tr(kit::Tr::LanguageTag), 63);
    kit::label(
        w,
        body,
        13.0,
        kit::INK,
        kit::tr(kit::Tr::VocabularyLanguageHelp),
    );
    let def = crate::ontology::field(w, body, kit::tr(kit::Tr::DefinitionNew), 16_384);
    let acts = crate::ontology::panel_row(w, body);
    more::create_meaning(w, acts, o, term, lang, def);
    let o2 = o.clone();
    kit::button(w, acts, kit::tr(kit::Tr::ReviseDefinition), move |w| {
        let Some(c) = w.peek(o2.st.concept).flatten() else {
            return say(w, &o2, CHOOSE_CONCEPT);
        };
        let d = kit::field_text(w, def);
        if d.is_empty() || d.len() > 16_384 {
            return say(w, &o2, DEFINITION_RULE);
        }
        o2.outbox.send(
            w,
            Action::ReviseDefinition {
                concept: c,
                definition: d.as_str().into(),
            },
        );
        say(w, &o2, "Saved");
    });
    more::inspect_meaning(w, acts, o, inspect);
    let o2 = o.clone();
    kit::button(w, acts, kit::tr(kit::Tr::AddAlternative), move |w| {
        let Some(c) = w.peek(o2.st.concept).flatten() else {
            return say(w, &o2, CHOOSE_CONCEPT);
        };
        let (n, l) = (
            kit::field_text(w, term),
            kit::field_text(w, lang).to_lowercase(),
        );
        if !valid_name(&n) {
            return say(w, &o2, NAME_RULE);
        }
        if l.len() > 63
            || l.split('-').any(|t| {
                !l.is_empty()
                    && (t.is_empty()
                        || t.len() > 8
                        || !t.bytes().all(|b| b.is_ascii_alphanumeric()))
            })
        {
            return say(
                w,
                &o2,
                "Choose a language tag such as en, pt-BR or el-Latn, or leave it empty for all languages",
            );
        }
        let (preferred, personal) = (
            w.peek(o2.st.preferred).unwrap_or(false),
            w.peek(o2.st.personal).unwrap_or(false),
        );
        o2.outbox.send(
            w,
            Action::AddTerm {
                concept: c,
                name: n.as_str().into(),
                language: l.as_str().into(),
                preferred,
                personal,
            },
        );
        say(w, &o2, "Saved");
    });
    let o2 = o.clone();
    kit::button(w, acts, kit::tr(kit::Tr::EditTerm), move |w| {
        let Some(t) = w.peek(o2.st.term).flatten() else {
            return say(w, &o2, "Choose a term of the selected Concept");
        };
        let (n, l) = (
            kit::field_text(w, term),
            kit::field_text(w, lang).to_lowercase(),
        );
        if !valid_name(&n) {
            return say(w, &o2, NAME_RULE);
        }
        if let (Some(fname), Some(flang)) = (o2.f[NAME], o2.f[LANGUAGE]) {
            w.mutate(t, fname, Value::Text(n.as_str().into()));
            w.mutate(t, flang, Value::Text(l.as_str().into()));
        }
        say(w, &o2, "Saved");
    });
    let o2 = o.clone();
    kit::button(w, acts, kit::tr(kit::Tr::RemoveTerm), move |w| {
        let Some(t) = w.peek(o2.st.term).flatten() else {
            return say(w, &o2, "Choose a term of the selected Concept");
        };
        hide(w, &o2, t);
        w.set(o2.st.term, None);
    });
    for (label, preferred) in [
        (kit::tr(kit::Tr::PreferredTerm), true),
        (kit::tr(kit::Tr::PersonalTerm), false),
    ] {
        let o2 = o.clone();
        let b = kit::button(w, acts, label, move |w| {
            let s = if preferred {
                o2.st.preferred
            } else {
                o2.st.personal
            };
            let v = w.peek(s).unwrap_or(false);
            w.set(s, !v);
            let p = if w.peek(o2.st.preferred).unwrap_or(false) {
                "preferred"
            } else {
                "alternative"
            };
            let s = if w.peek(o2.st.personal).unwrap_or(false) {
                "personal (signed-in Person)"
            } else {
                "shared on this Lince"
            };
            say(w, &o2, &format!("New term: {p} · {s}"));
        });
        let o2 = o.clone();
        w.effect(move |w| {
            let on = w.get(if preferred {
                o2.st.preferred
            } else {
                o2.st.personal
            });
            w.semantics(
                b,
                Semantics {
                    role: Role::Button,
                    name: Some(label.into()),
                    checked: Some(on),
                    ..Default::default()
                },
            );
        });
    }
    more::wording(w, acts, o, term, lang);
    more::result(w, body, inspect, "Meaning");
    more::features(w, body, o);
    let o2 = o.clone();
    let rows = w.memo(move |w| o2.rows(w, 3));
    let describe: Describe = Rc::new(|w, o, r| {
        let l = o.text(w, r, LANGUAGE);
        let mut s = if l.is_empty() {
            "all languages".to_string()
        } else {
            l.to_string()
        };
        if o.flag(w, r, PREFERRED) {
            s.push_str(" · preferred");
        }
        if o.flag(w, r, PERSONAL) {
            s.push_str(" · personal");
        }
        s.into()
    });
    chooser_list(w, body, o, "terms", rows, o.st.term, describe);
    let o2 = o.clone();
    kit::value_label(
        w,
        body,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        12.0,
        kit::INK,
        "definitions",
        move |w| {
            let rows = o2.rows(w, 4);
            rows.into_iter()
                .map(|r| {
                    format!(
                        "Definition version {} · {}\n{}",
                        o2.text(w, r, REVISION),
                        o2.text(w, r, CREATED),
                        o2.text(w, r, DEFINITION)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
                .into()
        },
    );
}

/// Record history (O65).
fn history(w: &mut World, body: NodeIdx, o: &Rc<O>) {
    chooser(w, body, o, "Record", Source::Records, o.st.history);
    let inspected: Signal<Option<RecordId>> = w.signal(None);
    let o2 = o.clone();
    let b = panel_button(w, body, "Inspect content history", move |w| {
        match w.peek(o2.st.history).flatten() {
            Some(r) => w.set(inspected, Some(r)),
            None => say(
                w,
                &o2,
                "Choose a Record and inspect its saved content versions.",
            ),
        }
    });
    w.set_layout(
        b,
        LayoutStyle {
            min: [0.0, 30.0],
            ..kit::pad_xy(
                LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .align(Align::Start, Align::Centre),
                8.0,
                5.0,
            )
        },
    );
    let o2 = o.clone();
    w.effect(move |w| {
        let r = w.get(inspected);
        w.untrack(|w| {
            o2.subscribe(
                w,
                5,
                r.map(|record| BoardQuery::History { record }),
                &[HEAD, BODY, AMOUNT, REVISION, CREATED],
            )
        });
    });
    let o2 = o.clone();
    kit::value_label(
        w,
        body,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        12.0,
        kit::INK,
        "history",
        move |w| {
            if w.get(inspected).is_none() {
                return "Choose a Record and inspect its saved content versions.".into();
            }
            let rows = o2.rows(w, 5);
            let mut s = format!("{} saved content versions", rows.len());
            for r in rows {
                s.push_str(&format!(
                    "\nVersion {} · {}\n{}\n{}\nQuantity: {}",
                    o2.text(w, r, REVISION),
                    o2.text(w, r, CREATED),
                    o2.text(w, r, HEAD),
                    o2.text(w, r, BODY),
                    o2.text(w, r, AMOUNT)
                ));
            }
            s.into()
        },
    );
}

/// Linguas and concepts created here, shown at once until their rows arrive.
fn pending(w: &mut World, body: NodeIdx, o: &Rc<O>) {
    let slot = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let o2 = o.clone();
    w.effect(move |w| {
        for (_, n) in w.get(o2.st.creating) {
            kit::label(w, slot, 13.0, kit::INK, &format!("{n} · saving"));
        }
    });
}

fn hide(w: &mut World, o: &O, r: RecordId) {
    let mut h = w.peek(o.st.hidden).unwrap_or_default();
    h.push(r);
    w.set(o.st.hidden, h);
    w.delete_record(r);
    say(w, o, "Saved");
}

/// Created entries leave the pending list when their row arrives or their refusal does.
fn receipts(w: &mut World, o: &Rc<O>) {
    let o2 = o.clone();
    w.effect(move |w| {
        let creating = w.get(o2.st.creating);
        if creating.is_empty() {
            return;
        }
        let mut names: Vec<Arc<str>> = o2
            .rows(w, 0)
            .into_iter()
            .chain(o2.rows(w, 1))
            .map(|r| o2.text(w, r, NAME))
            .collect();
        names.sort();
        let mut keep = Vec::new();
        for (a, n) in creating.iter().cloned() {
            match o2.outbox.outcome(w, a) {
                Some(Outcome::Refused(m)) => w.set(o2.st.status, m),
                _ if names.binary_search(&n).is_ok() => {}
                _ => keep.push((a, n)),
            }
        }
        if keep.len() != creating.len() {
            w.set(o2.st.creating, keep);
        }
    });
}
