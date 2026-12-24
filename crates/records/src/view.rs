//! The full Record view (RV1–RV89, `05ai`): one Record in full — its title, identity, assertions,
//! properties, description and actions — editable where the product edits it.
//!
//! One live query for the Record (RV8, `queries::RecordQuery::Record`), owned by the item: paused
//! while the item has no rows, ended when it is closed (RV87 changed). Everything shown is read
//! from the Record's cells (C1), so an edit anywhere shows here in the same turn (RV9 changed).
//! Edits are shown at once and overlap: the title and the description through their text
//! sessions (collaborative, RV50), the other properties as scalar edits sent as they change, a
//! refusal bringing the old value back in that field with its reason beside it (RV49–RV54
//! changed, `05f` §8).
//!
//! The card's shape is the product's (RV18–RV27): the title, an identity row (slug, quantity),
//! assertions, the filled properties, a toolbar, an accordion of the empty properties in four
//! groups (all of them while open), the description, the Record's actions, its threads. Whether
//! the card shows only its title and whether its accordion is open are kept per Record, apart from
//! the rows, and saved (RV27, RV82). Parts built by other component crates — Boards' assertion editor
//! threads and date picker, Life's work timer and work-log editor — are hosted through the keys
//! the Program installs ([`crate::host`]); a part the Program did not install is not shown.

use crate::date;
use crate::description::{self, DescDef, Mode};
use crate::host;
use crate::kit;
use crate::present::{self, Presenting};
use crate::queries::RecordQuery;
use lince_content::bus::{FieldId, MutationId, RecordId, SubDemand, SubId, Value};
use lince_content::reactive::{Memo, RtExt, ScopeId, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, Dir, LayoutStyle, Sizing, Visual};
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, FieldBinding, World};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The view's size when placed (RV6).
pub const SIZE: [f32; 2] = [520.0, 640.0];
/// The card grows with its content up to this height, then scrolls inside (RV7).
pub const MAX_HEIGHT: f32 = 1_000.0;
/// The longest text of the title and of a one-line property, in characters (RV31, RV33).
pub const TEXT_MAX: usize = 65_536;
/// Messages from the backend are cut to this many bytes (RV14, RV16).
pub const MESSAGE_BYTES: usize = 1_024;
/// The editor's height in the view (RV32, DE2).
pub const DESCRIPTION_HEIGHT: f32 = 280.0;

/// Named events (`05e` §10; RV2–RV3, RV59–RV60 changed): payload the Record id (`RecordId`).
/// "open-record" opens a Record's full view (the name Boards' assertion view and calendar emit).
pub const OPEN_RECORD: &str = "open-record";
/// "edit-extensions" opens the extension editor on a Record (RX1 changed).
pub const EDIT_EXTENSIONS: &str = "edit-extensions";
/// "WGSL effect…" opens the effect editor on a Record (the Program's `effect_editor`, the name a
/// Protein card emits), emitted from the root scope.
pub const EDIT_EFFECT: &str = "edit-effect";

/// The fields the view asks for (RV8): the properties, the kind, the work data, the assignees.
pub const QUERY_FIELDS: [&str; 13] = [
    "head",
    "body",
    "slug",
    "quantity",
    "assertions",
    "kind",
    "assignees",
    "start_date",
    "due_date",
    "estimate_min",
    "spent_seconds",
    "running_since",
    "work_logs",
];

/// How the view arranges the Record (RV65): every part, the title and description, or the title
/// and what a call needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrangement {
    Full,
    Description,
    Call,
    /// The Fiote Castle (RV70): the Fiote's conversations and controls in place of the sections.
    Fiote,
}

/// The size a Fiote Castle is placed at (RV70).
pub const FIOTE_SIZE: [f32; 2] = [880.0, 660.0];
/// What a Fiote Castle says while no component hosts the Fiote's conversations in it.
pub const FIOTE_UNAVAILABLE: &str = "The Fiote's conversations are not available here yet.";
/// The event that asks for the Trust Castle on a Person's or an Organ's permitted Transfer
/// experience, emitted from the root scope: its payload is a [`TrustSubject`]. The Program names
/// the Record by its identity and asks the Trust Castle.
pub const TRUST_SUBJECT: &str = "record-trust-subject";
/// "Simulate": the event that asks for a Simulation Castle (Life's `karma::sim::OPEN_SIMULATION`,
/// the same name), emitted from the root scope; from a Record's view its payload is the Record
/// (`u64`), from Life's castle the castle's item.
pub const SIMULATE: &str = "open-simulation";
/// The event that asks for the Fiote Castle of a Fiote (RV72), emitted from the root scope: its
/// payload is the Fiote's Record. The Program places one, unless one of that Fiote is open.
pub const OPEN_FIOTE: &str = "open-fiote-castle";

/// What [`TRUST_SUBJECT`] carries: the Record, and whether it is an Organ (else a Person).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrustSubject {
    pub record: RecordId,
    pub organ: bool,
}

/// A Record view's settings: plain data the Program saves with the workspace (RV81).
#[derive(Clone, Debug, PartialEq)]
pub struct ViewDef {
    pub record: RecordId,
    /// The subscription of the Record's row.
    pub sub: SubId,
    pub arrangement: Arrangement,
    /// "Delete this Record" is offered (the Area's delete setting, RV62).
    pub delete: bool,
    /// The presentation "Change presentation…" applied (RV69); `None`: the card's own shape.
    pub presentation: Option<present::Presented>,
}

impl ViewDef {
    pub fn new(record: RecordId, sub: SubId) -> ViewDef {
        ViewDef {
            record,
            sub,
            arrangement: Arrangement::Full,
            delete: false,
            presentation: None,
        }
    }
}

/// The properties a Record view shows (RV28), in the accordion's order (RV24). The title is not
/// one of them: it stays on top.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Prop {
    Slug,
    Quantity,
    Assertions,
    Description,
    Assignees,
    Start,
    Due,
    Estimate,
    WorkLogs,
    WorkTimer,
    Threads,
}

impl Prop {
    /// Its caption, tooltip and accessible name (RV28–RV29).
    pub fn label(self) -> &'static str {
        match self {
            Prop::Slug => "Slug",
            Prop::Quantity => "Quantity",
            Prop::Assertions => "Assertions",
            Prop::Description => "Description",
            Prop::Assignees => "Assignees",
            Prop::Start => "Start",
            Prop::Due => "Due",
            Prop::Estimate => "Estimate (minutes)",
            Prop::WorkLogs => "Work logs",
            Prop::WorkTimer => "Work timer",
            Prop::Threads => "Threads and messages",
        }
    }

    /// The Record field it shows.
    fn field(self) -> &'static str {
        match self {
            Prop::Slug => "slug",
            Prop::Quantity => "quantity",
            Prop::Assertions => "assertions",
            Prop::Description => "body",
            Prop::Assignees => "assignees",
            Prop::Start => "start_date",
            Prop::Due => "due_date",
            Prop::Estimate => "estimate_min",
            Prop::WorkLogs | Prop::WorkTimer => "work_logs",
            Prop::Threads => "threads",
        }
    }

    /// Its key in the property picker's catalogue (a presentation's field).
    fn key(self) -> &'static str {
        match self {
            Prop::WorkTimer => "work_timer",
            p => p.field(),
        }
    }
}

/// Whether a Record view can show the catalogue's property `key` ("head": the title).
pub fn shows_field(w: &World, key: &str) -> bool {
    match ALL.iter().find(|p| p.key() == key) {
        Some(p) => available(w, *p),
        None => key == "head" && w.schema.id("head").is_some(),
    }
}

/// The accordion's groups (RV24).
pub const GROUPS: [(&str, &[Prop]); 4] = [
    (
        "Identity and description",
        &[
            Prop::Slug,
            Prop::Quantity,
            Prop::Assertions,
            Prop::Description,
        ],
    ),
    (
        "Planning",
        &[Prop::Assignees, Prop::Start, Prop::Due, Prop::Estimate],
    ),
    ("Work", &[Prop::WorkLogs, Prop::WorkTimer]),
    ("Discussion", &[Prop::Threads]),
];

const ALL: [Prop; 11] = [
    Prop::Slug,
    Prop::Quantity,
    Prop::Assertions,
    Prop::Description,
    Prop::Assignees,
    Prop::Start,
    Prop::Due,
    Prop::Estimate,
    Prop::WorkLogs,
    Prop::WorkTimer,
    Prop::Threads,
];

/// A Record's view state, kept apart from the rows (RV27, RV82): saved with the workspace.
#[derive(Clone, Copy, Debug)]
pub struct RecordState {
    /// Only the title shows (RV25).
    pub title_only: Signal<bool>,
    /// The accordion is open (RV24).
    pub open: Signal<bool>,
    /// The description's mode (DE7: a new view opens in "Pretty"; not saved, DE79).
    pub mode: Signal<Mode>,
}

/// What one view keeps apart from its rows: whether its card ever loaded (" Your draft is kept.",
/// RV13), a refresh in progress (RV17), the last message of an action, the pointer over the card.
pub struct ItemState {
    loaded: Cell<bool>,
    refreshing: Signal<bool>,
    message: Signal<Option<Arc<str>>>,
    hovered: Signal<bool>,
    /// Its presentation (RV69).
    present: Rc<Presenting>,
}

/// The Record views' state, kept apart from their rows.
pub struct ViewStore {
    scope: ScopeId,
    records: RefCell<FxHashMap<RecordId, RecordState>>,
    items: PerItem<ItemState>,
    defs: RefCell<FxHashMap<ItemId, ViewDef>>,
}

impl ViewStore {
    pub fn new(w: &mut World) -> ViewStore {
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        ViewStore {
            scope,
            records: RefCell::new(FxHashMap::default()),
            items: PerItem::default(),
            defs: RefCell::new(FxHashMap::default()),
        }
    }

    /// A Record's view state, made the first time (title and filled properties, accordion closed,
    /// RV27).
    pub fn record(&self, w: &mut World, record: RecordId) -> RecordState {
        if let Some(s) = self.records.borrow().get(&record) {
            return *s;
        }
        let s = w.within(self.scope, |w| RecordState {
            title_only: w.signal(false),
            open: w.signal(false),
            mode: w.signal(Mode::Pretty),
        });
        self.records.borrow_mut().insert(record, s);
        s
    }

    /// What to save per Record (RV82): (Record, title only, accordion open), for Records whose
    /// state differs from the default, by Record.
    pub fn snapshot(&self, w: &World) -> Vec<(RecordId, bool, bool)> {
        let mut v: Vec<(RecordId, bool, bool)> = self
            .records
            .borrow()
            .iter()
            .filter_map(|(r, s)| {
                let (t, o) = (
                    w.peek(s.title_only).unwrap_or(false),
                    w.peek(s.open).unwrap_or(false),
                );
                (t || o).then_some((*r, t, o))
            })
            .collect();
        v.sort_unstable_by_key(|x| x.0);
        v
    }

    /// What one Record's views save (RV82): whether only its title shows, and whether its
    /// accordion is open (both false for a Record no view has shown).
    pub fn saved(&self, w: &World, record: RecordId) -> (bool, bool) {
        match self.records.borrow().get(&record) {
            Some(s) => (
                w.peek(s.title_only).unwrap_or(false),
                w.peek(s.open).unwrap_or(false),
            ),
            None => (false, false),
        }
    }

    /// Restores saved per-Record state.
    pub fn restore(&self, w: &mut World, saved: &[(RecordId, bool, bool)]) {
        for &(r, t, o) in saved {
            let s = self.record(w, r);
            w.set(s.title_only, t);
            w.set(s.open, o);
        }
    }

    /// The settings of a view to save (RV81), once it was built.
    pub fn def(&self, item: ItemId) -> Option<ViewDef> {
        self.defs.borrow().get(&item).cloned()
    }

    /// The view was closed: its state goes.
    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.items.forget(w, item);
        self.defs.borrow_mut().remove(&item);
    }

    /// The view's state, made the first time with its saved presentation.
    fn item(
        &self,
        w: &mut World,
        item: ItemId,
        saved: Option<present::Presented>,
    ) -> Rc<ItemState> {
        self.items.get_or_make(w, item, |w| ItemState {
            loaded: Cell::new(false),
            refreshing: w.signal(false),
            message: w.signal(None),
            hovered: w.signal(false),
            present: Rc::new(Presenting::new(w, saved)),
        })
    }
}

/// Where the Record stands in its query (RV12–RV16).
#[derive(Clone, Debug, PartialEq)]
enum Avail {
    /// No answer yet (RV12).
    Loading,
    Shown,
    /// The answer holds no row (RV13).
    Missing,
    /// The backend closed the query (RV14).
    Closed(Arc<str>),
    /// The answer holds another Record (RV15).
    Invalid,
}

/// `s` cut to `max` bytes at a character boundary.
fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Empty: no value, blank text or an empty list (RV22).
fn blank(v: &Value) -> bool {
    match v {
        Value::None => true,
        Value::Text(t) => {
            let t = t.trim();
            t.is_empty() || t == "[]" || t == "null"
        }
        Value::Ids(ids) => ids.is_empty(),
        _ => false,
    }
}

/// Whether a property is filled (RV22): a quantity of 0 counts as empty; start and due count as
/// one; the work timer is filled when the Record has work logs; threads show whenever they are
/// hosted (their view shows its own empty state).
fn filled(w: &mut World, record: RecordId, p: Prop) -> bool {
    fn read(w: &mut World, record: RecordId, name: &str) -> Value {
        w.schema.id(name).map_or(Value::None, |f| w.cell(record, f))
    }
    match p {
        Prop::Quantity => match read(w, record, "quantity") {
            Value::Int(0) => false,
            Value::Float(0.0) => false,
            v => !blank(&v),
        },
        Prop::Start | Prop::Due => {
            !blank(&read(w, record, "start_date")) || !blank(&read(w, record, "due_date"))
        }
        Prop::Threads => true,
        p => !blank(&read(w, record, p.field())),
    }
}

/// Whether the view can show a property at all: its field is in the catalogue, or its part is
/// hosted.
fn available(w: &World, p: Prop) -> bool {
    match p {
        Prop::WorkTimer => host::work_timer(w).is_some(),
        Prop::WorkLogs => host::work_logs(w).is_some(),
        Prop::Threads => host::threads(w).is_some(),
        p => w.schema.id(p.field()).is_some(),
    }
}

/// The card is the Record's Sand (RV7): the type's surface, border and roundness.
fn card_visual() -> Visual {
    kit::sand_visual()
}

/// A section of the card: the full width, its children 6 px apart (wrapping rows 8 px apart on a
/// line) — the old card's sections.
fn section_style(dir: Dir) -> LayoutStyle {
    match dir {
        Dir::Wrap => LayoutStyle::wrap().w(Sizing::Fill(1.0)).gaps(8.0, 6.0),
        dir => LayoutStyle {
            dir,
            ..LayoutStyle::column().w(Sizing::Fill(1.0)).gaps(8.0, 6.0)
        },
    }
}

/// The least width a property takes on a shared line before the line wraps, its share of what is
/// left after (RV30): dates 240 px, the work log and timer 280 px, the others 140 px; the title,
/// description, assertions and threads take the whole width.
fn basis(p: Prop) -> Option<f32> {
    match p {
        Prop::Start | Prop::Due => Some(240.0),
        Prop::WorkLogs | Prop::WorkTimer => Some(280.0),
        Prop::Description | Prop::Assertions | Prop::Threads => None,
        _ => Some(140.0),
    }
}

/// The pointer over the card (RV25): its own surface, its title and its toolbar's buttons say so,
/// since only the topmost region under the pointer hears it.
fn hover(w: &mut World, n: NodeIdx, hovered: Signal<bool>) {
    w.on_hover(n, move |w, _, inside| w.set(hovered, inside));
}

/// A 1 px accent line (RV19, RV20) across what is left of its row.
fn line(w: &mut World, parent: NodeIdx) {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(1.0)),
        Visual {
            fill: kit::EDGE,
            ..Visual::NONE
        },
    );
}

/// The builder of a Record view.
pub fn view(def: ViewDef, store: Rc<ViewStore>) -> Builder {
    Rc::new(move |w: &mut World, item, root| build(w, item, root, &def, &store))
}

fn build(w: &mut World, item: ItemId, root: NodeIdx, def: &ViewDef, store: &Rc<ViewStore>) {
    store.defs.borrow_mut().insert(item, def.clone());
    let st = store.item(w, item, def.presentation.clone());
    let (presented, defs) = (st.present.presented, Rc::downgrade(store));
    w.effect(move |w| {
        let p = w.get(presented);
        if let Some(store) = defs.upgrade()
            && let Some(d) = store.defs.borrow_mut().get_mut(&item)
        {
            d.presentation = p;
        }
    });
    let rs = store.record(w, def.record);
    let (record, sub) = (def.record, def.sub);
    let home = w.current_scope();
    let free = w.items.get(&item).is_none_or(|it| it.owner.is_none());
    w.set_layout(
        root,
        LayoutStyle::column().w(Sizing::Fill(1.0)).h(if free {
            Sizing::Fill(1.0)
        } else {
            Sizing::Fit
        }),
    );
    let mut sl = LayoutStyle::column()
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fill(1.0))
        .scroll_y();
    sl.max[1] = MAX_HEIGHT;
    let scroll = w.node(root, NodeKind::Scroll, sl, Visual::NONE);
    let frame = w.node(
        scroll,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fit)
            .pad(12.0),
        card_visual(),
    );
    w.semantics(
        frame,
        Semantics {
            role: Role::Group,
            name: Some("Record".into()),
            ..Default::default()
        },
    );
    let hovered = st.hovered;
    hover(w, frame, hovered);

    let fields: Arc<[FieldId]> = QUERY_FIELDS.iter().filter_map(|n| w.schema.id(n)).collect();
    let query = RecordQuery::Record { record }.to_query();
    let demand = SubDemand {
        live: true,
        window: 0..1,
        fields,
        keys_only: false,
    };
    w.open_query(item, sub, query.clone(), demand.clone());
    let avail: Memo<Avail> = w.memo(move |w| {
        let keys = w.sub_keys(sub);
        let Some(s) = w.store.subs.get(&sub) else {
            return Avail::Loading;
        };
        if let Some(reason) = &s.closed {
            return Avail::Closed(reason.clone());
        }
        if s.rev == 0 {
            return Avail::Loading;
        }
        match keys.as_slice() {
            [] => Avail::Missing,
            [k] if w.sub_record(sub, *k).unwrap_or(*k) == record => Avail::Shown,
            _ => Avail::Invalid,
        }
    });
    let st2 = st.clone();
    w.effect(move |w| {
        let a = w.read(avail);
        w.untrack(|w| {
            if a == Avail::Shown && !st2.loaded.replace(true) {
                w.report_operation(item, "read a Record");
                w.report_operation(item, "read a Record's Facts");
            }
            if a != Avail::Loading && w.peek(st2.refreshing).unwrap_or(false) {
                w.set(st2.refreshing, false);
            }
        });
    });

    let st3 = st.clone();
    let (head, body) = (w.schema.id("head"), w.schema.id("body"));
    let said: Memo<Arc<str>> = w.memo(move |w| {
        let a = w.read(avail);
        if w.get(st3.refreshing) || a == Avail::Loading {
            return Arc::from("Loading Record…");
        }
        let loaded = st3.loaded.get();
        match a {
            Avail::Missing => {
                return Arc::from(format!(
                    "Record unavailable. It may have been deleted or access may have changed.{}",
                    if loaded { " Your draft is kept." } else { "" }
                ));
            }
            Avail::Closed(reason) => {
                return Arc::from(format!(
                    "{}{}",
                    cut(reason.trim_end_matches('.'), MESSAGE_BYTES),
                    if loaded { ". Your draft is kept." } else { "." }
                ));
            }
            Avail::Invalid => return Arc::from("Invalid Record rows"),
            Avail::Loading | Avail::Shown => {}
        }
        if let Some(m) = w.get(st3.message) {
            return m;
        }
        for f in [head, body].into_iter().flatten() {
            if let lince_content::text::session::SaveStatus::Failed(m) =
                w.save_status_tracked(record, f)
            {
                return Arc::from(cut(&m, MESSAGE_BYTES));
            }
        }
        Arc::from("")
    });
    let message_row = w.node(
        frame,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(0.0))
            .clip(),
        Visual::NONE,
    );
    w.effect(move |w| {
        let some = !w.read(said).is_empty();
        let mut l = if some {
            LayoutStyle::column().w(Sizing::Fill(1.0)).gap(8.0)
        } else {
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(0.0))
                .clip()
        };
        if some {
            l.padding[3] = SECTION_GAP;
        }
        w.untrack(|w| w.set_layout(message_row, l));
    });
    kit::status(w, message_row, move |w| w.read(said));
    let refresh_row = w.node(
        message_row,
        NodeKind::Box,
        LayoutStyle::row().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let st4 = st.clone();
    w.effect(move |w| {
        let offer = matches!(
            w.read(avail),
            Avail::Missing | Avail::Closed(_) | Avail::Invalid
        ) && !w.get(st4.refreshing);
        if offer {
            let (q, d, s) = (query.clone(), demand.clone(), st4.clone());
            kit::boxed_button(w, refresh_row, "Refresh Record", move |w| {
                w.set(s.refreshing, true);
                w.subscribe(sub, q.clone(), d.clone());
            });
        }
    });

    let card = w.node(
        frame,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit),
        Visual::NONE,
    );
    w.effect(move |w| {
        let show = matches!(w.read(avail), Avail::Shown | Avail::Invalid);
        w.untrack(|w| {
            if show {
                w.set_layout(
                    card,
                    LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit),
                );
            } else {
                w.set_layout(
                    card,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(0.0))
                        .clip(),
                );
                if w.focus.is_some_and(|(i, _)| i == item) {
                    w.set_focus(None);
                }
            }
        });
    });
    let built = Rc::new(Cell::new(false));
    let def2 = def.clone();
    let message = st.message;
    let present = st.present.clone();
    w.effect(move |w| {
        if built.get() || w.read(avail) != Avail::Shown {
            return;
        }
        built.set(true);
        w.untrack(|w| {
            let s = w.new_scope_in(home);
            w.within(s, |w| {
                sections(w, card, &def2, rs, hovered, message, item, present.clone())
            });
        });
    });
}

/// The card's sections for the view's arrangement.
#[allow(clippy::too_many_arguments)]
fn sections(
    w: &mut World,
    card: NodeIdx,
    def: &ViewDef,
    rs: RecordState,
    hovered: Signal<bool>,
    message: Signal<Option<Arc<str>>>,
    item: ItemId,
    present: Rc<Presenting>,
) {
    let record = def.record;
    if def.arrangement == Arrangement::Full {
        let presented = present.presented;
        let def = def.clone();
        w.effect(move |w| {
            let p = w.get(presented);
            let present = present.clone();
            w.untrack(|w| match p {
                None => {
                    let slot = title(w, card, record, rs, hovered);
                    full(w, card, slot, &def, rs, hovered, message, item, present);
                }
                Some(p) => presentation(w, card, &def, &p, rs, message, present),
            });
        });
        return;
    }
    title(w, card, record, rs, hovered);
    let card = collapsible(w, card, section_style(Dir::Column), |_| true);
    match def.arrangement {
        Arrangement::Description => {
            description_part(w, card, record, rs);
        }
        Arrangement::Call => {
            if let Some(t) = host::threads(w) {
                (t.0)(w, card, record);
            }
            kit::label(
                w,
                card,
                kit::SMALL,
                kit::SAND_INK,
                "Calls are not available here yet",
            );
        }
        Arrangement::Fiote => match w.ext::<lince_component_hosts::FioteCastle>() {
            Some(fiote) => (fiote.0)(w, card, record),
            None => {
                kit::label(w, card, kit::SMALL, kit::SAND_INK, FIOTE_UNAVAILABLE);
            }
        },
        Arrangement::Full => {}
    }
}

/// The card as a presentation shows it (RV69, the old `presentation::fields::arrange`): only
/// its fields, in its order, 8 px apart, each under its 13 px caption on a Castle and without
/// one on a Sand; then "Record actions".
fn presentation(
    w: &mut World,
    card: NodeIdx,
    def: &ViewDef,
    p: &present::Presented,
    rs: RecordState,
    message: Signal<Option<Arc<str>>>,
    present: Rc<Presenting>,
) {
    let record = def.record;
    let labels = !p.sand;
    let host = w.node(
        card,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(SECTION_GAP),
        Visual::NONE,
    );
    let editors: Rc<RefCell<FxHashMap<Prop, NodeIdx>>> = Rc::default();
    let picking = w.signal(false);
    for f in &p.fields {
        if let Some(fill) = p.fills.get(f).cloned()
            && (!shows_field(w, f) || present::value(w, record, f).is_empty())
        {
            let col = w.node(
                host,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)),
                Visual::NONE,
            );
            if labels {
                w.label(
                    col,
                    LayoutStyle::default().pad(4.0),
                    kit::text(kit::SMALL, kit::SAND_INK),
                    present::title(f),
                );
            }
            let key: &'static str = *f;
            let n = w.bound_label(
                col,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                kit::text(kit::LEAD, kit::SAND_INK),
                move |w| {
                    let v = present::value(w, record, key);
                    if v.is_empty() { fill.clone() } else { v.into() }
                },
            );
            w.semantics(
                n,
                Semantics {
                    role: Role::Label,
                    name: Some(present::title(f).into()),
                    ..Default::default()
                },
            );
            continue;
        }
        if !shows_field(w, f) {
            continue;
        }
        match ALL.iter().copied().find(|q| q.key() == *f) {
            Some(q) => {
                property(w, host, record, q, rs, &editors, picking, labels);
            }
            None => {
                let col = w.node(
                    host,
                    NodeKind::Box,
                    LayoutStyle::column().w(Sizing::Fill(1.0)),
                    Visual::NONE,
                );
                if labels {
                    w.label(
                        col,
                        LayoutStyle::default().pad(4.0),
                        kit::text(kit::SMALL, kit::SAND_INK),
                        present::title(f),
                    );
                }
                title_editor(w, col, record);
            }
        }
    }
    actions(w, card, def, rs, message, present, true);
}

/// The title: the Record's title through its text session, line breaks allowed, growing down,
/// no border and no inner box, an accent line under it unless the card shows only its title
/// (RV19, RV25, RV31, RV50).
/// Returns the slot at the title's right where the toolbar sits while only the title shows
/// (RV25: the old card's toolbar at its top-right corner).
fn title(
    w: &mut World,
    card: NodeIdx,
    record: RecordId,
    rs: RecordState,
    hovered: Signal<bool>,
) -> NodeIdx {
    let sec = w.node(
        card,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let row = w.node(
        sec,
        NodeKind::Box,
        LayoutStyle::row().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let slot = {
        let Some(f) = title_editor(w, row, record) else {
            return row;
        };
        hover(w, f, hovered);
        w.node(
            row,
            NodeKind::Box,
            LayoutStyle::row().pad_xy(8.0, 4.0),
            Visual::NONE,
        )
    };
    let under = w.node(
        sec,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    w.effect(move |w| {
        if !minimal(w, rs) {
            line(w, under);
        }
    });
    slot
}

/// The title's editor under `parent`: the property's frame (4 px), then the editor, 22 px, 6 px
/// inside, no border; `None` without a title field.
fn title_editor(w: &mut World, parent: NodeIdx, record: RecordId) -> Option<NodeIdx> {
    let head = w.schema.id("head")?;
    let holder = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).pad(4.0),
        Visual::NONE,
    );
    let f = w.field(
        holder,
        LayoutStyle::default().w(Sizing::Fill(1.0)).pad(6.0),
        Visual::NONE,
        kit::text(22.0, kit::SAND_INK),
        FieldBinding::Cell {
            record,
            field: head,
        },
        true,
    );
    w.semantics(
        f,
        Semantics {
            role: Role::TextInput,
            name: Some("Title".into()),
            ..Default::default()
        },
    );
    w.rows.handlers.entry(f).or_default().tooltip = Some("Title".into());
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = TEXT_MAX;
    }
    Some(f)
}

/// Only the title shows (RV25): title-only with the accordion closed.
fn minimal(w: &mut World, rs: RecordState) -> bool {
    w.get(rs.title_only) && !w.get(rs.open)
}
fn description_part(w: &mut World, parent: NodeIdx, record: RecordId, rs: RecordState) -> NodeIdx {
    description::description(
        w,
        parent,
        DescDef {
            record,
            editable: true,
            editor_h: DESCRIPTION_HEIGHT,
            save_state: false,
        },
        rs.mode,
    )
}

/// Every part of the card (RV18–RV27, RV57–RV63).
fn full(
    w: &mut World,
    card: NodeIdx,
    slot: NodeIdx,
    def: &ViewDef,
    rs: RecordState,
    hovered: Signal<bool>,
    message: Signal<Option<Arc<str>>>,
    item: ItemId,
    present: Rc<Presenting>,
) {
    let record = def.record;
    let editors: Rc<RefCell<FxHashMap<Prop, NodeIdx>>> = Rc::default();
    let picking = w.signal(false);
    let mut filled_of: FxHashMap<Prop, Memo<bool>> = FxHashMap::default();
    for p in ALL {
        let ed = editors.clone();
        let m = w.memo(move |w| {
            let focus = w.focus_tracked();
            filled(w, record, p)
                || focus.is_some_and(|f| ed.borrow().get(&p) == Some(&f))
                || (p == Prop::Assignees && w.get(picking))
        });
        filled_of.insert(p, m);
    }
    let filled_of = Rc::new(filled_of);
    let shown_closed = {
        let filled_of = filled_of.clone();
        move |w: &mut World, p: Prop| -> bool {
            !w.get(rs.open)
                && !w.get(rs.title_only)
                && available(w, p)
                && (ALWAYS.contains(&p) || filled_of.get(&p).is_some_and(|m| w.read(*m)))
        }
    };
    let section = |w: &mut World, parent: NodeIdx, dir: Dir, props: &'static [Slot]| -> NodeIdx {
        let shown = shown_closed.clone();
        let keys = move |w: &mut World| -> Vec<Slot> {
            props
                .iter()
                .copied()
                .filter(|s| match s {
                    Slot::One(p) => shown(w, *p),
                    Slot::Dates => shown(w, Prop::Start),
                })
                .collect()
        };
        let any = keys.clone();
        let n = collapsible(w, parent, section_style(dir), move |w| !any(w).is_empty());
        let ed = editors.clone();
        kit::keyed(w, n, keys, move |w, parent, s| match s {
            Slot::One(p) => property(w, parent, record, p, rs, &ed, picking, true),
            Slot::Dates => {
                let d = w.node(parent, NodeKind::Box, dates_style(), Visual::NONE);
                property(w, d, record, Prop::Start, rs, &ed, picking, true);
                property(w, d, record, Prop::Due, rs, &ed, picking, true);
                d
            }
        });
        n
    };
    section(
        w,
        card,
        Dir::Wrap,
        &[Slot::One(Prop::Slug), Slot::One(Prop::Quantity)],
    );
    section(w, card, Dir::Column, &[Slot::One(Prop::Assertions)]);
    section(
        w,
        card,
        Dir::Wrap,
        &[
            Slot::One(Prop::Assignees),
            Slot::Dates,
            Slot::One(Prop::Estimate),
            Slot::One(Prop::WorkLogs),
            Slot::One(Prop::WorkTimer),
        ],
    );
    toolbar(w, card, slot, rs, hovered, item, filled_of.clone());
    let acc = collapsible(w, card, section_style(Dir::Column), move |w| w.get(rs.open));
    let ed = editors.clone();
    w.effect(move |w| {
        if !w.get(rs.open) {
            return;
        }
        w.untrack(|w| {
            for (name, props) in GROUPS {
                let props: Vec<Prop> = props.iter().copied().filter(|p| available(w, *p)).collect();
                if props.is_empty() {
                    continue;
                }
                let gc = w.node(acc, NodeKind::Box, section_style(Dir::Column), Visual::NONE);
                w.semantics(
                    gc,
                    Semantics {
                        role: Role::Group,
                        name: Some(name.into()),
                        ..Default::default()
                    },
                );
                let h = w.label(
                    gc,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    kit::text(kit::LEAD, kit::SAND_INK),
                    name,
                );
                w.semantics(
                    h,
                    Semantics {
                        role: Role::Label,
                        name: Some(name.into()),
                        ..Default::default()
                    },
                );
                let mut wrap: Option<NodeIdx> = None;
                let mut dates: Option<NodeIdx> = None;
                for p in props {
                    if basis(p).is_none() {
                        wrap = None;
                        property(w, gc, record, p, rs, &ed, picking, true);
                        continue;
                    }
                    let g = *wrap.get_or_insert_with(|| {
                        w.node(gc, NodeKind::Box, section_style(Dir::Wrap), Visual::NONE)
                    });
                    let parent = if matches!(p, Prop::Start | Prop::Due) {
                        *dates.get_or_insert_with(|| {
                            w.node(g, NodeKind::Box, dates_style(), Visual::NONE)
                        })
                    } else {
                        g
                    };
                    property(w, parent, record, p, rs, &ed, picking, true);
                }
            }
        });
    });
    section(w, card, Dir::Column, &[Slot::One(Prop::Description)]);
    actions(w, card, def, rs, message, present, false);
    section(w, card, Dir::Column, &[Slot::One(Prop::Threads)]);
}

/// What a closed card's section is keyed by: a property, or start and due together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Slot {
    One(Prop),
    Dates,
}

/// The properties a closed card always shows in their sections, filled or not (RV18).
const ALWAYS: [Prop; 4] = [
    Prop::Slug,
    Prop::Quantity,
    Prop::Assertions,
    Prop::Description,
];

/// Start and due side by side, wrapping under each other when the line is too narrow (RV37).
fn dates_style() -> LayoutStyle {
    LayoutStyle::wrap()
        .w(Sizing::Fill(1.0))
        .min_w(240.0)
        .gaps(8.0, 6.0)
}

/// A section of the card, 8 px under the one above, that takes no room at all while `shown` is
/// false (the card's children are 0 px apart: each section carries its own space above).
fn collapsible(
    w: &mut World,
    parent: NodeIdx,
    l: LayoutStyle,
    mut shown: impl FnMut(&mut World) -> bool + 'static,
) -> NodeIdx {
    let hidden = LayoutStyle::column()
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fixed(0.0))
        .clip();
    let n = w.node(parent, NodeKind::Box, hidden, Visual::NONE);
    let mut open = l;
    open.padding[1] += SECTION_GAP;
    w.effect(move |w| {
        let s = shown(w);
        w.untrack(|w| w.set_layout(n, if s { open } else { hidden }));
    });
    n
}

/// The space between the card's sections (RV7).
const SECTION_GAP: f32 = 8.0;

/// The toolbar (RV20, RV23, RV25–RV26): the disclosure, named "Show properties" or "Hide
/// properties" and carrying its expanded state (X3, changed), shown while a property is empty or
/// the card shows only its title; "Title only" / "Show filled properties". With only the title
/// shown, its controls show while the pointer is over the card or the keyboard is in it (changed:
/// on those events, never re-checked per update).
fn toolbar(
    w: &mut World,
    card: NodeIdx,
    slot: NodeIdx,
    rs: RecordState,
    hovered: Signal<bool>,
    item: ItemId,
    filled_of: Rc<FxHashMap<Prop, Memo<bool>>>,
) {
    let bar = collapsible(
        w,
        card,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .gap(8.0)
            .align(Align::Start, Align::Centre),
        move |w| !minimal(w, rs),
    );
    let some_empty = w.memo(move |w| {
        ALL.iter().any(|p| {
            !ALWAYS.contains(p) && available(w, *p) && filled_of.get(p).is_some_and(|m| !w.read(*m))
        })
    });
    let keyboard_in = w.memo(move |w| {
        let _ = w.focus_tracked();
        w.focus.is_some_and(|(i, _)| i == item)
    });
    w.effect(move |w| {
        if minimal(w, rs) {
            return;
        }
        let title_only = w.get(rs.title_only);
        let disclosure = title_only || w.read(some_empty);
        w.untrack(|w| {
            line(w, bar);
            if disclosure {
                disclosure_button(w, bar, rs, hovered);
            }
            let (label, to) = if title_only {
                ("Show filled properties", false)
            } else {
                ("Title only", true)
            };
            let b = kit::plain_button(w, bar, label, 14.0, label, move |w| {
                w.set(rs.title_only, to);
                w.set(rs.open, false);
            });
            kit::tip(w, b, "Move filled properties into or out of the accordion");
            hover(w, b, hovered);
            line(w, bar);
        });
    });
    w.effect(move |w| {
        if !minimal(w, rs) || !(w.get(hovered) || w.read(keyboard_in)) {
            return;
        }
        w.untrack(|w| {
            disclosure_button(w, slot, rs, hovered);
        });
    });
}

/// The disclosure (RV20): "⌄" while the accordion is closed, "⌃" while open, 18 px, borderless;
/// named "Show properties" or "Hide properties" and carrying its expanded state (X3, changed);
/// its tooltip "Show or hide properties".
fn disclosure_button(w: &mut World, parent: NodeIdx, rs: RecordState, hovered: Signal<bool>) {
    let b = kit::plain_button(w, parent, "⌄", 18.0, "Show properties", move |w| {
        let o = w.peek(rs.open).unwrap_or(false);
        w.set(rs.open, !o);
    });
    kit::tip(w, b, "Show or hide properties");
    hover(w, b, hovered);
    w.effect(move |w| {
        let open = w.get(rs.open);
        let name = if open {
            "Hide properties"
        } else {
            "Show properties"
        };
        w.set_text(b, Arc::from(if open { "⌃" } else { "⌄" }));
        w.semantics(
            b,
            Semantics {
                role: Role::Button,
                name: Some(name.into()),
                expanded: Some(open),
                ..Default::default()
            },
        );
    });
}

/// One property under `parent`: its caption (unless `labels` is off: a Sand presentation) and its
/// editor or part (RV29–RV48). The description is its own group ("Description").
#[allow(clippy::too_many_arguments)]
fn property(
    w: &mut World,
    parent: NodeIdx,
    record: RecordId,
    p: Prop,
    rs: RecordState,
    editors: &Rc<RefCell<FxHashMap<Prop, NodeIdx>>>,
    picking: Signal<bool>,
    labels: bool,
) -> NodeIdx {
    let caption = |w: &mut World, parent: NodeIdx, p: Prop| {
        if labels {
            caption(w, parent, p);
        }
    };
    if p == Prop::Description {
        return description_part(w, parent, record, rs);
    }
    let mut l = LayoutStyle::column().w(Sizing::Fill(1.0)).pad(4.0);
    if let Some(min) = basis(p) {
        l = l.min_w(min);
    }
    let col = w.node(parent, NodeKind::Box, l, Visual::NONE);
    w.semantics(
        col,
        Semantics {
            role: Role::Group,
            name: Some(p.label().into()),
            ..Default::default()
        },
    );
    w.rows.handlers.entry(col).or_default().tooltip = Some(p.label().into());
    match p {
        Prop::Description => {}
        Prop::Assertions => match host::assertion_editor(w) {
            Some(e) => (e.0)(w, col, record, true),
            None => assertions_text(w, col, record),
        },
        Prop::Threads => {
            if let Some(t) = host::threads(w) {
                (t.0)(w, col, record);
            }
        }
        Prop::WorkTimer => {
            if let Some(t) = host::work_timer(w) {
                (t.0)(w, col, record);
            }
        }
        Prop::WorkLogs => {
            if let Some(l) = host::work_logs(w) {
                (l.0)(w, col, record);
            }
        }
        Prop::Assignees => {
            caption(w, col, p);
            crate::assign::assignees(w, col, record, picking);
        }
        Prop::Start | Prop::Due => {
            caption(w, col, p);
            let controls = w.node(
                col,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .gap(4.0)
                    .align(Align::Start, Align::Centre),
                Visual::NONE,
            );
            let input = scalar(w, controls, col, record, p);
            if let Some(d) = host::date_picker(w) {
                (d.0)(w, controls, record, p == Prop::Due);
            }
            editors.borrow_mut().insert(p, input);
        }
        Prop::Slug | Prop::Quantity | Prop::Estimate => {
            caption(w, col, p);
            let input = scalar(w, col, col, record, p);
            editors.borrow_mut().insert(p, input);
        }
    }
    col
}

/// A 13 px caption above a property (RV29), in the card's text colour.
fn caption(w: &mut World, parent: NodeIdx, p: Prop) {
    w.label(
        parent,
        LayoutStyle::default(),
        kit::text(kit::SMALL, kit::SAND_INK),
        p.label(),
    );
}

/// The Record's assertions as a line of text, when Boards' editor is not hosted: each
/// "#concept" and its object, joined by ", ".
fn assertions_text(w: &mut World, parent: NodeIdx, record: RecordId) {
    let Some(f) = w.schema.id("assertions") else {
        return;
    };
    let label = kit::value_label(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        lince_controls::look::SMALL,
        kit::SAND_INK,
        "Assertions",
        move |w| Arc::from(assertion_line(&w.cell(record, f))),
    );
    lince_controls::look::copyable_output(w, label);
}

/// "#predicate → object" for each assertion of an `assertions` cell (the Record query's JSON
/// list), joined by ", ".
pub fn assertion_line(v: &Value) -> String {
    let Value::Text(t) = v else {
        return v.display().to_string();
    };
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(t) else {
        return t.to_string();
    };
    items
        .iter()
        .filter_map(|a| {
            let p = a.get("predicate")?.as_str()?;
            let o = a
                .get("resolved_object")
                .or_else(|| a.get("object"))
                .and_then(|o| o.as_str());
            Some(match o {
                Some(o) if !o.is_empty() => format!("#{p} → {o}"),
                _ => format!("#{p}"),
            })
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a one-line property's text means, or why it is refused before sending.
fn parse(p: Prop, text: &str) -> Result<Value, &'static str> {
    let t = text.trim();
    match p {
        Prop::Slug => Ok(if t.is_empty() {
            Value::None
        } else {
            Value::Text(t.into())
        }),
        Prop::Quantity => Ok(Value::Text(t.into())),
        Prop::Estimate => {
            if t.is_empty() {
                return Ok(Value::None);
            }
            let n: f64 = t.parse().map_err(|_| "Estimate must be a number")?;
            if !n.is_finite() {
                return Err("Estimate must be finite");
            }
            Ok(if n.fract() == 0.0 && n.abs() < 9.0e15 {
                Value::Int(n as i64)
            } else {
                Value::Float(n)
            })
        }
        Prop::Start | Prop::Due => Ok(if t.is_empty() {
            Value::None
        } else {
            match date::parse_iso(t) {
                Some(d) if t.len() == 10 => Value::Date(d),
                _ => Value::Text(t.into()),
            }
        }),
        _ => Err("This property is not edited here"),
    }
}

/// A value as a one-line property shows it.
fn shown(v: &Value) -> String {
    match v {
        Value::None => String::new(),
        Value::Date(d) => date::iso(*d),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => f.to_string(),
        other => other.display().to_string(),
    }
}

/// A one-line property's editor (RV33–RV37, RV49, RV55, RV56): one line of 16 px text that saves
/// as it changes — sent at once unless an earlier change of that field waits, then the latest
/// text follows. Shown at once everywhere (an overlay); a refusal brings the Record's value back
/// in the field, the reason beside it (changed, `05f` §8). It follows the Record while it holds no
/// unsent text and no change waits. Ctrl+Z and Ctrl+Shift+Z undo and redo its text (the field's
/// own history, 256 steps): an undone text is a change like any other, so it is saved; nothing is
/// undone while a change of the field waits, and a refused undo keeps its step. Returns the
/// input.
fn scalar(w: &mut World, parent: NodeIdx, under: NodeIdx, record: RecordId, p: Prop) -> NodeIdx {
    let Some(field) = w.schema.id(p.field()) else {
        return parent;
    };
    let input = w.field(
        parent,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .min_w(48.0)
            .h(Sizing::Fixed(32.0))
            .pad(4.0),
        kit::editor_visual(),
        kit::text(kit::LEAD, kit::SAND_INK),
        FieldBinding::Local,
        false,
    );
    w.watch_field_save(input, record, field);
    w.semantics(
        input,
        Semantics {
            role: Role::TextInput,
            name: Some(p.label().into()),
            ..Default::default()
        },
    );
    w.rows.handlers.entry(input).or_default().tooltip = Some(p.label().into());
    if let Some(fs) = w.fields.get_mut(&input) {
        fs.field.max_chars = TEXT_MAX;
    }
    let ed = Rc::new(Editor {
        record,
        field,
        p,
        input,
        pending: Cell::new(None),
        dirty: Cell::new(false),
        refused: Cell::new(false),
        error: w.signal(None),
    });
    let error = ed.error;
    let reason = w.bound_label(
        under,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(kit::STATUS, kit::DANGER),
        move |w| w.get(error).unwrap_or_else(|| Arc::from("")),
    );
    w.semantics(
        reason,
        Semantics {
            role: Role::Label,
            name: Some(format!("{} message", p.label()).into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let some = w.get(error).is_some();
        w.untrack(|w| {
            w.set_layout(
                reason,
                if some {
                    LayoutStyle::default().w(Sizing::Fill(1.0))
                } else {
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(0.0))
                        .clip()
                },
            )
        });
    });
    w.set_field_text(input, &shown(&w.store.peek(record, field)));
    let e2 = ed.clone();
    w.effect(move |w| {
        let v = w.cell(record, field);
        w.untrack(|w| {
            if e2.pending.get().is_none()
                && !e2.dirty.get()
                && w.field_text(input) != Some(shown(&v).as_str())
            {
                w.set_field_text(input, &shown(&v));
            }
        });
    });
    w.effect(move |w| {
        let Some((text, _)) = w.field_value(input) else {
            return;
        };
        w.untrack(|w| ed.send(w, &text));
    });
    input
}

/// A one-line property's editor state: the change on its way, unsent text, the last refusal.
struct Editor {
    record: RecordId,
    field: FieldId,
    p: Prop,
    input: NodeIdx,
    pending: Cell<Option<MutationId>>,
    dirty: Cell<bool>,
    /// The field shows the Record's value again after a refusal: its reason stays until the text
    /// changes.
    refused: Cell<bool>,
    error: Signal<Option<Arc<str>>>,
}

impl Editor {
    /// Sends `text` if it changes the Record and nothing of the field waits; text typed while a
    /// change waits follows when it is answered.
    fn send(self: &Rc<Self>, w: &mut World, text: &str) {
        let now = w.store.peek(self.record, self.field);
        if text == shown(&now) {
            self.dirty.set(false);
            if !self.refused.get() {
                w.set(self.error, None);
            }
            return;
        }
        self.refused.set(false);
        let value = match parse(self.p, text) {
            Ok(v) => v,
            Err(m) => {
                self.dirty.set(true);
                w.set(self.error, Some(Arc::from(m)));
                return;
            }
        };
        w.set(self.error, None);
        if value == now {
            self.dirty.set(false);
            return;
        }
        if self.pending.get().is_some() {
            self.dirty.set(true);
            return;
        }
        self.dirty.set(false);
        let id = w.mutate(self.record, self.field, value);
        self.pending.set(Some(id));
        w.hold_field_history(self.input, true);
        let me = self.clone();
        w.on_receipt(id, move |w, result| {
            me.pending.set(None);
            w.hold_field_history(me.input, false);
            match result {
                Ok(()) => {
                    let now = w.field_text(me.input).unwrap_or("").to_string();
                    me.send(w, &now);
                }
                Err(reason) => {
                    me.dirty.set(false);
                    me.refused.set(true);
                    w.set(me.error, Some(Arc::from(cut(&reason, MESSAGE_BYTES))));
                    let v = w.store.peek(me.record, me.field);
                    w.set_field_text(me.input, &shown(&v));
                }
            }
        });
    }
}

/// "Record actions" (RV57–RV63): buttons that wrap, each sending a named event the Program or the
/// owning component hears (RV59–RV60 changed, `05e` §10); "Delete this Record" deletes it at once when
/// the view offers it (RV62), a refusal shown in the message line. Under them, "Change
/// presentation" while it is open (RV69). `presented`: the card shows a presentation, whose
/// actions show whatever the card's title-only choice.
fn actions(
    w: &mut World,
    card: NodeIdx,
    def: &ViewDef,
    rs: RecordState,
    message: Signal<Option<Arc<str>>>,
    present: Rc<Presenting>,
    presented: bool,
) {
    let record = def.record;
    let delete = def.delete;
    let holder = collapsible(w, card, section_style(Dir::Column), move |w| {
        presented || !minimal(w, rs)
    });
    let session = present.session;
    let panel = collapsible(
        w,
        card,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        move |w| w.get(session).is_some(),
    );
    present::panel(w, panel, record, present.clone());
    let scope = w.current_scope();
    let open_record = w.rt.event_name(OPEN_RECORD);
    let edit_extensions = w.rt.event_name(EDIT_EXTENSIONS);
    let edit_effect = w.rt.event_name(EDIT_EFFECT);
    let trust_subject = w.rt.event_name(TRUST_SUBJECT);
    let simulate = w.rt.event_name(SIMULATE);
    let kind_field = w.schema.id("kind");
    w.effect(move |w| {
        if !presented && minimal(w, rs) {
            return;
        }
        let kind = kind_field
            .map(|f| w.cell(record, f).display())
            .unwrap_or_default();
        let present = present.clone();
        w.untrack(|w| {
            let h = w.label(
                holder,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                kit::text(kit::LEAD, kit::SAND_INK),
                "Record actions",
            );
            w.semantics(
                h,
                Semantics {
                    role: Role::Label,
                    name: Some("Record actions".into()),
                    ..Default::default()
                },
            );
            let row = w.node(
                holder,
                NodeKind::Box,
                section_style(Dir::Wrap),
                Visual::NONE,
            );
            let hosted = |w: &mut World| {
                w.node(
                    row,
                    NodeKind::Box,
                    LayoutStyle::row().gap(8.0),
                    Visual::NONE,
                )
            };
            if let Some(fiote) = w.ext::<lince_component_hosts::FioteControls>() {
                let b = hosted(w);
                (fiote.0)(w, b, record);
            }
            if let Some(location) = w.ext::<lince_component_hosts::LocationControls>() {
                let b = hosted(w);
                (location.0)(w, b, record);
            }
            if let Some(visibility) = w.ext::<lince_component_hosts::VisibilityControls>() {
                let b = hosted(w);
                (visibility.0)(w, b, record);
            }
            if matches!(&*kind, "person" | "organ") {
                let organ = &*kind == "organ";
                kit::boxed_button(w, row, "Inspect permitted Transfer experience", move |w| {
                    let root = w.rt.root();
                    w.emit(root, trust_subject, Rc::new(TrustSubject { record, organ }));
                });
            }
            kit::boxed_button(w, row, "Simulate", move |w| {
                let root = w.rt.root();
                w.emit(root, simulate, Rc::new(record));
            });
            if &*kind != "command" {
                let (p1, p2) = (present.clone(), present.clone());
                kit::boxed_button(w, row, present::OPEN, move |w| p1.open(w));
                kit::boxed_button(w, row, present::UNDO, move |w| p2.undo(w));
            }
            kit::boxed_button(w, row, "Edit Record data…", move |w| {
                w.emit(scope, open_record, Rc::new(record))
            });
            kit::boxed_button(w, row, "WGSL effect…", move |w| {
                let root = w.rt.root();
                w.emit(root, edit_effect, Rc::new(record));
            });
            kit::boxed_button(w, row, "Extensions…", move |w| {
                w.emit(scope, edit_extensions, Rc::new(record))
            });
            if let Some(source) = w.ext::<lince_component_hosts::RecordSourceCard>() {
                let s = w.node(
                    holder,
                    NodeKind::Box,
                    LayoutStyle::column().w(Sizing::Fill(1.0)),
                    Visual::NONE,
                );
                (source.0)(w, s, record);
            }
            if delete {
                lince_controls::icon::icon_button(
                    w,
                    row,
                    lince_controls::icon::Icon::Delete,
                    "Delete this Record",
                    move |w| {
                        w.set(message, None);
                        let id = w.delete_record(record);
                        w.on_receipt(id, move |w, result| {
                            if let Err(reason) = result {
                                w.set(message, Some(Arc::from(cut(&reason, MESSAGE_BYTES))));
                            }
                        });
                    },
                );
            }
        });
    });
}
