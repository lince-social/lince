pub mod panel;

use crate::card::{self, CardDef, Fit, MUTED, Mode, Property, Show};
use lince_content::bus::{FieldId, RecordId, RowKey, SubDemand, SubId, Value};
use lince_content::place::{Arrangement, OrbitPage, SpawnMode, SpawnRow};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{Action, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::view_state::PerItem;
use lince_content::vocab::{AreaRules, GraphLayout, ItemId, RecordSet};
use lince_content::world::{Builder, World};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Cards,
    Relation,
    MatchOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeColour {
    Warm,
    Gray,
    Green,
    Gold,
    Accent,
}

impl NodeColour {
    const DEFAULTS: [Self; 3] = [Self::Warm, Self::Gray, Self::Green];

    fn fill(self) -> u32 {
        use lince_content::theme::{colour, slot};
        match self {
            Self::Warm => colour(slot::ERROR),
            Self::Gray => card::ORBIT_DOT,
            Self::Green => colour(slot::CLOCK_EVENT),
            Self::Gold => colour(slot::WARNING),
            Self::Accent => colour(slot::ACCENT),
        }
    }
}

fn sign_index(value: &Value) -> usize {
    let number = match value {
        Value::Int(n) => *n as f64,
        Value::Float(n) => *n,
        Value::Text(s) => s.trim().parse::<f64>().unwrap_or_default(),
        _ => 0.,
    };
    if !number.is_finite() || number == 0. {
        1
    } else if number < 0. {
        0
    } else {
        2
    }
}

#[derive(Clone, Copy)]
pub(crate) struct OrbitInk {
    area: ItemId,
    active: Signal<Option<RecordId>>,
    quantity: Option<FieldId>,
    live: Option<Signal<ProteinDef>>,
    tints: Signal<Rc<lince_content::tint::AreaTints>>,
}

impl OrbitInk {
    pub(crate) fn fill(self, w: &mut World, r: RecordId) -> u32 {
        w.track_theme();
        let fill = if w.get(self.active) == Some(r) {
            lince_controls::look::ACCENT
        } else if let Some(fill) = w.get(self.tints).cards.get(&r).and_then(|t| t.background) {
            fill
        } else {
            let quantity = self.quantity.map(|f| w.cell(r, f)).unwrap_or_default();
            let palette = self
                .live
                .map_or(NodeColour::DEFAULTS, |s| w.with(s, |d| d.quantity_colours));
            palette[sign_index(&quantity)].fill()
        };
        w.theme_of(self.area).colour(fill)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProteinDef {
    pub title: Arc<str>,
    pub query: Arc<str>,
    pub sub: SubId,
    pub card: CardDef,
    pub columns: u16,
    pub gap: f32,
    pub group_x: Option<Arc<str>>,
    pub group_y: Option<Arc<str>>,
    pub spawn: SpawnMode,
    pub view: View,
    pub orbit: bool,
    pub title_limit: usize,
    pub quantity_colours: [NodeColour; 3],
    pub link_names: bool,
    pub arrows: bool,
    pub listen_record_selection: bool,
    pub record_cards: bool,
    pub closest_date: bool,
    pub effects: bool,
    pub enabled: bool,
    pub colour: Option<u32>,
}

pub use lince_content::place::{PICK_RECORD, pick_record};

pub const RECORD_SELECTED: &str = "Record selected";
const ORBIT_LINK: u32 = lince_content::theme::faded(crate::look::INK, 72);
pub const UNSAVED_EDITS: &str =
    "Save the current Record edits before selecting another occurrence.";

impl ProteinDef {
    pub fn new(title: &str, query: &str, sub: SubId) -> ProteinDef {
        ProteinDef {
            title: title.into(),
            query: query.into(),
            sub,
            card: CardDef::default(),
            columns: 1,
            gap: 16.0,
            group_x: None,
            group_y: None,
            spawn: SpawnMode::AtSource,
            view: View::Cards,
            orbit: false,
            title_limit: 28,
            quantity_colours: NodeColour::DEFAULTS,
            link_names: true,
            arrows: false,
            listen_record_selection: false,
            record_cards: false,
            closest_date: false,
            effects: false,
            enabled: true,
            colour: None,
        }
    }
}

pub const OPEN_RECORD: &str = "open-record";
pub const SIMULATE: &str = "open-simulation";
pub const EDIT_EFFECT: &str = "edit-effect";
pub const EDIT_EXTENSIONS: &str = "edit-extensions";
pub const MADE: &str = "protein-area-made";
pub const REMOVED: &str = "protein-area-removed";
pub const DEFAULT_QUERY: &str = r#"{"source":"record","where":[{"all":[]}],"limit":100}"#;
pub const AREA_FILL: u32 = lince_content::theme::faded(crate::look::ACCENT, 128);
pub const AREA_EDGE: u32 = lince_content::theme::faded(crate::look::ACCENT, 64);
const CAPTION: f32 = 12.0;

fn half(c: u32) -> u32 {
    let ch = |s: u32| ((c >> s) & 0xff) / 2;
    ch(0) | (ch(8) << 8) | (ch(16) << 16) | (ch(24) << 24)
}
pub const ACTIONS_H: f32 = 30.0;
const ACTION_PAD: [f32; 2] = [8.0, 5.0];
const ACTION_TEXT: f32 = 14.0;
const ACTION_GAP: [f32; 2] = [8.0, 6.0];
const ACTIONS_TITLE: f32 = 16.0;
pub const RECORD_CARD_H: f32 = 220.0;
pub const TITLE_CARD: [f32; 2] = [320.0, 64.0];
pub const WIDTH: (f32, f32) = (80.0, 8_000.0);
pub const COLUMNS: (f32, f32) = (1.0, 32.0);
pub const GAP: (f32, f32) = (0.0, 400.0);
pub const SIDE: (f32, f32) = (24.0, 4_000.0);
pub const HISTORY: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct Presentation {
    pub name: Arc<str>,
    pub card: CardDef,
    pub record_cards: bool,
}

pub fn presets() -> Vec<Presentation> {
    let sand = |name: &str, field: &str| Presentation {
        name: name.into(),
        card: CardDef {
            width: 240.0,
            properties: vec![Property {
                size: [216.0, if field == "body" { 100.0 } else { 40.0 }],
                fit: Fit::GrowDown,
                ..Property::text(field)
            }],
            delete: false,
        },
        record_cards: false,
    };
    let task: Vec<Property> = [
        "head",
        "body",
        "quantity",
        "assignees",
        "start_date",
        "due_date",
        "estimate_min",
    ]
    .iter()
    .map(|f| {
        if matches!(*f, "assignees") {
            Property::text(f)
        } else {
            Property::text(f).edit()
        }
    })
    .collect();
    vec![
        sand("Title Sand", "head"),
        sand("Text Sand", "body"),
        Presentation {
            name: "Description Castle".into(),
            card: CardDef {
                width: 320.0,
                properties: vec![
                    Property::text("head"),
                    Property::text("body").fit(Fit::GrowDown),
                ],
                delete: false,
            },
            record_cards: false,
        },
        Presentation {
            name: "Task Castle".into(),
            card: CardDef {
                width: 320.0,
                properties: task,
                delete: false,
            },
            record_cards: false,
        },
        Presentation {
            name: "Record Castle".into(),
            card: CardDef::default(),
            record_cards: true,
        },
    ]
}

fn fit_word(f: Fit) -> &'static str {
    match f {
        Fit::Clip => "clip",
        Fit::ScrollDown => "scroll-down",
        Fit::ScrollRight => "scroll-right",
        Fit::GrowDown => "grow-down",
        Fit::GrowRight => "grow-right",
    }
}

pub fn to_json(def: &ProteinDef) -> String {
    let properties: Vec<serde_json::Value> = def
        .card
        .properties
        .iter()
        .map(|p| {
            serde_json::json!({
                "field": &*p.field,
                "show": if p.show == Show::Square { "square" } else { "text" },
                "mode": if p.mode == Mode::Edit { "edit" } else { "display" },
                "size": [p.size[0], p.size[1]],
                "fit": fit_word(p.fit),
                "local": p.local.as_deref(),
            })
        })
        .collect();
    let view = match def.view {
        View::Cards => "cards",
        View::Relation => "relation",
        View::MatchOnly => "match",
    };
    serde_json::json!({
        "view": view,
        "arrows": def.arrows,
        "listen": def.listen_record_selection,
        "columns": def.columns,
        "gap": def.gap,
        "group": [def.group_x.as_deref(), def.group_y.as_deref()],
        "record": def.record_cards,
        "nearest": def.closest_date,
        "title_limit": def.title_limit,
        "quantity_colours": def.quantity_colours,
        "link_names": def.link_names,
        "effects": def.effects,
        "enabled": def.enabled,
        "width": def.card.width,
        "delete": def.card.delete,
        "properties": properties,
    })
    .to_string()
}

fn property_from(v: &serde_json::Value) -> Option<Property> {
    let field = v["field"].as_str().filter(|f| !f.trim().is_empty())?;
    let mut p = Property::text(field);
    if v["show"].as_str() == Some("square") {
        p.show = Show::Square;
    }
    if v["mode"].as_str() == Some("edit") {
        p.mode = Mode::Edit;
    }
    if let (Some(x), Some(y)) = (v["size"][0].as_f64(), v["size"][1].as_f64()) {
        p.size = [
            (x as f32).clamp(SIDE.0, SIDE.1),
            (y as f32).clamp(SIDE.0, SIDE.1),
        ];
    }
    p.fit = match v["fit"].as_str() {
        Some("clip") => Fit::Clip,
        Some("scroll-right") => Fit::ScrollRight,
        Some("grow-down") => Fit::GrowDown,
        Some("grow-right") => Fit::GrowRight,
        Some("scroll-down") => Fit::ScrollDown,
        _ => p.fit,
    };
    if let Some(local) = v["local"].as_str() {
        p = p.local(local);
    }
    Some(p)
}

pub fn apply_json(def: &mut ProteinDef, saved: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(saved) else {
        return false;
    };
    if !v.is_object() {
        return false;
    }
    match v["view"].as_str() {
        Some("relation") => def.view = View::Relation,
        Some("match") => def.view = View::MatchOnly,
        Some("cards") => def.view = View::Cards,
        _ => {}
    }
    for (key, slot) in [
        ("arrows", &mut def.arrows),
        ("link_names", &mut def.link_names),
        ("listen", &mut def.listen_record_selection),
        ("record", &mut def.record_cards),
        ("nearest", &mut def.closest_date),
        ("effects", &mut def.effects),
        ("enabled", &mut def.enabled),
        ("delete", &mut def.card.delete),
    ] {
        if let Some(b) = v[key].as_bool() {
            *slot = b;
        }
    }
    if let Ok(colours) = serde_json::from_value(v["quantity_colours"].clone()) {
        def.quantity_colours = colours;
    }
    if let Some(n @ (0 | 16 | 28 | 48)) = v["title_limit"].as_u64() {
        def.title_limit = n as usize;
    }
    if let Some(n) = v["columns"].as_f64() {
        def.columns = (n as f32).clamp(COLUMNS.0, COLUMNS.1) as u16;
    }
    if let Some(n) = v["gap"].as_f64() {
        def.gap = (n as f32).clamp(GAP.0, GAP.1);
    }
    if let Some(n) = v["width"].as_f64() {
        def.card.width = (n as f32).clamp(WIDTH.0, WIDTH.1);
    }
    if let Some(group) = v["group"].as_array() {
        let axis = |i: usize| {
            group
                .get(i)
                .and_then(|g| g.as_str())
                .filter(|g| !g.is_empty())
                .map(Arc::<str>::from)
        };
        def.group_x = axis(0);
        def.group_y = axis(1);
    }
    if let Some(list) = v["properties"].as_array() {
        let properties: Vec<Property> = list.iter().filter_map(property_from).take(32).collect();
        if !properties.is_empty() {
            def.card.properties = properties;
        }
    }
    true
}

pub fn nearest_first(rows: &[(RowKey, Value)], today: i32) -> Vec<RowKey> {
    let mut order: Vec<(u64, i32, usize, RowKey)> = rows
        .iter()
        .enumerate()
        .map(|(i, (k, v))| match v {
            Value::Date(d) => ((i64::from(*d) - i64::from(today)).unsigned_abs(), *d, i, *k),
            _ => (u64::MAX, i32::MAX, i, *k),
        })
        .collect();
    order.sort_unstable();
    order.into_iter().map(|o| o.3).collect()
}

pub struct Areas {
    bound: PerItem<Bound>,
    today: Signal<i32>,
    changes: Signal<u32>,
    views: RefCell<Option<Rc<card::ViewStore>>>,
}

impl std::fmt::Debug for Areas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Areas").finish_non_exhaustive()
    }
}

impl Areas {
    pub fn of(w: &mut World) -> Rc<Areas> {
        if let Some(a) = w.ext::<Areas>() {
            return a;
        }
        let utc = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| (d.as_secs() / 86_400) as i32);
        let root = w.rt.root();
        let (today, changes) = w.within(root, |w| (w.signal(utc), w.signal(0u32)));
        let a = Rc::new(Areas {
            bound: PerItem::default(),
            today,
            changes,
            views: RefCell::new(None),
        });
        w.set_ext(a.clone());
        a
    }

    pub fn set_today(w: &mut World, day: i32) {
        let a = Areas::of(w);
        w.set(a.today, day);
    }

    pub fn set_views(w: &mut World, views: Rc<card::ViewStore>) {
        *Areas::of(w).views.borrow_mut() = Some(views);
    }

    pub fn changes(w: &mut World) -> Signal<u32> {
        Areas::of(w).changes
    }

    pub fn bind(w: &mut World, item: ItemId, def: &ProteinDef) {
        let a = Areas::of(w);
        if a.bound.get(w, item).is_some() {
            return;
        }
        let (today, views) = (a.today, a.views.borrow().clone());
        a.bound
            .get_or_make(w, item, |w| bind(w, item, def, today, views));
        let n = w.peek(a.changes).unwrap_or(0);
        w.set(a.changes, n.wrapping_add(1));
    }

    pub fn unbind(w: &mut World, item: ItemId) {
        let a = Areas::of(w);
        let Some(b) = a.bound.get(w, item) else {
            return;
        };
        let keys: Vec<RowKey> = b.placed.borrow_mut().rows.drain().map(|(k, _)| k).collect();
        a.bound.forget(w, item);
        w.despawn(item, keys);
        w.set_edges_coloured(item, &[]);
        w.set_overlay(item, None, Vec::new());
        if w.store
            .subs
            .get(&b.sub)
            .is_some_and(|s| s.owner == Some(item))
        {
            w.unsubscribe(b.sub);
        }
        let n = w.peek(a.changes).unwrap_or(0);
        w.set(a.changes, n.wrapping_add(1));
    }

    pub fn def(w: &World, item: ItemId) -> Option<Signal<ProteinDef>> {
        w.ext::<Areas>()?.bound.get(w, item).map(|b| b.def)
    }

    pub fn hidden(
        w: &World,
        item: ItemId,
    ) -> Option<Signal<Arc<std::collections::BTreeSet<RecordId>>>> {
        w.ext::<Areas>()?.bound.get(w, item).map(|b| b.hidden)
    }

    pub fn sub(w: &World, item: ItemId) -> Option<SubId> {
        w.ext::<Areas>()?.bound.get(w, item).map(|b| b.sub)
    }

    pub fn edit(w: &mut World, item: ItemId, f: impl FnOnce(&mut ProteinDef)) -> bool {
        let Some(sig) = Areas::def(w, item) else {
            return false;
        };
        let Some(before) = w.peek(sig) else {
            return false;
        };
        let mut now = before.clone();
        f(&mut now);
        if now == before {
            return false;
        }
        if now.card != before.card || now.record_cards != before.record_cards {
            w.report_operation(item, "present Record properties");
        }
        if now.columns != before.columns || now.gap != before.gap || now.view != before.view {
            w.report_operation(item, "arrange a Protein");
        }
        w.set(sig, now);
        true
    }

    pub fn within<R>(w: &mut World, item: ItemId, f: impl FnOnce(&mut World) -> R) -> Option<R> {
        let a = Areas::of(w);
        a.bound.within(w, item, f)
    }

    pub fn present(w: &mut World, item: ItemId, p: &Presentation) -> bool {
        let Some(b) = w.ext::<Areas>().and_then(|a| a.bound.get(w, item)) else {
            return false;
        };
        let Some(before) = w.peek(b.def) else {
            return false;
        };
        if !Areas::edit(w, item, |d| {
            d.card = p.card.clone();
            d.record_cards = p.record_cards;
        }) {
            return false;
        }
        let mut history = b.history.borrow_mut();
        if history.len() == HISTORY {
            history.remove(0);
        }
        history.push(Presentation {
            name: "".into(),
            card: before.card,
            record_cards: before.record_cards,
        });
        w.set(b.undoable, history.len() as u32);
        true
    }

    pub fn undo_presentation(w: &mut World, item: ItemId) -> bool {
        let Some(b) = w.ext::<Areas>().and_then(|a| a.bound.get(w, item)) else {
            return false;
        };
        let Some(p) = b.history.borrow_mut().pop() else {
            return false;
        };
        let left = b.history.borrow().len() as u32;
        w.set(b.undoable, left);
        Areas::edit(w, item, |d| {
            d.card = p.card;
            d.record_cards = p.record_cards;
        });
        true
    }

    pub fn undoable(w: &mut World, item: ItemId) -> u32 {
        match w.ext::<Areas>().and_then(|a| a.bound.get(w, item)) {
            Some(b) => w.get(b.undoable),
            None => 0,
        }
    }

    pub fn status(w: &mut World, item: ItemId) -> Arc<str> {
        let Some(b) = w.ext::<Areas>().and_then(|a| a.bound.get(w, item)) else {
            return "Stopped".into();
        };
        let said = w.get(b.notice);
        if !said.is_empty() {
            return said;
        }
        let (enabled, matching, empty) = w.with(b.def, |d| {
            (
                d.enabled,
                d.view == View::MatchOnly,
                d.query.trim().is_empty(),
            )
        });
        if empty {
            return "No Protein selected".into();
        }
        if !enabled {
            return "Stopped".into();
        }
        let n = w.sub_keys(b.sub).len();
        match w.store.subs.get(&b.sub) {
            Some(s) if s.closed.is_some() => "Closed · rejoin the view".into(),
            Some(s) if s.rev == 0 => crate::look::tr(crate::look::Tr::Loading).into(),
            _ if matching => format!("Live · {n} matches").into(),
            _ => format!("Live · {n} results").into(),
        }
    }
}

pub const COLUMN_H: f32 = 180.0;

#[derive(Default)]
struct Placed {
    rows: FxHashMap<RowKey, (u32, [u32; 2])>,
    colours: FxHashMap<RowKey, u32>,
    groups: (Vec<Arc<str>>, Vec<Arc<str>>),
    arranged: bool,
}

fn order_groups(vals: Vec<Value>) -> Vec<Arc<str>> {
    let mut nums: Vec<i64> = Vec::new();
    let mut texts: Vec<Arc<str>> = Vec::new();
    let mut unset = false;
    for v in vals {
        match v {
            Value::None => unset = true,
            Value::Int(i) => nums.push(i),
            other => texts.push(other.display()),
        }
    }
    nums.sort_unstable();
    nums.dedup();
    texts.sort();
    texts.dedup();
    let mut out: Vec<Arc<str>> = nums.into_iter().map(|n| Value::Int(n).display()).collect();
    out.extend(texts);
    if unset {
        out.push("Unset".into());
    }
    out
}

fn group_of(titles: &[Arc<str>], v: &Value) -> u32 {
    let t: Arc<str> = if matches!(v, Value::None) {
        "Unset".into()
    } else {
        v.display()
    };
    titles
        .iter()
        .position(|x| *x == t)
        .map_or(u32::MAX, |i| i as u32)
}

pub fn protein_area(def: ProteinDef) -> Builder {
    protein_area_parts(def).0
}

pub fn protein_area_parts(def: ProteinDef) -> (Builder, lince_content::world::Binder) {
    area_parts(def, None)
}

pub fn relation_area(def: ProteinDef, editing: Signal<bool>) -> Builder {
    area_parts(def, Some(editing)).0
}

fn orbit_link_ink(theme: &lince_content::theme::Theme) -> u32 {
    use lince_content::theme::{colour, mixed, slot};
    let ink = theme.readable_text_on(
        mixed(slot::INK, slot::CANVAS_BACKGROUND, 4),
        colour(slot::CANVAS_BACKGROUND),
    );
    u32::from_le_bytes(
        ink.to_le_bytes()
            .map(|c| ((u16::from(c) * 85 + 50) / 100) as u8),
    )
}

fn orbit_link_name(
    names: &FxHashMap<(RecordId, RecordId), Arc<str>>,
    a: RecordId,
    b: RecordId,
) -> Option<Arc<str>> {
    let pair = (a.min(b), a.max(b));
    match (names.get(&pair), names.get(&(pair.1, pair.0))) {
        (Some(first), Some(second)) if first != second => {
            Some(format!("{first} · {second}").into())
        }
        (Some(name), _) | (_, Some(name)) => Some(name.clone()),
        _ => None,
    }
}

fn orbit_title(text: Arc<str>, limit: usize) -> Arc<str> {
    let end = text.char_indices().nth(limit).map(|(i, _)| i);
    let line = text.find(['\n', '\r']);
    if let Some(i) = end.into_iter().chain(line).min() {
        format!("{}…", text[..i].trim_end()).into()
    } else {
        text
    }
}

fn area_parts(
    def: ProteinDef,
    editing: Option<Signal<bool>>,
) -> (Builder, lince_content::world::Binder) {
    let d2 = def.clone();
    let binder: lince_content::world::Binder =
        Rc::new(move |w: &mut World, item| Areas::bind(w, item, &d2));
    let builder: Builder = Rc::new(move |w: &mut World, item, root| {
        let (fill, edge) = def.colour.map_or((AREA_FILL, AREA_EDGE), |c| (c, half(c)));
        let surface = Visual {
            fill,
            border: 1.,
            border_colour: edge,
            ..Visual::NONE
        };
        let layout = LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .gap(4.);
        let col = w.node(
            root,
            NodeKind::Box,
            if def.orbit {
                layout.align(Align::Centre, Align::Centre)
            } else {
                layout
            },
            if editing.is_some() {
                Visual::NONE
            } else {
                surface
            },
        );
        Areas::bind(w, item, &def);
        if let Some(editing) = editing {
            let orbit = def.orbit;
            w.effect(move |w| {
                use lince_content::world::BodyHit;
                let edit = w.get(editing);
                let body = if edit { BodyHit::Whole } else { BodyHit::None };
                if let Some(it) = w.items.get_mut(&item)
                    && it.body != body
                {
                    it.body = body;
                    w.hit_dirty.insert(item);
                }
                let visual = if !edit {
                    Visual::NONE
                } else if orbit {
                    let [x, y] = w.item_size(item);
                    Visual {
                        radius: x.min(y) * 0.5,
                        ..surface
                    }
                } else {
                    surface
                };
                w.set_visual(col, visual);
            });
            let def = def.clone();
            w.effect(move |w| {
                if w.get(editing) {
                    w.untrack(|w| area_controls(w, item, col, &def, true));
                }
            });
        } else {
            if let Some(it) = w.items.get_mut(&item) {
                it.body = lince_content::world::BodyHit::Band(12.);
            }
            area_controls(w, item, col, &def, false);
        }
    });
    (builder, binder)
}

fn area_controls(w: &mut World, item: ItemId, col: NodeIdx, def: &ProteinDef, editing: bool) {
    let t = w.label(
        col,
        LayoutStyle::default().pad_xy(2.0, 1.0),
        card::text(CAPTION, card::ACCENT),
        &if def.orbit {
            def.title.to_string()
        } else {
            format!("{} · No force", def.title)
        },
    );
    w.set_visual(
        t,
        Visual {
            fill: crate::look::PANEL,
            ..Visual::NONE
        },
    );
    w.semantics(
        t,
        Semantics {
            role: Role::Label,
            ..Default::default()
        },
    );
    w.rows.handlers.entry(t).or_default().drag = true;
    let Some(live) = Areas::def(w, item) else {
        return;
    };
    let inner = w.node(
        col,
        NodeKind::Box,
        if def.orbit {
            LayoutStyle::column()
                .gap(4.)
                .align(Align::Centre, Align::Start)
        } else {
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .pad(card::CARD_PAD)
                .gap(4.)
        },
        Visual::NONE,
    );
    if editing {
        lince_controls::look::edit_body(w, inner);
    }
    let controls = w.node(
        inner,
        NodeKind::Box,
        LayoutStyle::column()
            .gap(4.)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    let arrows = w.memo(move |w| w.with(live, |d| d.arrows || d.view == View::Relation));
    w.effect(move |w| {
        let arrows = w.read(arrows);
        w.untrack(|w| {
            if let Some(c) = w.ext::<lince_component_hosts::AreaControls>() {
                (c.0)(w, controls, item, arrows);
            }
        });
    });
    let status = w.bound_label(
        inner,
        LayoutStyle::default(),
        card::text(12.0, MUTED),
        move |w| Areas::status(w, item),
    );
    w.semantics(
        status,
        Semantics {
            role: Role::Label,
            name: Some("status".into()),
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
    if def.listen_record_selection
        && let Some(preview) = w.ext::<lince_component_hosts::ProjectionPreview>()
    {
        (preview.0)(w, status, item);
    }
}

struct Bound {
    hidden: Signal<Arc<std::collections::BTreeSet<RecordId>>>,
    notice: Signal<Arc<str>>,
    def: Signal<ProteinDef>,
    sub: SubId,
    placed: Rc<RefCell<Placed>>,
    history: RefCell<Vec<Presentation>>,
    undoable: Signal<u32>,
}

fn bind(
    w: &mut World,
    item: ItemId,
    def: &ProteinDef,
    today: Signal<i32>,
    views: Option<Rc<card::ViewStore>>,
) -> Bound {
    let sub = def.sub;
    let notice = w.signal(Arc::<str>::from(""));
    let live = w.signal(def.clone());
    let undoable = w.signal(0u32);
    let hidden = w.signal(Arc::new(std::collections::BTreeSet::new()));
    let placed = Rc::new(RefCell::new(Placed::default()));
    let p = placed.clone();
    let layout = w.memo(move |w| {
        let mut def = w.get(live);
        def.title_limit = 28;
        def.quantity_colours = NodeColour::DEFAULTS;
        def.link_names = true;
        def
    });
    w.effect(move |w| {
        let def = w.read(layout);
        w.untrack(|w| {
            let gone: Vec<RowKey> = {
                let mut p = p.borrow_mut();
                p.arranged = false;
                p.colours.clear();
                p.groups = Default::default();
                p.rows.drain().map(|(k, _)| k).collect()
            };
            if !gone.is_empty() {
                w.despawn(item, gone);
                w.set_edges_coloured(item, &[]);
                w.set_overlay(item, None, Vec::new());
            }
            if !def.enabled || def.query.trim().is_empty() {
                if w.store
                    .subs
                    .get(&sub)
                    .is_some_and(|s| s.owner == Some(item))
                {
                    w.unsubscribe(sub);
                }
                return;
            }
            run(
                w,
                item,
                &def,
                (notice, hidden),
                today,
                views.clone(),
                p.clone(),
            );
        });
    });
    Bound {
        hidden,
        notice,
        def: live,
        sub,
        placed,
        history: RefCell::default(),
        undoable,
    }
}

#[derive(Clone)]
struct CardActions {
    record_cards: bool,
    simulate: bool,
    effects: bool,
    delete: bool,
    dates: [bool; 2],
}

fn action_button(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .pad_xy(ACTION_PAD[0], ACTION_PAD[1])
            .min_h(ACTIONS_H)
            .align(Align::Start, Align::Centre),
        crate::look::button_visual(),
    );
    w.label(
        b,
        LayoutStyle::default(),
        card::text(ACTION_TEXT, card::INK),
        label,
    );
    w.on_click(b, Action::Fn(Rc::new(move |w: &mut World, _| f(w))));
    w.rows.handlers.entry(b).or_default().focusable = true;
    w.semantics(
        b,
        Semantics {
            role: Role::Button,
            name: Some(label.into()),
            ..Default::default()
        },
    );
    b
}

pub fn record_card_builder(views: Rc<card::ViewStore>) -> Builder {
    let actions = CardActions {
        record_cards: true,
        simulate: true,
        effects: false,
        delete: false,
        dates: [false, false],
    };
    Rc::new(move |w: &mut World, item, root| {
        w.set_layout(
            root,
            LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit),
        );
        let Some(record) = w.items.get(&item).and_then(|i| i.record) else {
            return;
        };
        let owner = w.items.get(&item).and_then(|it| it.owner).unwrap_or(item);
        let frame = card::record_card_with_owner(w, root, record, &views, Some(owner));
        card_actions(w, frame, record, &actions);
    })
}

pub fn remote_card_actions(w: &mut World, frame: NodeIdx, record: RecordId) {
    let actions = CardActions {
        record_cards: true,
        simulate: false,
        effects: true,
        delete: false,
        dates: [false, false],
    };
    card_actions(w, frame, record, &actions);
}

fn event_button(
    w: &mut World,
    parent: NodeIdx,
    label: &str,
    event: &'static str,
    record: RecordId,
) -> NodeIdx {
    action_button(w, parent, label, move |w| {
        let (name, root) = (w.rt.event_name(event), w.rt.root());
        w.emit(root, name, Rc::new(record));
    })
}

fn card_actions(w: &mut World, root: NodeIdx, record: RecordId, a: &CardActions) {
    let holder = if a.record_cards {
        let h = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .gap(ACTION_GAP[1]),
            Visual::NONE,
        );
        w.label(
            h,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            card::text(ACTIONS_TITLE, card::INK),
            "Record actions",
        );
        h
    } else {
        root
    };
    let row = w.node(
        holder,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.0))
            .gaps(ACTION_GAP[0], ACTION_GAP[1]),
        Visual::NONE,
    );
    w.semantics(
        row,
        Semantics {
            role: Role::Group,
            name: Some("Record actions".into()),
            ..Default::default()
        },
    );
    if a.record_cards {
        if a.simulate {
            event_button(w, row, "Simulate", SIMULATE, record);
        }
        if a.effects {
            event_button(w, row, "WGSL effect…", EDIT_EFFECT, record);
        }
        event_button(w, row, "Extensions…", EDIT_EXTENSIONS, record);
    } else {
        event_button(w, row, "Open Record", OPEN_RECORD, record);
    }
    if let Some(picker) = w.ext::<lince_component_hosts::DatePicker>() {
        for (due, shown) in a.dates.iter().enumerate() {
            if *shown {
                w.label(
                    row,
                    LayoutStyle::default().pad(3.0),
                    card::text(12.0, MUTED),
                    if due == 1 { "Due" } else { "Start" },
                );
                (picker.0)(w, row, record, due == 1);
            }
        }
    }
    if a.delete {
        action_button(w, row, "Delete this Record", move |w| {
            w.delete_record(record);
        });
    }
}

fn run(
    w: &mut World,
    item: ItemId,
    def: &ProteinDef,
    (notice, hidden): (
        Signal<Arc<str>>,
        Signal<Arc<std::collections::BTreeSet<RecordId>>>,
    ),
    today: Signal<i32>,
    views: Option<Rc<card::ViewStore>>,
    placed: Rc<RefCell<Placed>>,
) {
    let sub = def.sub;
    let title_only = def.view == View::Relation;
    let orbit = title_only && def.orbit;
    let views = if def.record_cards || title_only {
        views
    } else {
        None
    };
    let mut fields: Vec<FieldId> = def
        .card
        .properties
        .iter()
        .filter_map(|p| w.schema.id(&p.field))
        .collect();
    for g in [&def.group_x, &def.group_y].into_iter().flatten() {
        fields.extend(w.schema.id(g));
    }
    fields.extend(w.schema.id("head"));
    fields.extend(w.schema.id("links"));
    let quantity = w.schema.id("quantity").filter(|_| orbit);
    fields.extend(quantity);
    let due = w.schema.id("due_date").filter(|_| def.closest_date);
    fields.extend(due);
    fields.sort_unstable();
    fields.dedup();
    if views.is_some() && !title_only {
        fields.clear();
    }
    let keys_only = def.view == View::MatchOnly;
    let demand = SubDemand {
        live: true,
        window: 0..u32::MAX,
        fields: fields.clone().into(),
        keys_only,
    };
    if w.store
        .subs
        .get(&sub)
        .is_some_and(|s| s.owner == Some(item) && s.query == def.query && s.demand != demand)
    {
        w.unsubscribe(sub);
    }
    w.hold_query(item, sub, def.query.clone(), demand.clone());
    if def.listen_record_selection && !title_only {
        let name = w.rt.event_name(RECORD_SELECTED);
        let mut edited = fields.clone();
        edited.extend(
            ["head", "body", "quantity"]
                .iter()
                .filter_map(|f| w.schema.id(f)),
        );
        w.listen(name, move |w, msg| {
            let Some(record) = msg.payload.downcast_ref::<u64>().copied() else {
                return;
            };
            let records: Vec<RecordId> = w
                .store
                .subs
                .get(&sub)
                .map(|s| {
                    s.keys
                        .iter()
                        .map(|k| s.records.get(k).copied().unwrap_or(*k))
                        .collect()
                })
                .unwrap_or_default();
            let unsaved = records.iter().any(|r| {
                edited.iter().any(|f| {
                    w.save_status(*r, *f) != lince_content::text::session::SaveStatus::Clean
                })
            });
            if unsaved {
                w.set(notice, Arc::from(UNSAVED_EDITS));
                return;
            }
            w.set(notice, Arc::from(""));
            w.hold_query(item, sub, format!("record {record}").into(), demand.clone());
        });
    }
    let tpl = if views.is_none() {
        Some(card::compile_bare(w, &def.card, None))
    } else {
        None
    };
    let fit_height = def.view != View::Relation;
    let tinted = def.arrows || def.view == View::Relation;
    let columns = lince_content::columns::Columns::of(w, item);
    let edits = |field: &str| {
        views.is_some()
            || def
                .card
                .properties
                .iter()
                .any(|p| &*p.field == field && p.mode == Mode::Edit)
    };
    let actions = CardActions {
        record_cards: views.is_some(),
        simulate: true,
        effects: def.effects,
        delete: def.card.delete,
        dates: [edits("start_date"), edits("due_date")],
    };
    let card_views = views.clone();
    let active = w.signal(None::<RecordId>);
    let ink = orbit.then(|| OrbitInk {
        area: item,
        active,
        quantity,
        live: Areas::def(w, item),
        tints: lince_content::tint::Tints::of(w, item),
    });
    let card_builder: Builder = Rc::new(move |w: &mut World, it, root| {
        if fit_height {
            w.set_layout(
                root,
                LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit),
            );
        }
        if let Some(r) = w.items.get(&it).and_then(|i| i.record) {
            if let Some(ink) = ink {
                card::orbit_dot(w, root, r, item, ink);
                return;
            }
            let (frame, inst) = match (&card_views, tpl) {
                (Some(_), _) if title_only => {
                    card::record_card_title(w, root, r, item, active);
                    return;
                }
                (Some(views), _) => (card::record_card_body(w, root, r, views), None),
                (None, Some(tpl)) => {
                    let (mut l, v) = card::frame_style(None);
                    if !fit_height {
                        l.size[1] = Sizing::Fill(1.0);
                    }
                    let frame = w.node(root, NodeKind::Box, l, v);
                    (frame, Some(w.instantiate(tpl, frame, r)))
                }
                (None, None) => (root, None),
            };
            if tinted && let Some(inst) = inst {
                let tints = lince_content::tint::Tints::of(w, item);
                let mut shown = lince_content::template::InstanceTint::default();
                w.effect(move |w| {
                    let tint = w.get(tints).cards.get(&r).copied().unwrap_or_default();
                    if tint != shown {
                        shown = tint;
                        w.untrack(|w| w.tint_instance(inst, tint));
                    }
                });
            }
            card_actions(w, frame, r, &actions);
            w.effect(move |w| {
                let bindings = w.get(columns);
                if bindings.is_empty() {
                    return;
                }
                let Some(column) = w.ext::<lince_component_hosts::ExtensionColumn>() else {
                    return;
                };
                w.untrack(|w| {
                    if !fit_height {
                        w.set_layout(
                            root,
                            LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit),
                        );
                    }
                    for binding in bindings.iter() {
                        let cell = w.node(
                            root,
                            NodeKind::Scroll,
                            LayoutStyle::column()
                                .w(Sizing::Fill(1.0))
                                .h(Sizing::Fixed(COLUMN_H))
                                .scroll_y(),
                            Visual::NONE,
                        );
                        (column.0)(w, cell, it, r, binding);
                    }
                });
            });
        }
    });
    let (gx, gy) = (
        def.group_x.as_ref().and_then(|g| w.schema.id(g)),
        def.group_y.as_ref().and_then(|g| w.schema.id(g)),
    );
    let head = w.schema.id("head");
    let links = w.schema.id("links");
    let p2 = placed.clone();
    let def2 = def.clone();
    let card_size = if views.is_some() && title_only {
        TITLE_CARD
    } else if views.is_some() {
        [def.card.width.clamp(WIDTH.0, WIDTH.1), RECORD_CARD_H]
    } else {
        let [width, height] = card::natural_size(&def.card, false);
        [width, height + card::CARD_GAP + ACTIONS_H]
    };
    w.effect(move |w| {
        let mut keys = w.sub_keys(sub);
        if orbit && w.store.subs.get(&sub).is_some_and(|s| s.reissued) {
            return;
        }
        let records: FxHashMap<RowKey, RecordId> = w
            .store
            .subs
            .get(&sub)
            .map(|s| {
                keys.iter()
                    .map(|&k| (k, s.records.get(&k).copied().unwrap_or(k)))
                    .collect()
            })
            .unwrap_or_default();
        let rooted = title_only
            && w.store.subs.get(&sub).is_some_and(|s| {
                serde_json::from_str::<serde_json::Value>(&s.query)
                    .is_ok_and(|q| q["include"]["trail_root"].is_string())
            });
        let root = keys
            .first()
            .filter(|_| rooted)
            .map(|k| records.get(k).copied().unwrap_or(*k));
        if title_only {
            w.set(active, root);
        }
        let hidden = w.get(hidden);
        if !hidden.is_empty() {
            keys.retain(|k| !hidden.contains(records.get(k).unwrap_or(k)));
        }
        let keys = match due {
            Some(f) if !rooted && def2.view != View::MatchOnly => {
                let day = w.get(today);
                let mut dated = Vec::with_capacity(keys.len());
                for k in &keys {
                    dated.push((*k, w.cell(records.get(k).copied().unwrap_or(*k), f)));
                }
                nearest_first(&dated, day)
            }
            _ => keys,
        };
        w.untrack(|w| {
            let rec = |k: RowKey| records.get(&k).copied().unwrap_or(k);
            if def2.view == View::MatchOnly {
                let set = RecordSet::from_query_order(keys.iter().map(|k| rec(*k)));
                w.set_area_rules(
                    item,
                    0,
                    Some(AreaRules {
                        entry: None,
                        leaving: None,
                        enabled: true,
                        filter: Some(Arc::new(set)),
                    }),
                );
                return;
            }
            let backend = w.store.subs.get(&sub).and_then(|s| s.groups.clone());
            let (xs, ys) = match &backend {
                Some(g) => (g.x.clone(), g.y.clone()),
                None => (
                    gx.map(|f| {
                        order_groups(keys.iter().map(|k| w.store.peek(rec(*k), f)).collect())
                    })
                    .unwrap_or_default(),
                    gy.map(|f| {
                        order_groups(keys.iter().map(|k| w.store.peek(rec(*k), f)).collect())
                    })
                    .unwrap_or_default(),
                ),
            };
            let cells: FxHashMap<RowKey, [u32; 2]> = backend
                .as_ref()
                .map(|g| g.cells.iter().copied().collect())
                .unwrap_or_default();
            let mut p = p2.borrow_mut();
            let grouped = gx.is_some() || gy.is_some() || backend.is_some();
            if !p.arranged || p.groups != (xs.clone(), ys.clone()) {
                let arrangement = match def2.view {
                    View::Relation => Arrangement::Graph(GraphLayout::default()),
                    _ if grouped => Arrangement::Groups {
                        columns: def2.columns.clamp(1, 32),
                        card_width: def2.card.width,
                        gap: def2.gap,
                        inset: 12.0,
                        x: xs.clone(),
                        y: ys.clone(),
                        x_rightward: true,
                        y_downward: true,
                    },
                    _ => Arrangement::Grid {
                        columns: def2.columns.clamp(1, 32),
                        card_width: def2.card.width,
                        gap: def2.gap,
                        inset: 12.0,
                        min_height: 48.0,
                        max_height: 4000.0,
                    },
                };
                if !orbit {
                    w.arrange(item, arrangement);
                }
                p.groups = (xs.clone(), ys.clone());
                p.arranged = true;
            }
            let paging = orbit && rooted && !p.rows.is_empty();
            let changed = paging
                && (keys.len() != p.rows.len()
                    || keys.iter().any(|&key| !p.rows.contains_key(&rec(key))));
            let mut page_links = Vec::new();
            let mut degrees = FxHashMap::<RecordId, usize>::default();
            if orbit && let Some(field) = links {
                let tints = ink.filter(|_| changed).and_then(|ink| w.peek(ink.tints));
                let link_colour = w.theme_of(item).colour(ORBIT_LINK);
                degrees.extend(keys.iter().map(|&k| (rec(k), 0)));
                for &key in &keys {
                    let r = rec(key);
                    if let Value::Ids(ids) = w.store.peek(r, field) {
                        for to in ids.iter() {
                            if r != *to
                                && let Some(n) = degrees.get_mut(to)
                            {
                                *n += 1;
                                *degrees.entry(r).or_default() += 1;
                                if changed {
                                    let colour = tints
                                        .as_ref()
                                        .and_then(|t| t.links.get(&(r, *to)))
                                        .copied()
                                        .unwrap_or(link_colour);
                                    page_links.push((r, *to, colour));
                                }
                            }
                        }
                    }
                }
            }
            let mut spawn = Vec::new();
            let mut moved = Vec::new();
            let mut seen: FxHashMap<RowKey, ()> = FxHashMap::default();
            for (i, &k) in keys.iter().enumerate() {
                let r = rec(k);
                let k = if orbit { r } else { k };
                seen.insert(k, ());
                let group = match cells.get(&k) {
                    Some(c) => *c,
                    None if backend.is_some() => [u32::MAX, u32::MAX],
                    None => [
                        gx.map_or(u32::MAX, |f| group_of(&xs, &w.store.peek(r, f))),
                        gy.map_or(u32::MAX, |f| group_of(&ys, &w.store.peek(r, f))),
                    ],
                };
                match p.rows.get(&k) {
                    None => {
                        let title =
                            head.map_or_else(|| Arc::from(""), |f| w.store.peek(r, f).display());
                        spawn.push(SpawnRow {
                            key: k,
                            record: r,
                            order: i as u32,
                            group,
                            size: if orbit {
                                let degree = degrees.get(&r).copied().unwrap_or_default();
                                [lince_content::vocab::OrbitForces::radius(degree) as f32 * 2.; 2]
                            } else {
                                card_size
                            },
                            title,
                            colour: if let Some(ink) = ink {
                                let colour = ink.fill(w, r);
                                p.colours.insert(k, colour);
                                colour
                            } else {
                                w.theme().colour(crate::look::CARD)
                            },
                        });
                    }
                    Some(&(o, g)) if o != i as u32 || g != group => {
                        moved.push((k, i as u32, group))
                    }
                    _ => {}
                }
                p.rows.insert(k, (i as u32, group));
            }
            let gone: Vec<RowKey> = p
                .rows
                .keys()
                .copied()
                .filter(|k| !seen.contains_key(k))
                .collect();
            for k in &gone {
                p.rows.remove(k);
                p.colours.remove(k);
            }
            drop(p);
            if changed && (!gone.is_empty() || !spawn.is_empty()) {
                w.reorder(item, moved);
                w.orbit_page(
                    item,
                    OrbitPage {
                        root,
                        enter: spawn,
                        leave: gone,
                        links: page_links,
                    },
                    card_builder.clone(),
                );
                return;
            }
            w.despawn(item, gone);
            w.reorder(item, moved);
            let mode = match (&def2.view, &def2.spawn) {
                (View::Relation, SpawnMode::AtSource) => SpawnMode::AfterPhysics { ticks: 0 },
                (_, m) => m.clone(),
            };
            w.spawn(item, spawn, mode, card_builder.clone());
        });
    });
    if let Some(ink) = ink {
        let state = placed.clone();
        w.effect(move |w| {
            let keys = w.sub_keys(sub);
            let _ = w.placed_signal();
            let mut placed = state.borrow_mut();
            for &key in &keys {
                let r = w.sub_record(sub, key).unwrap_or(key);
                let Some(node) = w.item_of_row(item, r) else {
                    continue;
                };
                let colour = ink.fill(w, r);
                if placed.colours.get(&r) != Some(&colour) {
                    placed.colours.insert(r, colour);
                    let title =
                        head.map_or_else(|| Arc::from(""), |f| w.store.peek(r, f).display());
                    w.set_card_summary(node, title, colour);
                }
            }
        });
    }
    if def.arrows || def.view == View::Relation {
        let p3 = placed.clone();
        let live = Areas::def(w, item);
        w.effect(move |w| {
            let title_limit = live.map_or(28, |s| w.with(s, |d| d.title_limit));
            let keys = w.sub_keys(sub);
            let _ = w.placed_signal();
            if orbit
                && (w.store.subs.get(&sub).is_some_and(|s| s.reissued)
                    || keys.iter().any(|&k| {
                        let r = w.sub_record(sub, k).unwrap_or(k);
                        p3.borrow().rows.contains_key(&r) && w.item_of_row(item, r).is_none()
                    }))
            {
                return;
            }
            let Some(lf) = links else { return };
            w.track_theme();
            let tints = lince_content::tint::Tints::of(w, item);
            let tints = w.get(tints);
            for &key in &keys {
                let record = w.sub_record(sub, key).unwrap_or(key);
                let _ = w.cell(record, lf);
                if orbit
                    && title_limit > 0
                    && let Some(f) = head
                {
                    let _ = w.cell(record, f);
                }
            }
            let (pairs, labels): (
                Vec<(ItemId, ItemId, u32)>,
                Vec<lince_content::vocab::OverlayShape>,
            ) = w.untrack(|w| {
                let by_record: FxHashMap<RecordId, RowKey> = keys
                    .iter()
                    .map(|&k| {
                        let r = w.sub_record(sub, k).unwrap_or(k);
                        (r, if orbit { r } else { k })
                    })
                    .collect();
                let mut out = Vec::new();
                let mut labels = Vec::new();
                let mut named = rustc_hash::FxHashSet::default();
                let canvas =
                    lince_content::theme::colour(lince_content::theme::slot::CANVAS_BACKGROUND);
                let theme = w.theme_of(item);
                let title_ink = theme.readable_text_on(crate::look::INK, canvas);
                let label_ink = if orbit {
                    orbit_link_ink(theme)
                } else {
                    crate::look::MUTED
                };
                for &k in &keys {
                    let r = w.sub_record(sub, k).unwrap_or(k);
                    let k = if orbit { r } else { k };
                    if orbit
                        && title_limit > 0
                        && let (Some(node), Some(f)) = (w.item_of_row(item, k), head)
                    {
                        labels.push(lince_content::vocab::OverlayShape::OrbitTitle {
                            item: node,
                            text: orbit_title(w.store.peek(r, f).display(), title_limit),
                            colour: tints
                                .cards
                                .get(&r)
                                .and_then(|t| t.text)
                                .unwrap_or(title_ink),
                        });
                    }
                    if let Value::Ids(ids) = w.store.peek(r, lf) {
                        for to in ids.iter() {
                            if let (Some(a), Some(b)) = (
                                w.item_of_row(item, k),
                                by_record.get(to).and_then(|kb| w.item_of_row(item, *kb)),
                            ) {
                                let colour = tints.links.get(&(r, *to)).copied();
                                let fallback = if orbit {
                                    ORBIT_LINK
                                } else {
                                    crate::look::BORDER
                                };
                                out.push((a, b, colour.unwrap_or(fallback)));
                                let name = if !orbit {
                                    tints.names.get(&(r, *to)).cloned()
                                } else if !tints.names.is_empty()
                                    && named.insert((a.min(b), a.max(b)))
                                {
                                    orbit_link_name(&tints.names, r, *to)
                                } else {
                                    None
                                };
                                if let Some(text) = name {
                                    labels.push(lince_content::vocab::OverlayShape::EdgeLabel {
                                        a: if orbit { a.min(b) } else { a },
                                        b: if orbit { a.max(b) } else { b },
                                        text,
                                        colour: colour.unwrap_or(label_ink),
                                    });
                                }
                            }
                        }
                    }
                }
                (out, labels)
            });
            w.set_edges_coloured(item, &pairs);
            w.set_overlay(item, None, labels);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orbit_link_ink_is_muted_and_translucent_against_the_canvas() {
        use lince_content::theme::{Theme, slot};
        let mut theme = Theme::default();
        for (ink, canvas, expected) in [(255, 0, 159), (0, 255, 58)] {
            theme.colours[slot::INK as usize] = u32::from_le_bytes([ink, ink, ink, 255]);
            theme.colours[slot::CANVAS_BACKGROUND as usize] =
                u32::from_le_bytes([canvas, canvas, canvas, 255]);
            assert_eq!(
                orbit_link_ink(&theme).to_le_bytes(),
                [expected, expected, expected, 217]
            );
        }
    }

    #[test]
    fn orbit_link_names_cover_incoming_and_two_way_links_without_duplicates() {
        let mut names = FxHashMap::default();
        names.insert((1, 2), Arc::from("uses"));
        assert_eq!(orbit_link_name(&names, 2, 1).as_deref(), Some("uses"));
        names.insert((2, 1), Arc::from("uses"));
        assert_eq!(orbit_link_name(&names, 1, 2).as_deref(), Some("uses"));
        names.insert((2, 1), Arc::from("feeds"));
        for (a, b) in [(1, 2), (2, 1)] {
            assert_eq!(
                orbit_link_name(&names, a, b).as_deref(),
                Some("uses · feeds")
            );
        }
    }

    #[test]
    fn quantity_colours_follow_the_sign_and_round_trip_in_the_presentation() {
        let mut def = ProteinDef::new("Relation Sand", "", 1);
        def.orbit = true;
        for (value, expected) in [
            (Value::None, NodeColour::Gray),
            (Value::Float(-0.0), NodeColour::Gray),
            (Value::Int(-3), NodeColour::Warm),
            (Value::Float(0.001), NodeColour::Green),
            (Value::Text("-0.5".into()), NodeColour::Warm),
            (Value::Text("missing".into()), NodeColour::Gray),
        ] {
            assert_eq!(def.quantity_colours[sign_index(&value)], expected);
        }
        def.quantity_colours = [NodeColour::Gold, NodeColour::Gray, NodeColour::Accent];
        let mut restored = ProteinDef::new("Relation Sand", "", 1);
        assert!(apply_json(&mut restored, &to_json(&def)));
        assert_eq!(restored.quantity_colours, def.quantity_colours);
    }

    #[test]
    fn orbit_titles_fit_one_line_and_end_on_a_character_boundary() {
        let short = Arc::<str>::from("Short title");
        assert!(Arc::ptr_eq(&short, &orbit_title(short.clone(), 28)));
        assert_eq!(&*orbit_title("First\nSecond".into(), 28), "First…");
        assert_eq!(
            &*orbit_title("漢".repeat(29).into(), 28),
            format!("{}…", "漢".repeat(28))
        );
    }

    #[test]
    fn the_nearest_date_comes_first_and_undated_rows_last() {
        let rows = [
            (1, Value::None),
            (2, Value::Date(110)),
            (3, Value::Date(95)),
            (4, Value::Date(100)),
            (5, Value::Date(105)),
            (6, Value::Text("soon".into())),
        ];
        assert_eq!(nearest_first(&rows, 100), [4, 3, 5, 2, 1, 6]);
        assert_eq!(
            nearest_first(&rows, 111),
            [2, 5, 4, 3, 1, 6],
            "another day, another order"
        );
    }

    #[test]
    fn an_areas_settings_are_saved_and_read_back() {
        let mut def = ProteinDef::new("Tasks", DEFAULT_QUERY, 7);
        def.view = View::MatchOnly;
        def.columns = 3;
        def.gap = 24.0;
        def.group_y = Some("kind".into());
        def.record_cards = true;
        def.closest_date = true;
        def.effects = true;
        def.enabled = false;
        def.arrows = true;
        def.listen_record_selection = true;
        def.card = CardDef {
            width: 400.0,
            properties: vec![
                Property::text("head").square().edit(),
                Property {
                    size: [200.0, 60.0],
                    ..Property::text("body").fit(Fit::GrowRight).local("none")
                },
            ],
            delete: true,
        };
        let mut read = ProteinDef::new("Tasks", DEFAULT_QUERY, 7);
        assert!(apply_json(&mut read, &to_json(&def)));
        assert_eq!(read, def);
        assert!(!apply_json(&mut read, "kind_eq: task"));
        assert!(apply_json(
            &mut read,
            r#"{"columns":90,"gap":-3,"width":2,"properties":[]}"#
        ));
        assert_eq!(
            (
                read.columns,
                read.gap,
                read.card.width,
                read.card.properties.len()
            ),
            (32, 0.0, 80.0, 2)
        );
    }

    #[test]
    fn the_presentations_offered_are_the_five_of_the_product() {
        let names: Vec<Arc<str>> = presets().into_iter().map(|p| p.name).collect();
        assert_eq!(
            names.iter().map(|n| &**n).collect::<Vec<_>>(),
            [
                "Title Sand",
                "Text Sand",
                "Description Castle",
                "Task Castle",
                "Record Castle"
            ]
        );
        assert!(presets().last().is_some_and(|p| p.record_cards));
    }
}
