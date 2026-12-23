//! The Record card (`05y` §6, `05a` §3).
//!
//! Two shapes. A **template card** is compiled once from a field list: each property is shown as
//! a square or as text, displayed or editable, with its own size and one of five overflow modes
//! (clip, scroll down, scroll right, grow down, grow right; growing stops at the card's width),
//! and a local value shown when the Protein does not return the field ("show and fill locally":
//! a value of the item, never of the Record). The **Record card** has its own shape: title with
//! an accent border, identity, assertions, the filled properties, a toolbar, and an accordion of
//! the unfilled properties in four groups, whose state is kept per Record apart from the rows.

use lince_content::bus::{FieldId, RecordId, Value};
use lince_content::markdown;
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{Action, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Overflow, Sizing, TextStyle, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, FieldBinding, World};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// How a property is shown ("Switch between Square and text").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    Square,
    Text,
}

/// "Switch between display and editing the Record property".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Display,
    Edit,
}

/// "Cycle clipping, scrolling and growing".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Clip,
    ScrollDown,
    ScrollRight,
    GrowDown,
    GrowRight,
}

/// One property of a template card.
#[derive(Clone, Debug, PartialEq)]
pub struct Property {
    /// Field name in the Program's catalogue.
    pub field: Arc<str>,
    pub show: Show,
    pub mode: Mode,
    /// Width and height, 24–4,000 logical px.
    pub size: [f32; 2],
    pub fit: Fit,
    /// Shown when the Record has no value for the field (at most 4,096 characters).
    pub local: Option<Arc<str>>,
}

impl Property {
    /// A property shown as text, displayed, 280 × 40 (100 high for the body), scrolling down.
    pub fn text(field: &str) -> Property {
        let h = if field == "body" { 100.0 } else { 40.0 };
        Property {
            field: field.into(),
            show: Show::Text,
            mode: Mode::Display,
            size: [280.0, h],
            fit: Fit::ScrollDown,
            local: None,
        }
    }

    pub fn edit(mut self) -> Property {
        self.mode = Mode::Edit;
        self
    }

    pub fn square(mut self) -> Property {
        self.show = Show::Square;
        self
    }

    pub fn fit(mut self, f: Fit) -> Property {
        self.fit = f;
        self
    }

    pub fn local(mut self, v: &str) -> Property {
        self.local = Some(v.chars().take(4096).collect::<String>().into());
        self
    }
}

/// A template card: its width (80–8,000) and properties (at most 32).
#[derive(Clone, Debug, PartialEq)]
pub struct CardDef {
    pub width: f32,
    pub properties: Vec<Property>,
    /// "Include a delete Record button in every row Castle".
    pub delete: bool,
}

impl Default for CardDef {
    fn default() -> Self {
        CardDef {
            width: 320.0,
            properties: vec![Property::text("head").square(), Property::text("body")],
            delete: false,
        }
    }
}

pub use crate::look::{ACCENT, INK, MUTED};

/// A text style of the shared face at the old line height (1.2, Bevy's default).
pub fn text(size: f32, colour: u32) -> TextStyle {
    TextStyle {
        face: 0,
        size,
        line_height: 1.2,
        colour,
    }
}

/// A Record card's frame: the old canvas item's ("Sand background", "Sand border" at "Sand border
/// thickness", "Sand roundness"; no shadow).
fn card_visual() -> Visual {
    crate::look::card_visual()
}

/// Compiles a template card; returns the template id. Properties the catalogue does not know
/// show their local value only.
/// A template card's natural size, without its data (Dynamics' round 3): its width × (its
/// padding, its properties' heights, the gaps between its rows, and the delete label when it is
/// built). Exact for Clip and Scroll properties; a Grow property counts its own height, an
/// estimate, since text is not measured when a batch of 2,048 cards is spawned.
pub fn natural_size(def: &CardDef, delete_label: bool) -> [f32; 2] {
    let width = def.width.clamp(80.0, 8000.0);
    let mut rows = 0usize;
    let mut h = 2.0 * CARD_PAD;
    for p in def.properties.iter().take(32) {
        h += p.size[1].clamp(24.0, 4000.0);
        rows += 1;
    }
    if def.delete && delete_label {
        h += 13.0 * 1.2;
        rows += 1;
    }
    if rows > 1 {
        h += CARD_GAP * (rows - 1) as f32;
    }
    [width, h]
}

pub fn compile(w: &mut World, def: &CardDef, delete: Option<u32>) -> u32 {
    compile_in(w, def, delete, true)
}

/// [`compile`] without the card's own frame: the properties only, in a column with the card's
/// gaps, for a holder that is the frame (a Protein Area's card, whose actions are inside it).
pub fn compile_bare(w: &mut World, def: &CardDef, delete: Option<u32>) -> u32 {
    compile_in(w, def, delete, false)
}

/// The frame of a card whose holder draws it ([`compile_bare`]): its layout and its look.
pub fn frame_style(width: Option<f32>) -> (LayoutStyle, Visual) {
    let l = LayoutStyle::column()
        .w(width.map_or(Sizing::Fill(1.0), Sizing::Fixed))
        .h(Sizing::Fit)
        .pad(CARD_PAD)
        .gap(CARD_GAP);
    (l, card_visual())
}

fn compile_in(w: &mut World, def: &CardDef, delete: Option<u32>, framed: bool) -> u32 {
    let width = def.width.clamp(80.0, 8000.0);
    let ids: Vec<Option<FieldId>> = def
        .properties
        .iter()
        .map(|p| w.schema.id(&p.field))
        .collect();
    let mut t = w.template("card");
    let frame = if framed {
        t.node(
            None,
            LayoutStyle::column()
                .w(Sizing::Fixed(width))
                .h(Sizing::Fit)
                .pad(CARD_PAD)
                .gap(CARD_GAP)
                .min_w(80.0),
            card_visual(),
        )
    } else {
        t.node(
            None,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fit)
                .gap(CARD_GAP),
            Visual::NONE,
        )
    };
    let inner = width - 2.0 * CARD_PAD;
    for (p, fid) in def.properties.iter().take(32).zip(ids) {
        let [pw, ph] = [
            p.size[0].clamp(24.0, 4000.0).min(inner),
            p.size[1].clamp(24.0, 4000.0),
        ];
        let fill = if p.show == Show::Square {
            Visual {
                fill: crate::look::PANEL,
                ..Visual::NONE
            }
        } else {
            Visual::NONE
        };
        let cell = match p.fit {
            Fit::Clip => t.node(
                Some(frame),
                LayoutStyle::column().fixed(pw, ph).pad(PROPERTY_PAD).clip(),
                fill,
            ),
            Fit::ScrollDown => t.kind_node(
                Some(frame),
                NodeKind::Scroll,
                LayoutStyle::column()
                    .fixed(pw, ph)
                    .pad(PROPERTY_PAD)
                    .scroll_y(),
                fill,
            ),
            Fit::ScrollRight => {
                let mut l = LayoutStyle::row().fixed(pw, ph).pad(PROPERTY_PAD);
                l.overflow = [Overflow::Scroll, Overflow::Clip];
                t.kind_node(Some(frame), NodeKind::Scroll, l, fill)
            }
            Fit::GrowDown => t.node(
                Some(frame),
                LayoutStyle::column()
                    .w(Sizing::Fixed(pw))
                    .h(Sizing::Fit)
                    .min_h(ph)
                    .pad(PROPERTY_PAD),
                fill,
            ),
            Fit::GrowRight => t.node(
                Some(frame),
                LayoutStyle::row()
                    .w(Sizing::Fit)
                    .min_w(pw)
                    .h(Sizing::Fixed(ph))
                    .max_w(inner)
                    .pad(PROPERTY_PAD),
                fill,
            ),
        };
        let wrap = matches!(p.fit, Fit::GrowRight | Fit::ScrollRight);
        let tl = if wrap {
            LayoutStyle::default()
        } else {
            LayoutStyle::default().w(Sizing::Fill(1.0))
        };
        let local = p.local.clone().unwrap_or_else(|| Arc::from(""));
        match (p.mode, fid) {
            (_, None) => {
                t.label(cell, tl, text(DISPLAY, MUTED), &local);
            }
            (Mode::Display, Some(f)) => {
                t.field_text_or(cell, tl, text(DISPLAY, INK), f, &p.field, &local);
            }
            (Mode::Edit, Some(f)) => {
                let mut l = LayoutStyle::default().w(Sizing::Fill(1.0)).pad(EDITOR_PAD);
                l.min[1] = (ph - 2.0 * PROPERTY_PAD).max(24.0);
                let size = match &*p.field {
                    "title" => EDITOR,
                    "body" => BODY,
                    _ => FIELD_TEXT,
                };
                t.edit(
                    cell,
                    l,
                    crate::look::field_visual(),
                    text(size, INK),
                    f,
                    ph > 40.0,
                    &p.field,
                );
            }
        }
    }
    if def.delete
        && let Some(a) = delete
    {
        let del = t.label(
            frame,
            LayoutStyle::default(),
            text(13.0, MUTED),
            "Delete this Record",
        );
        t.on_click(del, a, "Delete this Record");
    }
    t.compile()
}

/// The accordion's groups and their properties, as the old Record card sorted them when it was
/// open: the dates, the people assigned and the estimate in "Planning", the work logs and timer
/// in "Work", the threads in "Discussion", and every other property in the first group.
pub const GROUPS: [(&str, &[&str]); 4] = [
    (
        "Identity and description",
        &[
            "slug",
            "quantity",
            "body",
            "kind",
            "concept",
            "unit",
            "organ",
            "place",
            "revision",
            "links",
            "extension",
        ],
    ),
    (
        "Planning",
        &["assignees", "start_date", "due_date", "estimate_min"],
    ),
    ("Work", &["work_logs", "work_timer", "spent_seconds"]),
    ("Discussion", &["threads"]),
];

/// The properties a closed card shows in its identity row whether or not they are filled.
const IDENTITY: [&str; 2] = ["slug", "quantity"];
/// The properties a closed card shows in its filled section when they are filled.
const FILLED: [&str; 7] = [
    "assignees",
    "start_date",
    "due_date",
    "estimate_min",
    "work_logs",
    "work_timer",
    "spent_seconds",
];

/// A property's title, as the Record schema names it.
fn title_of(key: &str) -> &str {
    match key {
        "head" => "Title",
        "body" => "Description",
        "slug" => "Slug",
        "quantity" => "Quantity",
        "assignees" => "Assignees",
        "start_date" => "Start",
        "due_date" => "Due",
        "estimate_min" => "Estimate (minutes)",
        "work_logs" => "Work logs",
        "work_timer" => "Work timer",
        "spent_seconds" => "Time spent",
        "threads" => "Threads and messages",
        other => other,
    }
}

/// The old Record card's measures: its padding and gaps, a property's padding, its label's and
/// its editor's type (the old text editor: 22 px, padded 6, the control border in the accent),
/// the toolbar's least height and the arrow's size.
pub(crate) const CARD_PAD: f32 = 12.0;
pub(crate) const CARD_GAP: f32 = 8.0;
const SECTION_GAP: f32 = 6.0;
const PROPERTY_PAD: f32 = 4.0;
const PROPERTY_MIN_W: f32 = 140.0;
const LABEL: f32 = lince_controls::look::SMALL;
const EDITOR: f32 = 22.0;
const EDITOR_PAD: f32 = 6.0;
/// A displayed property's text (the old 18 px).
const DISPLAY: f32 = 18.0;
const TITLE_MIN_H: f32 = 32.0;
/// The old text editor's line height.
const EDITOR_LINE: f32 = 1.25;
const FIELD_TEXT: f32 = lince_controls::look::INPUT;
const FIELD_PAD: f32 = lince_controls::look::INPUT_PAD;
const BODY: f32 = lince_controls::look::BODY;
const BODY_H: f32 = 280.0;
const TOOLBAR_MIN_H: f32 = 28.0;
const ARROW: f32 = 18.0;
const BAR_ICON: f32 = 14.0;
const GROUP_TITLE: f32 = 16.0;

/// View state kept apart from the rows, per Record (`05y` §6: "the accordion's state, per Record,
/// ... saved, so it survives the card being released and rebuilt").
pub struct ViewStore {
    scope: ScopeId,
    per_record: RefCell<FxHashMap<RecordId, CardState>>,
}

/// A card's view state: (accordion open, filled properties shown).
pub type CardState = (Signal<bool>, Signal<bool>);

impl ViewStore {
    pub fn new(w: &mut World) -> Self {
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        ViewStore {
            scope,
            per_record: RefCell::new(FxHashMap::default()),
        }
    }

    /// (accordion open, filled properties shown) of a Record's card.
    pub fn of(&self, w: &mut World, record: RecordId) -> (Signal<bool>, Signal<bool>) {
        if let Some(s) = self.per_record.borrow().get(&record) {
            return *s;
        }
        let s = w.within(self.scope, |w| (w.signal(false), w.signal(true)));
        self.per_record.borrow_mut().insert(record, s);
        s
    }

    /// The state to save: (Record, open, show filled), for cards whose state differs from the
    /// default.
    pub fn snapshot(&self, w: &World) -> Vec<(RecordId, bool, bool)> {
        let mut v: Vec<(RecordId, bool, bool)> = self
            .per_record
            .borrow()
            .iter()
            .filter_map(|(r, (o, f))| {
                let (o, f) = (w.peek(*o).unwrap_or(false), w.peek(*f).unwrap_or(true));
                (o || !f).then_some((*r, o, f))
            })
            .collect();
        v.sort_unstable_by_key(|x| x.0);
        v
    }

    /// Restores saved state.
    pub fn restore(&self, w: &mut World, saved: &[(RecordId, bool, bool)]) {
        for &(r, o, f) in saved {
            let (so, sf) = self.of(w, r);
            w.set(so, o);
            w.set(sf, f);
        }
    }
}

/// The old Record card's editor of a property: the Record's own cell through its text session,
/// in the old text editor's look.
/// The title is borderless at 22 px and wraps; the description is 14 px in a box 280 high; every
/// other property is one line of 16 px, padded 4, in the accent border.
fn editor(
    w: &mut World,
    parent: NodeIdx,
    key: &str,
    record: RecordId,
    field: FieldId,
    multiline: bool,
) -> NodeIdx {
    let (l, v, size) = match key {
        "title" => (
            LayoutStyle::default()
                .w(Sizing::Fill(1.0))
                .min_h(TITLE_MIN_H)
                .pad(EDITOR_PAD),
            Visual::NONE,
            EDITOR,
        ),
        "body" => (
            LayoutStyle::default()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(BODY_H))
                .pad(EDITOR_PAD)
                .scroll_y(),
            crate::look::field_visual(),
            BODY,
        ),
        _ => (
            LayoutStyle::default()
                .w(Sizing::Fill(1.0))
                .min_h(TITLE_MIN_H)
                .pad(FIELD_PAD),
            crate::look::field_visual(),
            FIELD_TEXT,
        ),
    };
    let style = if key == "title" {
        TextStyle {
            line_height: EDITOR_LINE,
            ..text(size, INK)
        }
    } else {
        text(size, INK)
    };
    let f = w.field(
        parent,
        l,
        v,
        style,
        FieldBinding::Cell { record, field },
        multiline,
    );
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = 65_536;
    }
    w.semantics(
        f,
        Semantics {
            role: Role::TextInput,
            name: Some(key.to_string().into()),
            ..Default::default()
        },
    );
    f
}

/// A property as the old Record card showed it: its title over its editor, padded, at least
/// 140 wide and growing to share its line.
fn property_box(
    w: &mut World,
    parent: NodeIdx,
    key: &'static str,
    record: RecordId,
    field: FieldId,
) {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .min_w(PROPERTY_MIN_W)
            .pad(PROPERTY_PAD),
        Visual::NONE,
    );
    let l = w.label(b, LayoutStyle::default(), text(LABEL, INK), title_of(key));
    w.semantics(
        l,
        Semantics {
            role: Role::Label,
            name: Some(key.into()),
            ..Default::default()
        },
    );
    editor(w, b, key, record, field, false);
}

/// Whether a value counts as filled, as the old card counted it: a quantity of 0 does not.
fn filled(key: &str, v: &Value) -> bool {
    match v {
        Value::None => false,
        Value::Text(t) => {
            !matches!(t.trim(), "" | "[]" | "{}" | "null")
                && !(key == "quantity" && t.trim() == "0")
        }
        Value::Int(0) => key != "quantity" && key != "spent_seconds",
        Value::Float(f) => *f != 0.0 || (key != "quantity" && key != "spent_seconds"),
        _ => true,
    }
}

/// A divider of the toolbar: a line of the accent, growing.
fn divider(w: &mut World, parent: NodeIdx) {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(1.0)),
        Visual {
            fill: lince_controls::look::DIVIDER,
            ..Visual::NONE
        },
    );
}

/// A borderless button of the toolbar.
fn bar_button(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    size: f32,
    label: impl FnMut(&mut World) -> Arc<str> + 'static,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .min_h(TOOLBAR_MIN_H)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    w.bound_label(b, LayoutStyle::default(), text(size, INK), label);
    w.on_click(b, Action::Fn(Rc::new(move |w: &mut World, _| f(w))));
    w.rows.handlers.entry(b).or_default().focusable = true;
    w.semantics(
        b,
        Semantics {
            role: Role::Button,
            name: Some(name.to_string().into()),
            ..Default::default()
        },
    );
    b
}

/// The Record card (`05y` §6 "A Record card has a fixed shape of its own").
pub fn record_card(views: Rc<ViewStore>) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let Some(record) = w.items.get(&item).and_then(|i| i.record) else {
            return;
        };
        record_card_body(w, root, record, &views);
    })
}

/// A Record's body text as a paragraph (a composition's Record part in description mode).
pub fn description(w: &mut World, parent: NodeIdx, record: RecordId) {
    let Some(body) = w.schema.id("body") else {
        return;
    };
    let holder = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).pad(8.0),
        Visual::NONE,
    );
    w.semantics(
        holder,
        Semantics {
            role: Role::Group,
            name: Some("description".into()),
            ..Default::default()
        },
    );
    let look = md_look(w);
    let blocks = w.memo(move |w| {
        let t = w.cell(record, body).display();
        let head = cut(&t, markdown::INLINE_PARSE_BYTES);
        let mut b = markdown::parse(head);
        b.truncate(CARD_BLOCKS);
        Arc::<[markdown::Block]>::from(b)
    });
    let on_task: markdown::TaskFn = Rc::new(move |w: &mut World, b: &markdown::Block| {
        let src = w.store.peek(record, body).display();
        if let Some((r, s)) = markdown::toggle_task(&src, b) {
            w.edit_text(record, body, r.start, r.len(), s);
        }
    });
    w.effect(move |w| {
        let b = w.read(blocks);
        w.markdown(
            holder,
            LayoutStyle::column().w(Sizing::Fill(1.0)),
            &b,
            &look,
            Some(on_task.clone()),
        );
    });
}

/// The most blocks a card shows of a body.
pub const CARD_BLOCKS: usize = 24;

/// The first `max` bytes of `t`, cut at a line break when there is one (else at a character).
fn cut(t: &str, max: usize) -> &str {
    if t.len() <= max {
        return t;
    }
    let mut end = max;
    while !t.is_char_boundary(end) {
        end -= 1;
    }
    match t[..end].rfind('\n') {
        Some(n) if n > 0 => &t[..n],
        _ => &t[..end],
    }
}

/// How a body's Markdown looks in a card.
pub fn md_look(w: &World) -> markdown::MdLook {
    markdown::MdLook {
        body: text(13.0, INK),
        mono: TextStyle {
            face: w.mono_face,
            size: 12.0,
            line_height: 1.35,
            colour: INK,
        },
        strong: INK,
        emphasis: INK,
        link: ACCENT,
        code: crate::look::CODE,
        muted: MUTED,
        code_fill: crate::look::RAISED,
        rule: crate::look::CARD_EDGE,
    }
}

/// A Record's whole body as a long document (a Record's own page, `05b` §6): cut into blocks on
/// a worker when long, here when short; a measured virtual list of blocks, so only the blocks
/// near the viewport have rows and an edit rebuilds only the blocks it changed.
pub fn body_document(
    w: &mut World,
    parent: NodeIdx,
    l: LayoutStyle,
    record: RecordId,
) -> Option<NodeIdx> {
    let body = w.schema.id("body")?;
    let look = md_look(w);
    let blocks: Signal<Arc<[markdown::Block]>> = w.signal(Arc::from([]));
    let job: Rc<std::cell::Cell<Option<lince_content::jobs::JobId>>> = Rc::default();
    w.effect(move |w| {
        let t = w.cell(record, body).display();
        if let Some(j) = job.take() {
            w.cancel_job(j);
        }
        if t.len() <= markdown::INLINE_PARSE_BYTES {
            let b = Arc::<[markdown::Block]>::from(markdown::parse(&t));
            if w.peek(blocks).as_deref() != Some(&*b) {
                w.set(blocks, b);
            }
        } else {
            let j2 = job.clone();
            let id = w.job(
                move || Arc::<[markdown::Block]>::from(markdown::parse(&t)),
                move |w: &mut World, b: Arc<[markdown::Block]>| {
                    j2.set(None);
                    w.set(blocks, b);
                },
            );
            job.set(Some(id));
        }
    });
    let on_task: markdown::TaskFn = Rc::new(move |w: &mut World, b: &markdown::Block| {
        let src = w.store.peek(record, body).display();
        if let Some((r, s)) = markdown::toggle_task(&src, b) {
            w.edit_text(record, body, r.start, r.len(), s);
        }
    });
    let copy = Rc::new(move |w: &mut World| {
        let source = w.store.peek(record, body).display();
        w.copy_text(&source);
    });
    Some(w.markdown_list_with_copy(parent, l, Visual::NONE, blocks, look, Some(on_task), Some(copy)))
}

/// A card's text as a program takes it: its title, then its body after a blank line.
pub fn card_text(
    w: &World,
    record: RecordId,
    head: Option<FieldId>,
    body: Option<FieldId>,
) -> String {
    let title = head
        .map(|f| w.store.peek(record, f).display())
        .unwrap_or_default();
    let body = body
        .map(|f| w.store.peek(record, f).display())
        .unwrap_or_default();
    if body.trim().is_empty() {
        title.to_string()
    } else {
        format!("{title}\n\n{body}")
    }
}

/// A Record to call (a composition's Record part in call mode): its title and what is not there
/// yet (calls are not built yet).
pub fn call_placeholder(w: &mut World, parent: NodeIdx, record: RecordId) {
    let frame = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).pad(8.0).gap(4.0),
        card_visual(),
    );
    let head = w.schema.id("head");
    let t = w.bound_label(
        frame,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        text(14.0, INK),
        move |w| head.map_or_else(|| Arc::from(""), |f| w.cell(record, f).display()),
    );
    w.semantics(
        t,
        Semantics {
            role: Role::Label,
            name: Some("title".into()),
            ..Default::default()
        },
    );
    w.label(
        frame,
        LayoutStyle::default(),
        text(12.0, MUTED),
        "Calls are not available here yet",
    );
}

/// A relation view's Record card, as the old relation Castle's ("Title only", `hide_filled`, at
/// `relation_castle.rs` of `51684cbe`): the card's frame and its title's editor alone, with no
/// line under it; the old toolbar and actions did not show on a relation card. A colour rule's
/// tint (`lince_content::tint::Tints`) colours its background, border and text.
pub fn record_card_title(w: &mut World, root: NodeIdx, record: RecordId, area: ItemId) -> NodeIdx {
    let frame = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fit)
            .pad(CARD_PAD),
        card_visual(),
    );
    let Some(head) = w.schema.id("head") else {
        return frame;
    };
    let title = editor(w, frame, "title", record, head, true);
    let body = w.schema.id("body");
    w.drag_out(
        frame,
        Rc::new(move |w: &mut World, _| {
            Some(lince_content::drag::DragOffer::text(&card_text(
                w,
                record,
                Some(head),
                body,
            )))
        }),
        None,
    );
    let tints = lince_content::tint::Tints::of(w, area);
    let mut shown = lince_content::template::InstanceTint::default();
    w.effect(move |w| {
        let tint = w.get(tints).cards.get(&record).copied().unwrap_or_default();
        if tint == shown {
            return;
        }
        shown = tint;
        w.untrack(|w| {
            let mut v = card_visual();
            v.fill = tint.background.unwrap_or(v.fill);
            if let Some(c) = tint.border {
                v.border_colour = c;
                v.border = v.border.max(1.0);
            }
            w.set_visual(frame, v);
            if let Some(f) = w.fields.get_mut(&title) {
                f.field.style.colour = tint.text.unwrap_or(INK);
            }
            w.field_changed(title);
        });
    });
    frame
}

/// The Record card's shape under `root`, for `record`: what [`record_card`] builds, and what a
/// composition's Record part shows once its reference resolves.
/// Returns the card's frame: a holder adds the Record's actions at its end, as the old card had
/// them.
pub fn record_card_body(
    w: &mut World,
    root: NodeIdx,
    record: RecordId,
    views: &Rc<ViewStore>,
) -> NodeIdx {
    {
        let (open, show_filled) = views.of(w, record);
        let frame = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fit)
                .pad(CARD_PAD)
                .gap(CARD_GAP),
            card_visual(),
        );
        let section = |w: &mut World, dir: LayoutStyle| {
            w.node(
                frame,
                NodeKind::Box,
                dir.w(Sizing::Fill(1.0)).gaps(CARD_GAP, SECTION_GAP),
                Visual::NONE,
            )
        };
        let id = |w: &World, key: &str| w.schema.id(key);
        let title = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)),
            Visual::NONE,
        );
        let head = id(w, "head");
        if let Some(f) = head {
            editor(w, title, "title", record, f, true);
        }
        let line = w.node(
            title,
            NodeKind::Box,
            LayoutStyle::default()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(1.0)),
            Visual {
                fill: lince_controls::look::DIVIDER,
                ..Visual::NONE
            },
        );
        w.effect(move |w| {
            let minimal = !w.get(show_filled) && !w.get(open);
            w.untrack(|w| {
                w.set_layout(
                    line,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(if minimal { 0.0 } else { 1.0 })),
                )
            });
        });
        let body = id(w, "body");
        w.drag_out(
            title,
            Rc::new(move |w: &mut World, _| {
                Some(lince_content::drag::DragOffer::text(&card_text(
                    w, record, head, body,
                )))
            }),
            None,
        );
        let closed = section(w, LayoutStyle::column());
        let asserts = id(w, "assertions");
        let fields: Vec<(&'static str, FieldId)> = FILLED
            .iter()
            .filter_map(|k| Some((*k, id(w, k)?)))
            .collect();
        let identity: Vec<(&'static str, FieldId)> = IDENTITY
            .iter()
            .filter_map(|k| Some((*k, id(w, k)?)))
            .collect();
        let shown_filled = w.memo(move |w| {
            fields
                .iter()
                .filter(|(k, f)| filled(k, &w.cell(record, *f)))
                .copied()
                .collect::<Vec<_>>()
        });
        w.effect(move |w| {
            let (open, shown) = (w.get(open), w.get(show_filled));
            let dated = w.read(shown_filled);
            if open {
                return;
            }
            let identity = identity.clone();
            w.untrack(move |w| {
                if shown {
                    let row = w.node(
                        closed,
                        NodeKind::Box,
                        LayoutStyle::wrap()
                            .w(Sizing::Fill(1.0))
                            .gaps(CARD_GAP, SECTION_GAP),
                        Visual::NONE,
                    );
                    for (k, f) in identity {
                        property_box(w, row, k, record, f);
                    }
                    match w.ext::<lince_component_hosts::AssertionEditor>() {
                        Some(e) => {
                            let slot = w.node(
                                closed,
                                NodeKind::Box,
                                LayoutStyle::column().w(Sizing::Fill(1.0)).pad(PROPERTY_PAD),
                                Visual::NONE,
                            );
                            (e.0)(w, slot, record, true);
                        }
                        None => {
                            let l = w.bound_label(
                                closed,
                                LayoutStyle::default().w(Sizing::Fill(1.0)),
                                text(LABEL, INK),
                                move |w| {
                                    asserts
                                        .map(|f| w.cell(record, f).display())
                                        .unwrap_or_default()
                                },
                            );
                            w.semantics(
                                l,
                                Semantics {
                                    role: Role::Label,
                                    name: Some("assertions".into()),
                                    ..Default::default()
                                },
                            );
                        }
                    }
                }
                let kept: Vec<_> = dated
                    .iter()
                    .filter(|(k, _)| shown || matches!(*k, "start_date" | "due_date"))
                    .copied()
                    .collect();
                if !kept.is_empty() {
                    let row = w.node(
                        closed,
                        NodeKind::Box,
                        LayoutStyle::wrap()
                            .w(Sizing::Fill(1.0))
                            .gaps(CARD_GAP, SECTION_GAP),
                        Visual::NONE,
                    );
                    for (k, f) in kept {
                        property_box(w, row, k, record, f);
                    }
                }
            });
        });
        let bar = section(w, LayoutStyle::row().align(Align::Start, Align::Centre));
        divider(w, bar);
        let all: Vec<(&'static str, FieldId)> = GROUPS
            .iter()
            .flat_map(|(_, p)| p.iter())
            .filter(|k| !IDENTITY.contains(k))
            .filter_map(|k| Some((*k, id(w, k)?)))
            .collect();
        let unfilled = w.memo(move |w| all.iter().any(|(k, f)| !filled(k, &w.cell(record, *f))));
        let arrow = w.node(bar, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
        w.effect(move |w| {
            if !(w.read(unfilled) || !w.get(show_filled)) {
                return;
            }
            w.untrack(|w| {
                bar_button(
                    w,
                    arrow,
                    "Show or hide properties",
                    ARROW,
                    move |w| Arc::from(if w.get(open) { "⌃" } else { "⌄" }),
                    move |w| {
                        let v = w.peek(open).unwrap_or(false);
                        w.set(open, !v);
                    },
                );
            });
        });
        bar_button(
            w,
            bar,
            "Move filled properties into or out of the accordion",
            BAR_ICON,
            move |w| {
                Arc::from(if w.get(show_filled) {
                    "Title only"
                } else {
                    "Show filled properties"
                })
            },
            move |w| {
                let v = w.peek(show_filled).unwrap_or(true);
                w.set(show_filled, !v);
            },
        );
        divider(w, bar);
        let lower = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)),
            Visual::NONE,
        );
        let acc = w.node(
            lower,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .gaps(CARD_GAP, SECTION_GAP),
            Visual::NONE,
        );
        w.effect(move |w| {
            if !w.get(open) {
                return;
            }
            w.untrack(|w| {
                for (group, props) in GROUPS {
                    let g = w.node(
                        acc,
                        NodeKind::Box,
                        LayoutStyle::wrap()
                            .w(Sizing::Fill(1.0))
                            .gaps(CARD_GAP, SECTION_GAP),
                        Visual::NONE,
                    );
                    let h = w.label(
                        g,
                        LayoutStyle::default().w(Sizing::Fill(1.0)),
                        text(GROUP_TITLE, INK),
                        group,
                    );
                    w.semantics(
                        h,
                        Semantics {
                            role: Role::Label,
                            name: Some(group.into()),
                            ..Default::default()
                        },
                    );
                    for &p in props {
                        if p == "body" {
                            continue;
                        }
                        if let Some(f) = w.schema.id(p) {
                            property_box(w, g, p, record, f);
                        }
                    }
                    if group == GROUPS[0].0 {
                        if let Some(e) = w.ext::<lince_component_hosts::AssertionEditor>() {
                            let slot = w.node(
                                g,
                                NodeKind::Box,
                                LayoutStyle::column().w(Sizing::Fill(1.0)),
                                Visual::NONE,
                            );
                            (e.0)(w, slot, record, true);
                        }
                        if let Some(f) = body {
                            let b = w.node(
                                g,
                                NodeKind::Box,
                                LayoutStyle::column().w(Sizing::Fill(1.0)).pad(PROPERTY_PAD),
                                Visual::NONE,
                            );
                            editor(w, b, "body", record, f, true);
                        }
                    }
                }
            });
        });
        let desc = w.node(
            lower,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)),
            Visual::NONE,
        );
        let raw = w.signal(false);
        let written =
            w.memo(move |w| body.is_some_and(|f| !w.cell(record, f).display().trim().is_empty()));
        w.effect(move |w| {
            if w.get(open) || !w.get(show_filled) {
                return;
            }
            let Some(f) = body else { return };
            let editing = w.get(raw);
            let written = w.read(written);
            w.untrack(|w| {
                let shown = w.node(
                    desc,
                    NodeKind::Box,
                    LayoutStyle::column()
                        .w(Sizing::Fill(1.0))
                        .pad(PROPERTY_PAD)
                        .gaps(CARD_GAP, SECTION_GAP),
                    Visual::NONE,
                );
                let modes = w.node(
                    shown,
                    NodeKind::Box,
                    LayoutStyle::wrap()
                        .w(Sizing::Fill(1.0))
                        .gaps(CARD_GAP, SECTION_GAP),
                    Visual::NONE,
                );
                for (name, to) in [("Raw", true), ("Pretty", false)] {
                    crate::parts::button(w, modes, name, move |w| w.set(raw, to));
                }
                if editing {
                    editor(w, shown, "body", record, f, true);
                } else if written {
                    description(w, shown, record);
                }
            });
        });
        frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Program's relation card (`card_for(["head", "quantity", "kind"], [280, 112])`): three
    /// clipped lines of 72 / 3 px, the old card's padding of 12 and gaps of 8, in a 280 px card
    /// are 280 × 112.
    #[test]
    fn a_card_knows_its_natural_size_without_its_data() {
        let line = 72.0 / 3.0;
        let def = CardDef {
            width: 280.0,
            properties: ["head", "quantity", "kind"]
                .iter()
                .map(|f| Property {
                    size: [256.0, line],
                    fit: Fit::Clip,
                    ..Property::text(f)
                })
                .collect(),
            delete: false,
        };
        let [w, h] = natural_size(&def, false);
        assert_eq!(w, 280.0);
        assert!((h - 112.0).abs() < 1e-3, "{h}");
        let del = CardDef {
            delete: true,
            ..def
        };
        assert!((natural_size(&del, true)[1] - (112.0 + 13.0 * 1.2 + 8.0)).abs() < 1e-3);
        assert!((natural_size(&del, false)[1] - 112.0).abs() < 1e-3);
    }
}
