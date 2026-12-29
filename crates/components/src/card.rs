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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    Square,
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Display,
    Edit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Clip,
    ScrollDown,
    ScrollRight,
    GrowDown,
    GrowRight,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Property {
    pub field: Arc<str>,
    pub show: Show,
    pub mode: Mode,
    pub size: [f32; 2],
    pub fit: Fit,
    pub local: Option<Arc<str>>,
}

impl Property {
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

#[derive(Clone, Debug, PartialEq)]
pub struct CardDef {
    pub width: f32,
    pub properties: Vec<Property>,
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

pub fn text(size: f32, colour: u32) -> TextStyle {
    TextStyle {
        face: 0,
        size,
        line_height: 1.2,
        colour,
    }
}

fn card_visual() -> Visual {
    crate::look::card_visual()
}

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

pub fn compile_bare(w: &mut World, def: &CardDef, delete: Option<u32>) -> u32 {
    compile_in(w, def, delete, false)
}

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

const IDENTITY: [&str; 2] = ["slug", "quantity"];
const FILLED: [&str; 7] = [
    "assignees",
    "start_date",
    "due_date",
    "estimate_min",
    "work_logs",
    "work_timer",
    "spent_seconds",
];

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

pub(crate) const CARD_PAD: f32 = 12.0;
pub(crate) const CARD_GAP: f32 = 8.0;
const SECTION_GAP: f32 = 6.0;
const PROPERTY_PAD: f32 = 4.0;
const PROPERTY_MIN_W: f32 = 140.0;
const LABEL: f32 = lince_controls::look::SMALL;
const EDITOR: f32 = 22.0;
const EDITOR_PAD: f32 = 6.0;
const DISPLAY: f32 = 18.0;
const TITLE_MIN_H: f32 = 32.0;
const EDITOR_LINE: f32 = 1.25;
const FIELD_TEXT: f32 = lince_controls::look::INPUT;
const FIELD_PAD: f32 = lince_controls::look::INPUT_PAD;
const BODY: f32 = lince_controls::look::BODY;
const BODY_H: f32 = 280.0;
const TOOLBAR_MIN_H: f32 = 28.0;
const ARROW: f32 = 18.0;
const BAR_ICON: f32 = 14.0;
const GROUP_TITLE: f32 = 16.0;

pub struct ViewStore {
    scope: ScopeId,
    per_record: RefCell<FxHashMap<RecordId, CardState>>,
}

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

    pub fn of(&self, w: &mut World, record: RecordId) -> (Signal<bool>, Signal<bool>) {
        if let Some(s) = self.per_record.borrow().get(&record) {
            return *s;
        }
        let s = w.within(self.scope, |w| (w.signal(false), w.signal(true)));
        self.per_record.borrow_mut().insert(record, s);
        s
    }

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

    pub fn restore(&self, w: &mut World, saved: &[(RecordId, bool, bool)]) {
        for &(r, o, f) in saved {
            let (so, sf) = self.of(w, r);
            w.set(so, o);
            w.set(sf, f);
        }
    }
}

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
            .min_w(lince_controls::look::MIN_TARGET)
            .min_h(TOOLBAR_MIN_H)
            .align(Align::Centre, Align::Centre),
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

pub fn record_card(views: Rc<ViewStore>) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let Some(record) = w.items.get(&item).and_then(|i| i.record) else {
            return;
        };
        record_card_body(w, root, record, &views);
    })
}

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

pub const CARD_BLOCKS: usize = 24;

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

pub const ORBIT_DOT: u32 = lince_content::style::rgba(98, 98, 104, 255);

pub(crate) fn orbit_dot(
    w: &mut World,
    root: NodeIdx,
    record: RecordId,
    area: ItemId,
    active: Signal<Option<RecordId>>,
) {
    let visual = |fill| Visual {
        fill,
        radius: 16.,
        ..Visual::NONE
    };
    let dot = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.)),
        visual(ORBIT_DOT),
    );
    let name = w
        .schema
        .id("head")
        .map(|head| w.store.peek(record, head).display());
    lince_controls::look::make_button(w, dot, name, move |w| {
        crate::protein::pick_record(w, area, record)
    });
    w.rows.handlers.entry(dot).or_default().drag = true;
    let tints = lince_content::tint::Tints::of(w, area);
    let mut shown = ORBIT_DOT;
    w.effect(move |w| {
        let tint = w.get(tints).cards.get(&record).copied().unwrap_or_default();
        let fill = if w.get(active) == Some(record) {
            lince_controls::look::ACCENT
        } else {
            tint.background.unwrap_or(ORBIT_DOT)
        };
        if fill != shown {
            shown = fill;
            w.set_visual(dot, visual(fill));
        }
    });
}

pub fn record_card_title(
    w: &mut World,
    root: NodeIdx,
    record: RecordId,
    area: ItemId,
    active: Signal<Option<RecordId>>,
) -> NodeIdx {
    let frame = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad_xy(CARD_PAD, 8.0)
            .clip(),
        card_visual(),
    );
    let Some(head) = w.schema.id("head") else {
        return frame;
    };
    let title = w.bound_label(
        frame,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .clip(),
        text(18.0, INK),
        move |w| w.cell(record, head).display(),
    );
    let name = w.store.peek(record, head).display();
    lince_controls::look::make_button(w, frame, Some(name), move |w| {
        crate::protein::pick_record(w, area, record);
    });
    w.rows.handlers.entry(frame).or_default().drag = true;
    let tints = lince_content::tint::Tints::of(w, area);
    let mut shown = (lince_content::template::InstanceTint::default(), false);
    w.effect(move |w| {
        let tint = w.get(tints).cards.get(&record).copied().unwrap_or_default();
        let selected = w.get(active) == Some(record);
        if (tint, selected) == shown {
            return;
        }
        shown = (tint, selected);
        w.untrack(|w| {
            let mut v = card_visual();
            v.fill = tint.background.unwrap_or(v.fill);
            if let Some(c) = tint.border {
                v.border_colour = c;
                v.border = v.border.max(1.0);
            }
            if selected {
                v.border = 3.0;
                v.border_colour = lince_controls::look::ACCENT;
            }
            w.set_visual(frame, v);
            let scope = w.styles.scope_of(w.rows.item[title as usize]);
            let style = w
                .styles
                .intern_text_in(scope, text(18.0, tint.text.unwrap_or(INK)));
            w.set_text_style(title, style);
        });
    });
    frame
}

pub fn record_card_body(
    w: &mut World,
    root: NodeIdx,
    record: RecordId,
    views: &Rc<ViewStore>,
) -> NodeIdx {
    record_card_with_owner(w, root, record, views, None)
}

pub(crate) fn record_card_with_owner(
    w: &mut World,
    root: NodeIdx,
    record: RecordId,
    views: &Rc<ViewStore>,
    owner: Option<ItemId>,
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
            if let Some(area) = owner {
                w.bound_label(
                    title,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fit)
                        .clip(),
                    text(18.0, INK),
                    move |w| w.cell(record, f).display(),
                );
                let name = w.store.peek(record, f).display();
                lince_controls::look::make_button(w, title, Some(name), move |w| {
                    crate::protein::pick_record(w, area, record);
                });
                w.rows.handlers.entry(title).or_default().drag = true;
            } else {
                editor(w, title, "title", record, f, true);
            }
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
        if owner.is_none() {
            w.drag_out(
                title,
                Rc::new(move |w: &mut World, _| {
                    Some(lince_content::drag::DragOffer::text(&card_text(
                        w, record, head, body,
                    )))
                }),
                None,
            );
        }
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
