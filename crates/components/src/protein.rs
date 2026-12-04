//! The Protein Area (`05y`, C13).
//!
//! A live query through the store: its rows become card placements, which the Stage owns, with
//! their order and group; the Stage computes targets. There are no pages: every result is a
//! placement, and only the cards the views can read are built (R29: one view holds 1,000). A
//! membership change costs the operations and the cards they touch, never the result size.
//! Grouping on two axes is computed here from the rows' fields until the backend sends groups
//! (package D5); a relation view arranges its members by the graph layout and draws the links
//! among them; a match-only filter places nothing and hands its Record set to Dynamics.
//!
//! **An Area's definition is live** ([`Areas`]): its settings are a signal kept outside its rows.
//! Its own controls ([`panel`]) change them, the binding is made again for the new definition
//! (what the old one placed goes first), and the Program saves them ([`to_json`]). An Area can be
//! stopped and started, ordered by the nearest due date ([`nearest_first`], again at local
//! midnight), shown as Record cards or as template cards, and each card carries its actions.
//! Any item can be given a binding ([`Areas::bind`]): an Area of influence the user drew becomes a
//! Protein Area in place, and stops being one ([`Areas::unbind`]).

pub mod panel;

use crate::card::{self, CardDef, Fit, MUTED, Mode, Property, Show};
use lince_content::bus::{FieldId, RecordId, RowKey, SubDemand, SubId, Value};
use lince_content::place::{Arrangement, SpawnMode, SpawnRow};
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

/// What the Area does with its results.
#[derive(Clone, Debug, PartialEq)]
pub enum View {
    /// Cards in a grid, or in groups on two axes.
    Cards,
    /// A relation view: the graph layout and the links among members (C13).
    Relation,
    /// A filter that places nothing: its matches select which cards an Area acts on (`05y` §9).
    MatchOnly,
}

/// A Protein Area's settings.
#[derive(Clone, Debug, PartialEq)]
pub struct ProteinDef {
    pub title: Arc<str>,
    pub query: Arc<str>,
    pub sub: SubId,
    pub card: CardDef,
    pub columns: u16,
    pub gap: f32,
    /// Group the results by one property per axis.
    pub group_x: Option<Arc<str>>,
    pub group_y: Option<Arc<str>>,
    pub spawn: SpawnMode,
    pub view: View,
    /// "Assertion arrows: on": connect members using the links field.
    pub arrows: bool,
    /// "Record selected listener: on" (Life's TC60): the Area hears [`RECORD_SELECTED`] in its
    /// event scope and shows that one Record.
    pub listen_record_selection: bool,
    /// "Record Castle": each card is the Record card's own shape, with its Record's actions.
    pub record_cards: bool,
    /// "Nearest to today first": the cards ordered by how near their due date is to today.
    pub closest_date: bool,
    /// "Record effects: On": a Record card offers its Record's effect ("WGSL effect…").
    pub effects: bool,
    /// Whether the Area runs: stopped, it asks nothing and places nothing.
    pub enabled: bool,
    /// The Area's own colour at its opacity (an old Area's colour and opacity); `None`: the old
    /// default, [`AREA_FILL`].
    pub colour: Option<u32>,
}

/// The event a Time Castle emits when an entry is selected; its payload is the Record (`u64`).
pub const RECORD_SELECTED: &str = "Record selected";
/// Why a selection is not followed while the Area's Records have unsaved edits (Life's TC61).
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

/// The events a card's actions emit from the root scope, each with the card's Record (`u64`):
/// the Program opens the Record's full view, its Simulation Castle, its effect's editor and its
/// Extension Editor. The names are those of the components that hear them.
pub const OPEN_RECORD: &str = "open-record";
pub const SIMULATE: &str = "open-simulation";
pub const EDIT_EFFECT: &str = "edit-effect";
pub const EDIT_EXTENSIONS: &str = "edit-extensions";
/// Emitted from the root scope when the user makes an Area a Protein Area in place, and when the
/// Protein is removed from it again: the Program saves the Area's new settings, or removes them.
/// Payload: the Area's `ItemId`.
pub const MADE: &str = "protein-area-made";
pub const REMOVED: &str = "protein-area-removed";
/// The query a new Protein Area starts with: every Record, at most 100.
pub const DEFAULT_QUERY: &str = r#"{"source":"record","where":[{"all":[]}],"limit":100}"#;
/// An Area of influence's default colour, the theme's accent at 50 % (the old was a fixed
/// purple whatever the theme: the owner's choice of 2 December 2026), and its edge: the same at half that
/// opacity. The caption is 12 px in the accent on the panel colour.
pub const AREA_FILL: u32 = lince_content::theme::faded(crate::look::ACCENT, 128);
pub const AREA_EDGE: u32 = lince_content::theme::faded(crate::look::ACCENT, 64);
const CAPTION: f32 = 12.0;

/// A premultiplied colour at half its opacity.
fn half(c: u32) -> u32 {
    let ch = |s: u32| ((c >> s) & 0xff) / 2;
    ch(0) | (ch(8) << 8) | (ch(16) << 16) | (ch(24) << 24)
}
/// A card's action button is at least this tall (the old buttons' 30).
pub const ACTIONS_H: f32 = 30.0;
/// The old buttons' padding, caption, the actions' gaps (8 on a line, the old section's 6 between
/// lines) and the "Record actions" title.
const ACTION_PAD: [f32; 2] = [8.0, 5.0];
const ACTION_TEXT: f32 = 14.0;
const ACTION_GAP: [f32; 2] = [8.0, 6.0];
const ACTIONS_TITLE: f32 = 16.0;
/// A Record card is spawned at this height: its own is known once it is built.
pub const RECORD_CARD_H: f32 = 220.0;
/// A relation view's "Title only" Record card: the old relation Castle's 320 wide, and its
/// padding (12) around the title's editor (6, a 22 px line of 1.25, 6): 64 high.
pub const TITLE_CARD: [f32; 2] = [320.0, 64.0];
/// The ranges of an Area's numbers: the card's width, the columns, the gap, a property's side.
pub const WIDTH: (f32, f32) = (80.0, 8_000.0);
pub const COLUMNS: (f32, f32) = (1.0, 32.0);
pub const GAP: (f32, f32) = (0.0, 400.0);
pub const SIDE: (f32, f32) = (24.0, 4_000.0);
/// "Undo presentation" goes back at most this many presentations.
pub const HISTORY: usize = 16;

/// How an Area's cards look: what "Present as" chooses and "Undo presentation" restores.
#[derive(Clone, Debug, PartialEq)]
pub struct Presentation {
    pub name: Arc<str>,
    pub card: CardDef,
    pub record_cards: bool,
}

/// The presentations "Present as" offers: Title Sand, Text Sand, Description Castle, Task Castle
/// and Record Castle.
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

/// An Area's settings as the Program saves them with its placement: everything but its title,
/// its query and its subscription.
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

/// Gives `def` the settings [`to_json`] wrote; what is missing or does not read keeps its value,
/// a number out of range takes the nearest allowed. False when `saved` is not such settings.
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

/// Row keys ordered by how near each row's date is to `today` (days since 1970-01-01), past and
/// future alike; on a tie the earlier date first, then the query's order; rows without a date
/// last, in the query's order.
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

/// The Protein Areas of the program, outside every item's rows: each Area's live definition and
/// what it placed, the local date their date order follows, and the Record cards' view state.
pub struct Areas {
    bound: PerItem<Bound>,
    /// The local date (days since 1970-01-01): the Program sets it at start and at local
    /// midnight; the date in UTC until then.
    today: Signal<i32>,
    /// Changed when an Area gets its binding or loses it.
    changes: Signal<u32>,
    views: RefCell<Option<Rc<card::ViewStore>>>,
}

impl std::fmt::Debug for Areas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Areas").finish_non_exhaustive()
    }
}

impl Areas {
    /// The program's Protein Areas, made at the first call (a World extension).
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

    /// The local date, as days since 1970-01-01: Areas ordered by the nearest date are ordered
    /// again when it changes.
    pub fn set_today(w: &mut World, day: i32) {
        let a = Areas::of(w);
        w.set(a.today, day);
    }

    /// The Record cards' view state (the accordion, per Record): what an Area shown as Record
    /// cards builds its cards with. Without it such an Area shows template cards.
    pub fn set_views(w: &mut World, views: Rc<card::ViewStore>) {
        *Areas::of(w).views.borrow_mut() = Some(views);
    }

    /// Changed whenever an Area gets its binding or loses it: read it with `w.get` to follow.
    pub fn changes(w: &mut World) -> Signal<u32> {
        Areas::of(w).changes
    }

    /// Gives item `item` the binding of a Protein Area with definition `def` — its query, the
    /// cards it places, its arrows — for as long as the item lives or until [`Areas::unbind`].
    /// An item that has one keeps it.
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

    /// Takes the Protein's binding from `item`: its cards and arrows go and its query ends.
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

    /// The live definition of Area `item`, if it has a binding.
    pub fn def(w: &World, item: ItemId) -> Option<Signal<ProteinDef>> {
        w.ext::<Areas>()?.bound.get(w, item).map(|b| b.def)
    }

    /// The subscription of Area `item`'s query.
    pub fn sub(w: &World, item: ItemId) -> Option<SubId> {
        w.ext::<Areas>()?.bound.get(w, item).map(|b| b.sub)
    }

    /// Changes Area `item`'s definition; true when it changed. Its binding is made again.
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

    /// Runs `f` in the scope of Area `item`'s binding: what it makes (an effect that saves the
    /// definition) goes with the binding.
    pub fn within<R>(w: &mut World, item: ItemId, f: impl FnOnce(&mut World) -> R) -> Option<R> {
        let a = Areas::of(w);
        a.bound.within(w, item, f)
    }

    /// Shows Area `item`'s cards as `p`; the presentation it had is kept for
    /// [`Areas::undo_presentation`]. False when nothing changed.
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

    /// "Undo presentation": the presentation Area `item` had before the last [`Areas::present`].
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

    /// How many presentations "Undo presentation" can go back, tracked.
    pub fn undoable(w: &mut World, item: ItemId) -> u32 {
        match w.ext::<Areas>().and_then(|a| a.bound.get(w, item)) {
            Some(b) => w.get(b.undoable),
            None => 0,
        }
    }

    /// What Area `item` says of its query, tracked: why a selection was not followed, "Stopped",
    /// "Loading…", "Closed · rejoin the view", or its results' count.
    pub fn status(w: &mut World, item: ItemId) -> Arc<str> {
        let Some(b) = w.ext::<Areas>().and_then(|a| a.bound.get(w, item)) else {
            return "Stopped".into();
        };
        let said = w.get(b.notice);
        if !said.is_empty() {
            return said;
        }
        let (enabled, matching) = w.with(b.def, |d| (d.enabled, d.view == View::MatchOnly));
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

/// An added column's cell under a card is this tall (Records' RX72).
pub const COLUMN_H: f32 = 180.0;

/// The Area's own state: what it placed (row key → order and group) and the group titles.
#[derive(Default)]
struct Placed {
    rows: FxHashMap<RowKey, (u32, [u32; 2])>,
    groups: (Vec<Arc<str>>, Vec<Arc<str>>),
    arranged: bool,
}

/// Group titles of one axis, ordered: numbers numerically, text alphabetically, "Unset" last.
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

/// The builder of a Protein Area item. Its data binding is made the first time it is built; with
/// [`protein_area_parts`] and `World::add_bound_item` it is made when the Area is declared, so an
/// Area shown only as a summary still places its cards.
pub fn protein_area(def: ProteinDef) -> Builder {
    protein_area_parts(def).0
}

/// The builder of a Protein Area item and its binder: the binder makes the Area's data binding
/// (query, placements, groups, filter, arrows) once, in the item's kept scope; the builder makes
/// its rows, and makes the binding too if the binder never ran.
pub fn protein_area_parts(def: ProteinDef) -> (Builder, lince_content::world::Binder) {
    let d2 = def.clone();
    let binder: lince_content::world::Binder =
        Rc::new(move |w: &mut World, item| Areas::bind(w, item, &d2));
    let builder: Builder = Rc::new(move |w: &mut World, item, root| {
        let (fill, edge) = def.colour.map_or((AREA_FILL, AREA_EDGE), |c| (c, half(c)));
        let col = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .gap(4.0),
            Visual {
                fill,
                border: 1.0,
                border_colour: edge,
                ..Visual::NONE
            },
        );
        let t = w.label(
            col,
            LayoutStyle::default().pad_xy(2.0, 1.0),
            card::text(CAPTION, card::ACCENT),
            &format!("{} · No force", def.title),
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
        if let Some(it) = w.items.get_mut(&item) {
            it.body = lince_content::world::BodyHit::Band(12.0);
        }
        w.rows.handlers.entry(t).or_default().drag = true;
        Areas::bind(w, item, &def);
        let Some(live) = Areas::def(w, item) else {
            return;
        };
        let inner = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .pad(card::CARD_PAD)
                .gap(4.0),
            Visual::NONE,
        );
        let controls = w.node(inner, NodeKind::Box, LayoutStyle::column(), Visual::NONE);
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
    });
    (builder, binder)
}

/// What the Area's binding keeps for its rows and its controls.
struct Bound {
    /// What the Area says instead of its status: why a selection was not followed.
    notice: Signal<Arc<str>>,
    /// The Area's definition now.
    def: Signal<ProteinDef>,
    sub: SubId,
    /// What the Area placed.
    placed: Rc<RefCell<Placed>>,
    /// The presentations "Undo presentation" goes back to, oldest first, and how many.
    history: RefCell<Vec<Presentation>>,
    undoable: Signal<u32>,
}

/// The Area's data binding, made once per Area in its kept scope: its definition as a signal,
/// and the binding of that definition, made again whenever it changes — what the definition
/// before placed goes first; a stopped Area asks nothing and places nothing.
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
    let placed = Rc::new(RefCell::new(Placed::default()));
    let p = placed.clone();
    w.effect(move |w| {
        let def = w.get(live);
        w.untrack(|w| {
            let gone: Vec<RowKey> = {
                let mut p = p.borrow_mut();
                p.arranged = false;
                p.groups = Default::default();
                p.rows.drain().map(|(k, _)| k).collect()
            };
            if !gone.is_empty() {
                w.despawn(item, gone);
                w.set_edges_coloured(item, &[]);
                w.set_overlay(item, None, Vec::new());
            }
            if !def.enabled {
                if w.store
                    .subs
                    .get(&sub)
                    .is_some_and(|s| s.owner == Some(item))
                {
                    w.unsubscribe(sub);
                }
                return;
            }
            run(w, item, &def, notice, today, views.clone(), p.clone());
        });
    });
    Bound {
        notice,
        def: live,
        sub,
        placed,
        history: RefCell::default(),
        undoable,
    }
}

/// What a card offers under its fields.
#[derive(Clone)]
struct CardActions {
    record_cards: bool,
    /// "Simulate": a Record of this Cell's only (the old card offered it for a local Record).
    simulate: bool,
    effects: bool,
    delete: bool,
    /// The card's date fields the user can set: start, due.
    dates: [bool; 2],
}

/// A button of a card's actions: the old card's buttons, a 14 px caption in the accent border,
/// padded 8 × 5, at least 30 high.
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

/// A Record card with its Record's actions inside its frame, as the old Record Castle row (a
/// Kanban column's card): the Record card's shape, then "Record actions".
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
        let frame = card::record_card_body(w, root, record, &views);
        card_actions(w, frame, record, &actions);
    })
}

/// "Record actions" in the frame of a card of another Organ's Record (a Kanban reading that
/// Organ): "WGSL effect…" and "Extensions…", as the old card offered on such a Record
/// (`protein_area/rows.rs` at `51684cbe`); the Program opens them on that Organ's Record, through
/// the Organ connection. "Simulate" was a local Record's only.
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

/// A button of a card's actions that asks the Program for a component on the card's Record.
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

/// A card's actions under its fields: "Open Record" on a template card; "Simulate",
/// "WGSL effect…" (with Record effects on) and "Extensions…" on a Record card; a date picker per
/// date field the card edits (Boards' picker, when the Program installed it); "Delete this
/// Record" when the Area offers it.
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

/// The binding of one definition: the query, membership as placement operations, groups, the
/// date order, the match-only filter and the arrows among members. Everything it makes belongs
/// to the computation that called it, and goes when the definition changes.
fn run(
    w: &mut World,
    item: ItemId,
    def: &ProteinDef,
    notice: Signal<Arc<str>>,
    today: Signal<i32>,
    views: Option<Rc<card::ViewStore>>,
    placed: Rc<RefCell<Placed>>,
) {
    let sub = def.sub;
    let title_only = def.view == View::Relation;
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
    if def.listen_record_selection {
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
    let card_builder: Builder = Rc::new(move |w: &mut World, it, root| {
        if fit_height {
            w.set_layout(
                root,
                LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit),
            );
        }
        if let Some(r) = w.items.get(&it).and_then(|i| i.record) {
            let (frame, inst) = match (&card_views, tpl) {
                (Some(_), _) if title_only => {
                    card::record_card_title(w, root, r, item);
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
        let keys = w.sub_keys(sub);
        let records: FxHashMap<RowKey, RecordId> = w
            .store
            .subs
            .get(&sub)
            .map(|s| s.records.clone())
            .unwrap_or_default();
        let keys = match due {
            Some(f) if def2.view != View::MatchOnly => {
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
                w.arrange(item, arrangement);
                p.groups = (xs.clone(), ys.clone());
                p.arranged = true;
            }
            let mut spawn = Vec::new();
            let mut moved = Vec::new();
            let mut seen: FxHashMap<RowKey, ()> = FxHashMap::default();
            for (i, &k) in keys.iter().enumerate() {
                seen.insert(k, ());
                let r = rec(k);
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
                            size: card_size,
                            title,
                            colour: w.theme().colour(crate::look::CARD),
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
            }
            drop(p);
            w.despawn(item, gone);
            w.reorder(item, moved);
            let mode = match (&def2.view, &def2.spawn) {
                (View::Relation, SpawnMode::AtSource) => SpawnMode::AfterPhysics { ticks: 0 },
                (_, m) => m.clone(),
            };
            w.spawn(item, spawn, mode, card_builder.clone());
        });
    });
    if def.arrows || def.view == View::Relation {
        let p3 = placed.clone();
        w.effect(move |w| {
            let keys = w.sub_keys(sub);
            let _ = w.placed_signal();
            let Some(lf) = links else { return };
            w.track_theme();
            let tints = lince_content::tint::Tints::of(w, item);
            let tints = w.get(tints);
            let (pairs, labels): (
                Vec<(ItemId, ItemId, u32)>,
                Vec<lince_content::vocab::OverlayShape>,
            ) = w.untrack(|w| {
                let records: FxHashMap<RowKey, RecordId> = w
                    .store
                    .subs
                    .get(&sub)
                    .map(|s| s.records.clone())
                    .unwrap_or_default();
                let by_record: FxHashMap<RecordId, RowKey> =
                    records.iter().map(|(k, r)| (*r, *k)).collect();
                let mut out = Vec::new();
                let mut labels = Vec::new();
                for &k in &keys {
                    let r = records.get(&k).copied().unwrap_or(k);
                    if let Value::Ids(ids) = w.store.peek(r, lf) {
                        for to in ids.iter() {
                            if let (Some(a), Some(b)) = (
                                w.item_of_row(item, k),
                                by_record.get(to).and_then(|kb| w.item_of_row(item, *kb)),
                            ) {
                                let colour = tints.links.get(&(r, *to)).copied();
                                out.push((a, b, colour.unwrap_or(crate::look::BORDER)));
                                if let Some(name) = tints.names.get(&(r, *to)) {
                                    labels.push(lince_content::vocab::OverlayShape::EdgeLabel {
                                        a,
                                        b,
                                        text: name.clone(),
                                        colour: colour.unwrap_or(crate::look::MUTED),
                                    });
                                }
                            }
                        }
                    }
                }
                (out, labels)
            });
            let _ = p3.borrow().rows.len();
            w.set_edges_coloured(item, &pairs);
            w.set_overlay(item, None, labels);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
