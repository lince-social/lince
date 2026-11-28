//! The Protein Area (`05y`, C13).
//!
//! A live query through the store: its rows become card placements, which the Stage owns, with
//! their order and group; the Stage computes targets. There are no pages: every result is a
//! placement, and only the cards the views can read are built (R29: one view holds 1,000). A
//! membership change costs the operations and the cards they touch, never the result size.
//! Grouping on two axes is computed here from the rows' fields until the backend sends groups
//! (package D5); a relation view arranges its members by the graph layout and draws the links
//! among them; a match-only filter places nothing and hands its Record set to Dynamics.

use crate::card::{self, CardDef, MUTED};
use lince_content::bus::{FieldId, RecordId, RowKey, SubDemand, SubId, Value};
use lince_content::place::{Arrangement, SpawnMode, SpawnRow};
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeKind, Role, Semantics};
use lince_content::style::{rgba, LayoutStyle, Sizing, Visual};
use lince_content::vocab::{AreaRules, GraphLayout, ItemId, RecordSet};
use lince_content::view_state::PerItem;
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
}

/// The event a Time Castle emits when an entry is selected; its payload is the Record (`u64`).
pub const RECORD_SELECTED: &str = "Record selected";
/// Why a selection is not followed while the Area's Records have unsaved edits (Life's TC61).
pub const UNSAVED_EDITS: &str = "Save the current Record edits before selecting another occurrence.";

impl ProteinDef {
    pub fn new(title: &str, query: &str, sub: SubId) -> ProteinDef {
        ProteinDef { title: title.into(), query: query.into(), sub, card: CardDef::default(), columns: 1, gap: 16.0, group_x: None, group_y: None, spawn: SpawnMode::AtSource, view: View::Cards, arrows: false, listen_record_selection: false }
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
    let t: Arc<str> = if matches!(v, Value::None) { "Unset".into() } else { v.display() };
    titles.iter().position(|x| *x == t).map_or(u32::MAX, |i| i as u32)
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
    let bound: Rc<PerItem<Bound>> = Rc::default();
    let (b2, d2) = (bound.clone(), def.clone());
    let binder: lince_content::world::Binder = Rc::new(move |w: &mut World, item| {
        b2.get_or_make(w, item, |w| bind(w, item, &d2));
    });
    let builder: Builder = Rc::new(move |w: &mut World, item, root| {
        let def = def.clone();
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(10.0).gap(4.0), Visual { fill: rgba(236, 239, 245, 255), border_colour: rgba(150, 160, 190, 255), border: 1.0, radius: 10.0, shadow: None });
        let t = w.label(col, LayoutStyle::default(), card::text(15.0, card::INK), &def.title);
        w.semantics(t, Semantics { role: Role::Label, ..Default::default() });
        // Input only on the outline band, the title and the controls: the interior is canvas
        // (a press there pans or starts a selection).
        if let Some(it) = w.items.get_mut(&item) {
            it.body = lince_content::world::BodyHit::Band(12.0);
        }
        w.rows.handlers.entry(t).or_default().drag = true;
        // The Area's own controls, built by the tool that owns them (Records: "Configure
        // Protein", "Configure color rules"), when the Program installed it.
        if def.view != View::MatchOnly
            && let Some(controls) = w.ext::<lince_tool_hosts::AreaControls>()
        {
            (controls.0)(w, col, item, def.arrows || def.view == View::Relation);
        }
        let sub = def.sub;
        // The data binding lives as long as the Area, not only its rows (C-50): its query, the
        // placements it makes and their arrows go on while its own box is not shown.
        let notice = bound.get_or_make(w, item, |w| bind(w, item, &def)).notice;
        let status = w.bound_label(col, LayoutStyle::default(), card::text(12.0, MUTED), move |w| {
            let said = w.get(notice);
            if !said.is_empty() {
                return said;
            }
            let n = w.sub_keys(sub).len();
            match w.store.subs.get(&sub) {
                Some(s) if s.closed.is_some() => "Closed · rejoin the view".into(),
                Some(s) if s.rev == 0 => "Loading…".into(),
                _ => format!("Live · {n} results").into(),
            }
        });
        w.semantics(status, Semantics { role: Role::Label, name: Some("status".into()), live: Some(lince_content::rows::Live::Polite), ..Default::default() });
    });
    (builder, binder)
}

/// What the Area's binding keeps for its rows.
struct Bound {
    /// What the Area says instead of its status: why a selection was not followed.
    notice: lince_content::reactive::Signal<Arc<str>>,
}

/// The Area's data binding: the query, membership as placement operations, groups, the
/// match-only filter and the arrows among members. Made once per Area, in its kept scope.
fn bind(w: &mut World, item: ItemId, def: &ProteinDef) -> Bound {
    let sub = def.sub;
    let notice = w.signal(Arc::<str>::from(""));
    // The subscription: every member's keys; full rows for what the cards show (C13: summary
    // fields for every member, full rows for Live members — the window is the whole result
    // until the backend splits it).
    let mut fields: Vec<FieldId> = def.card.properties.iter().filter_map(|p| w.schema.id(&p.field)).collect();
    for g in [&def.group_x, &def.group_y].into_iter().flatten() {
        fields.extend(w.schema.id(g));
    }
    fields.extend(w.schema.id("head"));
    fields.extend(w.schema.id("links"));
    fields.sort_unstable();
    fields.dedup();
    let keys_only = def.view == View::MatchOnly;
    // The query belongs to the Area (C-45, C-50): live while the Area exists, whether its own
    // box is shown or not, ended when it is closed; one the Program opened stays the Program's.
    let demand = SubDemand { live: true, window: 0..u32::MAX, fields: fields.clone().into(), keys_only };
    w.hold_query(item, sub, def.query.clone(), demand.clone());
    if def.listen_record_selection {
        // A selection made elsewhere in the event scope (a Time Castle's entry): the Area shows
        // that one Record — its query re-issued as `record {id}`, which the Program answers by
        // the Record's id — unless one of its Records has edits not yet saved (Life's TC60–TC61).
        let name = w.rt.event_name(RECORD_SELECTED);
        // What a card can edit: its own fields, and a Record's title, body and quantity.
        let mut edited = fields.clone();
        edited.extend(["body", "quantity"].iter().filter_map(|f| w.schema.id(f)));
        w.listen(name, move |w, msg| {
            let Some(record) = msg.payload.downcast_ref::<u64>().copied() else { return };
            let records: Vec<RecordId> = w.store.subs.get(&sub).map(|s| s.keys.iter().map(|k| s.records.get(k).copied().unwrap_or(*k)).collect()).unwrap_or_default();
            let unsaved = records.iter().any(|r| edited.iter().any(|f| w.save_status(*r, *f) != lince_content::text::session::SaveStatus::Clean));
            if unsaved {
                w.set(notice, Arc::from(UNSAVED_EDITS));
                return;
            }
            w.set(notice, Arc::from(""));
            w.hold_query(item, sub, format!("record {record}").into(), demand.clone());
        });
    }
    let tpl = card::compile(w, &def.card, None);
    let fit_height = def.view != View::Relation;
    let tinted = def.arrows || def.view == View::Relation;
    let columns = lince_content::columns::Columns::of(w, item);
    let card_builder: Builder = Rc::new(move |w: &mut World, it, root| {
        // In a grid, as tall as its content: the card reports its natural height and the Stage's
        // arrangement sizes its line by it (`05y` §4, C-43). In a relation view the card keeps
        // the size it was spawned with: a body that changes size as it is built would stir the
        // layout every time a card comes into view.
        if fit_height {
            w.set_layout(root, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit));
        }
        if let Some(r) = w.items.get(&it).and_then(|i| i.record) {
            let inst = w.instantiate(tpl, root, r);
            // Colours another tool gives this Area's cards (the relation colour rules): the
            // card's own come back when its Record is no longer named.
            if tinted {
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
            // Columns another tool adds to this Area's cards (Records' extension columns): one
            // cell per binding under the card, filled by the tool that owns them. A relation
            // view's card, which otherwise keeps its size, grows to hold them.
            w.effect(move |w| {
                let bindings = w.get(columns);
                if bindings.is_empty() {
                    return;
                }
                let Some(column) = w.ext::<lince_tool_hosts::ExtensionColumn>() else { return };
                w.untrack(|w| {
                    if !fit_height {
                        w.set_layout(root, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit));
                    }
                    for binding in bindings.iter() {
                        let cell = w.node(root, NodeKind::Scroll, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fixed(COLUMN_H)).scroll_y(), Visual::NONE);
                        (column.0)(w, cell, it, r, binding);
                    }
                });
            });
        }
    });
    let placed = Rc::new(RefCell::new(Placed::default()));
    let (gx, gy) = (def.group_x.as_ref().and_then(|g| w.schema.id(g)), def.group_y.as_ref().and_then(|g| w.schema.id(g)));
    let head = w.schema.id("head");
    let links = w.schema.id("links");
    // Membership → placements: operations, never the whole result.
    let p2 = placed.clone();
    let def2 = def.clone();
    // Cards are spawned at the template's natural size (no data needed), so the batch settles
    // them at the size they are built at: no Resize when they are.
    let card_size = card::natural_size(&def.card, false);
    w.effect(move |w| {
        let keys = w.sub_keys(sub);
        w.untrack(|w| {
            let records: FxHashMap<RowKey, RecordId> = w.store.subs.get(&sub).map(|s| s.records.clone()).unwrap_or_default();
            let rec = |k: RowKey| records.get(&k).copied().unwrap_or(k);
            if def2.view == View::MatchOnly {
                let set = RecordSet::from_query_order(keys.iter().map(|k| rec(*k)));
                w.set_area_rules(item, 0, Some(AreaRules { entry: None, leaving: None, enabled: true, filter: Some(Arc::new(set)) }));
                return;
            }
            // Groups on two axes: the backend's when it arranges the result (package D5);
            // computed here from the rows' fields only without one.
            let backend = w.store.subs.get(&sub).and_then(|s| s.groups.clone());
            let (xs, ys) = match &backend {
                Some(g) => (g.x.clone(), g.y.clone()),
                None => (
                    gx.map(|f| order_groups(keys.iter().map(|k| w.store.peek(rec(*k), f)).collect())).unwrap_or_default(),
                    gy.map(|f| order_groups(keys.iter().map(|k| w.store.peek(rec(*k), f)).collect())).unwrap_or_default(),
                ),
            };
            let cells: FxHashMap<RowKey, [u32; 2]> = backend.as_ref().map(|g| g.cells.iter().copied().collect()).unwrap_or_default();
            let mut p = p2.borrow_mut();
            let grouped = gx.is_some() || gy.is_some() || backend.is_some();
            if !p.arranged || p.groups != (xs.clone(), ys.clone()) {
                let arrangement = match def2.view {
                    View::Relation => Arrangement::Graph(GraphLayout::default()),
                    _ if grouped => Arrangement::Groups { columns: def2.columns.clamp(1, 32), card_width: def2.card.width, gap: def2.gap, inset: 12.0, x: xs.clone(), y: ys.clone(), x_rightward: true, y_downward: true },
                    _ => Arrangement::Grid { columns: def2.columns.clamp(1, 32), card_width: def2.card.width, gap: def2.gap, inset: 12.0, min_height: 48.0, max_height: 4000.0 },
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
                    None => [gx.map_or(u32::MAX, |f| group_of(&xs, &w.store.peek(r, f))), gy.map_or(u32::MAX, |f| group_of(&ys, &w.store.peek(r, f)))],
                };
                match p.rows.get(&k) {
                    None => {
                        let title = head.map_or_else(|| Arc::from(""), |f| w.store.peek(r, f).display());
                        spawn.push(SpawnRow { key: k, record: r, order: i as u32, group, size: card_size, title, colour: rgba(52, 58, 72, 255) });
                    }
                    Some(&(o, g)) if o != i as u32 || g != group => moved.push((k, i as u32, group)),
                    _ => {}
                }
                p.rows.insert(k, (i as u32, group));
            }
            let gone: Vec<RowKey> = p.rows.keys().copied().filter(|k| !seen.contains_key(k)).collect();
            for k in &gone {
                p.rows.remove(k);
            }
            drop(p);
            w.despawn(item, gone);
            w.reorder(item, moved);
            // A relation view's cards are settled by a real step with collisions before they
            // are shown (`05u` #32): the graph layout places them (0 ticks: the default 120).
            let mode = match (&def2.view, &def2.spawn) {
                (View::Relation, SpawnMode::AtSource) => SpawnMode::AfterPhysics { ticks: 0 },
                (_, m) => m.clone(),
            };
            w.spawn(item, spawn, mode, card_builder.clone());
        });
    });
    // Arrows between linked members, once their items exist (`05y` §7, C13).
    if def.arrows || def.view == View::Relation {
        let p3 = placed.clone();
        w.effect(move |w| {
            let keys = w.sub_keys(sub);
            let _ = w.placed_signal();
            let Some(lf) = links else { return };
            // A link another tool coloured (the relation colour rules) is drawn in that colour.
            let tints = lince_content::tint::Tints::of(w, item);
            let tints = w.get(tints);
            let pairs: Vec<(ItemId, ItemId, u32)> = w.untrack(|w| {
                let records: FxHashMap<RowKey, RecordId> = w.store.subs.get(&sub).map(|s| s.records.clone()).unwrap_or_default();
                let by_record: FxHashMap<RecordId, RowKey> = records.iter().map(|(k, r)| (*r, *k)).collect();
                let mut out = Vec::new();
                for &k in &keys {
                    let r = records.get(&k).copied().unwrap_or(k);
                    if let Value::Ids(ids) = w.store.peek(r, lf) {
                        for to in ids.iter() {
                            // Only links whose two ends are members (R28).
                            if let (Some(a), Some(b)) = (w.item_of_row(item, k), by_record.get(to).and_then(|kb| w.item_of_row(item, *kb))) {
                                out.push((a, b, tints.links.get(&(r, *to)).copied().unwrap_or(rgba(120, 130, 160, 255))));
                            }
                        }
                    }
                }
                out
            });
            let _ = p3.borrow().rows.len();
            w.set_edges_coloured(item, &pairs);
        });
    }
    Bound { notice }
}
