//! Areas of influence the user draws: the Program's side (`01` §3.3, R44–R47).
//!
//! The components are `lince_workspace::areas` (the Area on the canvas and the edit panel's
//! Areas tab) and [`crate::area_draw`] (drawing one with the pointer). Here an Area is:
//!
//! - **saved** as a placement whose content is `Content::Area`, with its Area record (the drawn
//!   shape, the reach, the depth, whether it is on) and its behaviour in the settings it owns
//!   ([`DRAWN`] and the `area.*` keys below), as the scene's model says (`05z` §1);
//! - **added** through the additions' path at the view's centre plus the offset the component gives
//!   ([`crate::store::add`]), and **restored** with its workspace ([`crate::store::restorable`]);
//! - **declared** ([`declare`]): its element built by the components' builder, and what the physics
//!   thread needs of it sent to the Stage as the one Area inside its item (`World::areas` with
//!   `AreaDef::drawn`), again whenever its settings, its box or its filter's matches change. The
//!   Stage keeps it at the item's place as the user moves and resizes it;
//! - **followed for saving**: its settings through the saver ([`crate::saving::watch`]), its Area
//!   record through the additions' lane as an operation that is no undo step, like view state.
//!
//! The filter is a Protein query held for the Area's life (keys only): its matches are the
//! Records the force moves (R44).

use std::rc::Rc;
use std::sync::Arc;

use lince_content::bus::SubDemand;
use lince_content::reactive::RtExt;
use lince_content::vocab::{GraphLayout, Immunity, ItemId, RecordSet};
use lince_content::world::World;
use lince_scene::{Area, Content, Pid, SceneOp, Text, Value};
use lince_wire::dynamics::{Axis, Force, ForceKind, ForceLaw, Sort};
use lince_wire::{AreaDef, DrawnArea};
use lince_workspace::areas::{self as ui, Areas, NewArea, Outline, Pull, Reach, Sorting, Spec};

use crate::adding::NewItem;

/// The setting that marks an Area the user drew (`true`).
pub const DRAWN: &str = "area.drawn";
/// Its name (the placement's title is what it was made with).
pub const NAME: &str = "area.name";
/// "attract" or "repel", then "simple" or "newtonian", then the strength.
pub const FORCE: &str = "area.force";
/// The force's target as an offset from the centre: a list of two numbers.
pub const TARGET: &str = "area.target";
/// "horizontal" or "vertical", then "forward" or "reversed", then the strength.
pub const SORT: &str = "area.sort";
pub const SCALE: &str = "area.scale";
/// The immunity mode's name, in lower case.
pub const IMMUNITY: &str = "area.immunity";
/// The Protein query of the Records the force moves.
pub const FILTER: &str = "area.filter";
/// `true`: its Record changes are switched off (absent: on).
pub const CHANGES_OFF: &str = "area.changes.off";
/// What a crossing changes, on entry and on exit: a list of five texts — the quantity
/// operation, then the Assertions added, the Assertions removed, the people assigned and the
/// people unassigned, each joined by ", ".
pub const ENTER: &str = "area.changes.enter";
pub const LEAVE: &str = "area.changes.leave";
/// Its creation defaults for new Records: the file origin, the Assertions (a list of the draft
/// assertion editor's entries), and `true` when they apply to every Record made in its workspace.
pub const ORIGIN: &str = "area.creation.origin";
pub const ASSERTIONS: &str = "area.creation.assertions";
pub const EVERYWHERE: &str = "area.creation.everywhere";
/// Its background: a list of four integers, red, green, blue and opacity (0–255).
pub const BACKGROUND: &str = "area.background";
/// `true`: it is a hole to the workspace before its own (absent: no hole).
pub const HOLE: &str = "area.hole";
/// Its graph layout while on: a list of five numbers — centre pull, repulsion, link spacing,
/// clearance and cooling (absent: off).
pub const GRAPH: &str = "area.graph";

fn setting<'a>(settings: &'a [(Text, Value)], key: &str) -> Option<&'a Value> {
    settings.iter().find(|(k, _)| &**k == key).map(|(_, v)| v)
}

fn text<'a>(settings: &'a [(Text, Value)], key: &str) -> Option<&'a str> {
    match setting(settings, key) {
        Some(Value::Text(t)) => Some(&**t),
        _ => None,
    }
}

fn number(v: &Value) -> Option<f32> {
    match v {
        Value::Float(f) => Some(*f as f32),
        Value::Int(i) => Some(*i as f32),
        _ => None,
    }
}

/// A crossing's changes from its saved list ([`ENTER`], [`LEAVE`]).
fn crossing(settings: &[(Text, Value)], key: &str) -> ui::changes::Crossing {
    let mut c = ui::changes::Crossing::default();
    if let Some(Value::List(l)) = setting(settings, key) {
        for (part, v) in ui::changes::Part::ALL.iter().zip(l.iter()) {
            if let Value::Text(t) = v {
                part.set(&mut c, t);
            }
        }
    }
    c
}

/// The list a crossing's changes are saved as.
fn crossing_value(c: &ui::changes::Crossing) -> Value {
    Value::List(
        ui::changes::Part::ALL
            .iter()
            .map(|p| Value::Text(Text::from(p.text(c))))
            .collect::<Vec<_>>()
            .into(),
    )
}

fn byte(v: &Value) -> Option<u8> {
    match v {
        Value::Int(i) => u8::try_from(*i).ok(),
        _ => None,
    }
}

/// Whether these are the settings of an Area the user drew.
pub fn is_drawn(settings: &[(Text, Value)]) -> bool {
    matches!(setting(settings, DRAWN), Some(Value::Bool(true)))
}

fn immunity_word(i: Immunity) -> &'static str {
    match i {
        Immunity::None => "none",
        Immunity::External => "external",
        Immunity::Internal => "internal",
        Immunity::All => "all",
        Immunity::Containment => "containment",
        Immunity::Isolation => "isolation",
    }
}

/// An Area as the components hold it, from what is saved: its Area record, its placement's title and
/// box, and its settings. What is missing or out of range takes its default.
pub fn from_saved(
    title: &str,
    natural: [f32; 2],
    area: Option<&Area>,
    settings: &[(Text, Value)],
) -> Spec {
    let outline = match area.map(|a| &a.shape) {
        Some(lince_scene::Shape::Ellipse) => Outline::Circle,
        Some(lince_scene::Shape::Polygon(points) | lince_scene::Shape::Freehand(points))
            if natural[0] > 0.0 && natural[1] > 0.0 =>
        {
            let fractions: Vec<[f32; 2]> = points
                .iter()
                .map(|p| {
                    [
                        (p[0] / natural[0]).clamp(-0.5, 0.5),
                        (p[1] / natural[1]).clamp(-0.5, 0.5),
                    ]
                })
                .collect();
            if ui::outline_ok(&fractions) {
                Outline::Drawn(fractions.into())
            } else {
                Outline::Square
            }
        }
        _ => Outline::Square,
    };
    let mut spec = Spec::new(outline);
    spec.name = Arc::from(
        text(settings, NAME)
            .filter(|n| !n.trim().is_empty())
            .unwrap_or(if title.trim().is_empty() {
                ui::UNNAMED
            } else {
                title
            }),
    );
    if let Some(a) = area {
        spec.reach = match a.reach {
            lince_scene::Reach::Unlimited => Reach::Unlimited,
            lince_scene::Reach::Square { radius } => Reach::Square(radius),
            lince_scene::Reach::Shape { radius } => Reach::Shape(radius),
        };
        spec.depth = a.depth;
        spec.enabled = a.enabled;
    }
    if let Some(words) = text(settings, FORCE) {
        let mut w = words.split_whitespace();
        let (kind, law, strength) = (
            w.next(),
            w.next(),
            w.next().and_then(|s| s.parse::<f32>().ok()),
        );
        if let Some(strength) = strength.filter(|s| *s > 0.0) {
            spec.pull = Some(Pull {
                repel: kind == Some("repel"),
                newtonian: law == Some("newtonian"),
                strength,
            });
        }
    }
    if let Some(Value::List(l)) = setting(settings, TARGET)
        && let [x, y] = &l[..]
        && let (Some(x), Some(y)) = (number(x), number(y))
    {
        spec.target = Some([x, y]);
    }
    if let Some(words) = text(settings, SORT) {
        let mut w = words.split_whitespace();
        let (axis, way, strength) = (
            w.next(),
            w.next(),
            w.next().and_then(|s| s.parse::<f32>().ok()),
        );
        spec.sort = Some(Sorting {
            vertical: axis == Some("vertical"),
            reversed: way == Some("reversed"),
            strength: strength.unwrap_or(100.0),
        });
    }
    if let Some(scale) = setting(settings, SCALE).and_then(number) {
        spec.scale = scale;
    }
    if let Some(word) = text(settings, IMMUNITY) {
        spec.immunity = ui::IMMUNITIES
            .iter()
            .map(|(m, _)| *m)
            .find(|m| immunity_word(*m) == word)
            .unwrap_or(Immunity::None);
    }
    spec.filter = Arc::from(text(settings, FILTER).unwrap_or(""));
    spec.changes_on = !matches!(setting(settings, CHANGES_OFF), Some(Value::Bool(true)));
    spec.changes.enter = crossing(settings, ENTER);
    spec.changes.leave = crossing(settings, LEAVE);
    spec.creation.origin = Arc::from(text(settings, ORIGIN).unwrap_or(""));
    if let Some(Value::List(l)) = setting(settings, ASSERTIONS) {
        spec.creation.assertions = l
            .iter()
            .filter_map(|v| match v {
                Value::Text(t) => Some(t.clone()),
                _ => None,
            })
            .collect();
    }
    spec.creation.everywhere = matches!(setting(settings, EVERYWHERE), Some(Value::Bool(true)));
    if let Some(Value::List(l)) = setting(settings, BACKGROUND)
        && let [r, g, b, a] = &l[..]
        && let (Some(r), Some(g), Some(b), Some(a)) = (byte(r), byte(g), byte(b), byte(a))
    {
        spec.background = Some([r, g, b, a]);
    }
    spec.hole = matches!(setting(settings, HOLE), Some(Value::Bool(true)));
    if let Some(Value::List(l)) = setting(settings, GRAPH)
        && let [c, r, l, k, q] = &l[..]
        && let (Value::Float(c), Value::Float(r), Value::Float(l), Value::Float(k), Value::Float(q)) =
            (c, r, l, k, q)
    {
        spec.graph = Some(GraphLayout {
            centre_pull: *c,
            repulsion: *r,
            link_spacing: *l,
            clearance: *k,
            cooling: *q,
        });
    }
    if !spec.valid() {
        let mut plain = Spec::new(spec.outline.clone());
        plain.name = if spec.name.chars().count() <= ui::MAX_NAME {
            spec.name.clone()
        } else {
            Arc::from(ui::UNNAMED)
        };
        if !plain.valid() {
            plain.outline = Outline::Square;
        }
        return plain;
    }
    spec
}

/// The settings an Area saves, keys in a fixed order; what it does not have is absent.
pub fn settings_of(spec: &Spec) -> Vec<(Text, Value)> {
    let t = |s: &str| Value::Text(Text::from(s));
    let mut out = vec![
        (Text::from(DRAWN), Value::Bool(true)),
        (Text::from(NAME), t(&spec.name)),
    ];
    if let Some(p) = spec.pull {
        out.push((
            Text::from(FORCE),
            t(&format!(
                "{} {} {}",
                if p.repel { "repel" } else { "attract" },
                if p.newtonian { "newtonian" } else { "simple" },
                p.strength
            )),
        ));
    }
    if let Some(target) = spec.target {
        out.push((
            Text::from(TARGET),
            Value::List(Arc::from(vec![
                Value::Float(f64::from(target[0])),
                Value::Float(f64::from(target[1])),
            ])),
        ));
    }
    if let Some(s) = spec.sort {
        out.push((
            Text::from(SORT),
            t(&format!(
                "{} {} {}",
                if s.vertical { "vertical" } else { "horizontal" },
                if s.reversed { "reversed" } else { "forward" },
                s.strength
            )),
        ));
    }
    if (spec.scale - 1.0).abs() > 1e-6 {
        out.push((Text::from(SCALE), Value::Float(f64::from(spec.scale))));
    }
    if spec.immunity != Immunity::None {
        out.push((Text::from(IMMUNITY), t(immunity_word(spec.immunity))));
    }
    if !spec.filter.trim().is_empty() {
        out.push((Text::from(FILTER), t(spec.filter.trim())));
    }
    if !spec.changes_on {
        out.push((Text::from(CHANGES_OFF), Value::Bool(true)));
    }
    for (key, c) in [(ENTER, &spec.changes.enter), (LEAVE, &spec.changes.leave)] {
        if !c.is_empty() {
            out.push((Text::from(key), crossing_value(c)));
        }
    }
    if !spec.creation.origin.is_empty() {
        out.push((
            Text::from(ORIGIN),
            Value::Text(spec.creation.origin.clone()),
        ));
    }
    if !spec.creation.assertions.is_empty() {
        out.push((
            Text::from(ASSERTIONS),
            Value::List(
                spec.creation
                    .assertions
                    .iter()
                    .map(|a| Value::Text(a.clone()))
                    .collect::<Vec<_>>()
                    .into(),
            ),
        ));
    }
    if spec.creation.everywhere {
        out.push((Text::from(EVERYWHERE), Value::Bool(true)));
    }
    if let Some(c) = spec.background {
        out.push((
            Text::from(BACKGROUND),
            Value::List(
                c.iter()
                    .map(|v| Value::Int(i64::from(*v)))
                    .collect::<Vec<_>>()
                    .into(),
            ),
        ));
    }
    if spec.hole {
        out.push((Text::from(HOLE), Value::Bool(true)));
    }
    if let Some(g) = spec.graph {
        out.push((
            Text::from(GRAPH),
            Value::List(
                [
                    g.centre_pull,
                    g.repulsion,
                    g.link_spacing,
                    g.clearance,
                    g.cooling,
                ]
                .into_iter()
                .map(Value::Float)
                .collect::<Vec<_>>()
                .into(),
            ),
        ));
    }
    out
}

/// The Area record an Area saves, for a box of `size`: a drawn outline in units from the box's
/// centre.
pub fn record_of(pid: Pid, spec: &Spec, size: [f32; 2]) -> Area {
    let shape = match &spec.outline {
        Outline::Square => lince_scene::Shape::Box,
        Outline::Circle => lince_scene::Shape::Ellipse,
        Outline::Drawn(points) => lince_scene::Shape::Polygon(
            points
                .iter()
                .map(|p| [p[0] * size[0], p[1] * size[1]])
                .collect(),
        ),
    };
    let reach = match spec.reach {
        Reach::Unlimited => lince_scene::Reach::Unlimited,
        Reach::Square(radius) => lince_scene::Reach::Square { radius },
        Reach::Shape(radius) => lince_scene::Reach::Shape { radius },
    };
    Area {
        shape,
        reach,
        depth: spec.depth,
        enabled: spec.enabled,
        ..Area::new(pid)
    }
}

/// What the physics thread needs of an Area in a box of `size` (logical px of its item, which
/// are workspace units at the item's scale): the one Area inside its item.
pub fn def(spec: &Spec, size: [f32; 2], selector: Option<Arc<RecordSet>>) -> AreaDef {
    let half = [f64::from(size[0]) * 0.5, f64::from(size[1]) * 0.5];
    let shape = match &spec.outline {
        Outline::Square => lince_wire::dynamics::Shape::Rect { half },
        Outline::Circle => lince_wire::dynamics::Shape::Ellipse { half },
        Outline::Drawn(points) => lince_wire::dynamics::Shape::Polygon(
            points
                .iter()
                .map(|p| {
                    [
                        f64::from(p[0]) * f64::from(size[0]),
                        f64::from(p[1]) * f64::from(size[1]),
                    ]
                })
                .collect(),
        ),
    };
    let reach = match spec.reach {
        Reach::Unlimited => lince_wire::dynamics::Reach::Unlimited,
        Reach::Square(r) => lince_wire::dynamics::Reach::Square {
            radius: f64::from(r),
        },
        Reach::Shape(r) => lince_wire::dynamics::Reach::Shape {
            radius: f64::from(r),
        },
    };
    let forces = spec
        .pull
        .map(|p| Force {
            kind: if p.repel {
                ForceKind::Repel
            } else {
                ForceKind::Attract
            },
            law: if p.newtonian {
                ForceLaw::Newtonian
            } else {
                ForceLaw::Simple
            },
            strength: f64::from(p.strength),
            target: spec.target.map(|t| [f64::from(t[0]), f64::from(t[1])]),
        })
        .into_iter()
        .collect();
    let depth = f64::from(
        spec.depth
            .unwrap_or(size[0].min(size[1]))
            .clamp(*ui::DEPTH.start(), *ui::DEPTH.end()),
    );
    AreaDef {
        key: 0,
        rect: [0.0, 0.0, size[0], size[1]],
        sort: spec.sort.map(|s| Sort {
            axis: if s.vertical {
                Axis::Vertical
            } else {
                Axis::Horizontal
            },
            reversed: s.reversed,
            strength: f64::from(s.strength),
        }),
        attract: false,
        immunity: spec.immunity,
        drawn: Some(Box::new(DrawnArea {
            shape,
            reach,
            forces,
            scale: f64::from(spec.scale),
            depth,
            selector,
            active: spec.enabled,
            graph: spec.graph,
        })),
    }
}

/// The Program as the components' host: a new Area goes through the additions' path, at the view's
/// centre plus the offset the component gives.
struct Program;

impl ui::Host for Program {
    fn create(&self, w: &mut World, area: NewArea) -> bool {
        let mut placement =
            crate::adding::new_placement(Content::Area, area.at, area.size, &area.spec.name);
        placement.summary.colour = 0;
        let record = record_of(placement.pid, &area.spec, area.size);
        let settings = settings_of(&area.spec);
        crate::store::add(
            w,
            vec![NewItem {
                placement,
                area: Some(record),
                settings,
            }],
        )
    }

    /// An Assertion of an Area's creation defaults in words, from the draft assertion editor's
    /// entry (`{"concept","pinned","target","address","amount","unit"}`): "#todo → @ana · 2 h".
    fn assertion_label(&self, entry: &str) -> String {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(entry) else {
            return entry.to_string();
        };
        let text = |k: &str| {
            v.get(k)
                .and_then(serde_json::Value::as_str)
                .filter(|t| !t.is_empty())
        };
        let Some(concept) = text("concept").or_else(|| text("pinned")) else {
            return entry.to_string();
        };
        let mut out = format!("#{concept}");
        if let Some(target) = text("target").or_else(|| text("address")) {
            out.push_str(" → ");
            out.push_str(target);
        }
        if let Some(amount) = text("amount") {
            out.push_str(" · ");
            out.push_str(amount);
            if let Some(unit) = text("unit") {
                out.push(' ');
                out.push_str(unit);
            }
        }
        out
    }
}

/// The program's Areas, with the Program as their host and the drawing layer following the tool
/// in hand; made at the first call.
pub fn install(w: &mut World) -> Rc<Areas> {
    if let Some(a) = w.ext::<Areas>() {
        return a;
    }
    let areas = Areas::of(w);
    areas.set_host(Rc::new(Program));
    let a = areas.clone();
    w.set_ext(Rc::new(lince_component_hosts::CreationDefaults(Rc::new(
        move |w: &mut World, form: ItemId, identity: &str| -> Result<Vec<String>, Arc<str>> {
            let defaults = ui::creation::for_form(w, &a, form).map_err(Arc::<str>::from)?;
            crate::adapter::areas::set_origin(
                identity,
                (!defaults.origin.is_empty()).then_some(&*defaults.origin),
            );
            Ok(defaults.assertions.iter().map(|e| e.to_string()).collect())
        },
    ))));
    let root = w.rt.root();
    w.within(root, |w| crate::area_draw::install(w, areas.clone()));
    w.within(root, |w| {
        w.on_shell(Rc::new(
            |w: &mut World, ev: &lince_content::world::ShellEvent| {
                if let lince_content::world::ShellEvent::AreaCrossing { item, change } = ev
                    && !change.held
                {
                    if !change.entered.is_empty() {
                        w.report_operation(*item, "enter an Area");
                    }
                    if !change.left.is_empty() {
                        w.report_operation(*item, "leave an Area");
                    }
                }
            },
        ));
    });
    areas
}

/// Items removed: their Areas leave the components' list.
pub fn forget(w: &mut World, items: &[ItemId]) {
    if let Some(a) = w.ext::<Areas>() {
        a.forget(w, items);
    }
}

/// Declares the Area shown by item `item` of Stage workspace `ws`, added or restored: its
/// element, what the Stage and the physics thread hold of it, and what follows it for saving.
pub fn declare(w: &mut World, item: ItemId, n: &NewItem, ws: u8) {
    let areas = install(w);
    let p = &n.placement;
    let spec = from_saved(&p.summary.title, p.natural, n.area.as_ref(), &n.settings);
    if areas.entry(item).is_some() {
        areas.insert(w, item, ws, spec);
        return;
    }
    let entry = areas.insert(w, item, ws, spec.clone());
    w.add_item(
        item,
        &spec.name,
        ui::view::area(areas.clone(), entry.clone()),
    );
    if w.peek(areas.edit) == Some(true) {
        w.set(areas.chosen, Some(item));
    }
    let scope = w.kept_scope(item);
    let (pid, adder) = (
        p.pid,
        w.ext::<crate::store::Placing>()
            .and_then(|p| p.adder.clone()),
    );
    let first_record = n.area.clone();
    let (remote_filter, remote_changes) = crate::canvas_host::kanban::remote_boundary(n);
    let spatial_kanban = crate::canvas_host::kanban::spatial_region(p, &n.settings);
    let exclude_right_edge = n.area.as_ref().is_some_and(|a| a.right_edge_outside);
    let local_kanban = n
        .settings
        .iter()
        .any(|(k, _)| k.as_ref() == crate::canvas_host::kanban::OWNER)
        && p.pin.is_none()
        && !remote_filter
        && !remote_changes;
    let local_plane = spatial_kanban && local_kanban;
    w.within(scope, |w| {
        if remote_filter || remote_changes {
            w.set_area_rules(item, 0, None);
        }
        if remote_filter {
            w.areas(item, Vec::new());
        }
        if spatial_kanban && !local_plane {
            w.set_area_rules(item, 0, None);
            w.areas(item, Vec::new());
            w.set(entry.standing, ui::changes::Standing::UnsupportedPlane);
        }
        let sub = w.own_sub();
        let e = entry.clone();
        let mut asked: Arc<str> = Arc::from("");
        w.effect(move |w| {
            let filter = w.with(e.spec, |s| Arc::<str>::from(s.filter.trim()));
            if (spatial_kanban && !local_plane)
                || remote_filter
                || filter.is_empty()
                || filter == asked
            {
                return;
            }
            asked = filter.clone();
            w.untrack(|w| {
                w.hold_query(
                    item,
                    sub,
                    filter,
                    SubDemand {
                        live: true,
                        window: 0..u32::MAX,
                        fields: Arc::from([]),
                        keys_only: true,
                    },
                )
            });
        });
        let e = entry.clone();
        w.effect(move |w| {
            let spec = w.get(e.spec);
            let size = w.item_size(item);
            let selector = if spatial_kanban || remote_filter || spec.filter.trim().is_empty() {
                None
            } else {
                let keys = w.sub_keys(sub);
                let records: Vec<u64> = keys
                    .iter()
                    .map(|k| w.sub_record(sub, *k).unwrap_or(*k))
                    .collect();
                Some(Arc::new(RecordSet::from_query_order(records)))
            };
            let status: Arc<str> = match &selector {
                None => Arc::from(""),
                Some(set) if set.is_empty() => Arc::from("No Records match yet."),
                Some(set) => Arc::from(format!("{} Records match.", set.len())),
            };
            w.set(e.status, status);
            if size[0] > 0.0 && size[1] > 0.0 {
                w.untrack(|w| {
                    let area = def(&spec, size, selector);
                    let depth = area.drawn.as_ref().map_or(0.0, |d| d.depth as f32);
                    if local_kanban {
                        w.kanban_area(item, area, exclude_right_edge, spatial_kanban);
                    } else if !spatial_kanban && !remote_filter {
                        w.areas(item, vec![area]);
                    }
                    let volume = if spec.enabled && depth > 0.0 {
                        vec![lince_content::vocab::OverlayShape::Volume {
                            item,
                            depth,
                            colour: lince_controls::look::MUTED,
                        }]
                    } else {
                        Vec::new()
                    };
                    w.set_overlay(item, None, volume);
                });
            }
        });
        let e = entry.clone();
        let mut sent: Option<(u8, [f32; 4])> = None;
        w.effect(move |w| {
            let (open, part) = w.with(e.spec, |s| (s.hole && s.enabled, ui::hole_part(&s.outline)));
            let below = if open {
                crate::workspace::before(w, ws)
            } else {
                None
            };
            let now = below
                .as_ref()
                .zip(part)
                .map(|((stage, _), part)| (*stage, part));
            let name = below.map_or_else(|| Arc::<str>::from(""), |(_, name)| name);
            w.untrack(|w| {
                w.set(e.hole_shows, name);
                if now == sent {
                    return;
                }
                match now {
                    Some((stage, part)) => {
                        let root = w.rt.root();
                        w.within(root, |w| crate::spaces::declare_pending(w, stage));
                        w.hole(item, Some(stage), part);
                    }
                    None => w.hole(item, None, [0.0; 4]),
                }
                sent = now;
            });
        });
        if (!spatial_kanban || local_plane) && !remote_filter && !remote_changes {
            let changes_sub = if let Some(q) = text(&n.settings, "kanban.change-filter") {
                let id = w.own_sub();
                w.hold_query(
                    item,
                    id,
                    Arc::from(q),
                    SubDemand {
                        live: true,
                        window: 0..u32::MAX,
                        fields: Arc::from([]),
                        keys_only: true,
                    },
                );
                id
            } else {
                sub
            };
            ui::changes::follow(w, &entry, move |w| {
                let keys = w.sub_keys(changes_sub);
                let records: Vec<u64> = keys
                    .iter()
                    .map(|k| w.sub_record(changes_sub, *k).unwrap_or(*k))
                    .collect();
                Some(Arc::new(RecordSet::from_query_order(records)))
            });
        }
        let e = entry.clone();
        let mut saved = first_record;
        w.effect(move |w| {
            let spec = w.get(e.spec);
            let size = w.item_size(item);
            if !(size[0] > 0.0 && size[1] > 0.0) {
                return;
            }
            let mut now = record_of(pid, &spec, size);
            now.right_edge_outside = saved.as_ref().is_some_and(|old| old.right_edge_outside);
            if saved.as_ref() == Some(&now) {
                return;
            }
            if let Some(adder) = &adder {
                adder.record(vec![SceneOp::SetArea(Box::new(now.clone()))]);
            }
            saved = Some(now);
        });
    });
    let spec_signal = entry.spec;
    crate::media::areas::remember(w, item, &n.settings, spec_signal);
    crate::saving::watch(
        w,
        item,
        pid,
        &n.settings,
        Rc::new(move |w: &mut World, _| {
            let mut out = w
                .peek(spec_signal)
                .map(|s| settings_of(&s))
                .unwrap_or_default();
            out.extend(crate::media::areas::settings(w, item));
            out
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> Spec {
        let mut s = Spec::new(Outline::Drawn(
            vec![[-0.5, -0.5], [0.5, -0.5], [0.0, 0.5]].into(),
        ));
        s.name = Arc::from("Inbox");
        s.reach = Reach::Shape(40.0);
        s.depth = Some(300.0);
        s.pull = Some(Pull {
            repel: true,
            newtonian: true,
            strength: 1200.0,
        });
        s.target = Some([25.0, -10.0]);
        s.sort = Some(Sorting {
            vertical: true,
            reversed: true,
            strength: 250.0,
        });
        s.scale = 1.5;
        s.immunity = Immunity::Containment;
        s.filter = Arc::from("{\"source\":\"record\"}");
        s.changes.enter = ui::changes::Crossing {
            quantity: "-=1".into(),
            assert: vec!["next".into()],
            retract: vec!["todo".into()],
            assign: vec!["ana".into(), "bob".into()],
            unassign: Vec::new(),
        };
        s.changes.leave = ui::changes::Crossing {
            quantity: String::new(),
            retract: vec!["next".into()],
            ..Default::default()
        };
        s.changes_on = false;
        s.creation = ui::creation::Defaults {
            origin: Arc::from("personal"),
            assertions: vec![Arc::from("{\"concept\":\"todo\"}")],
            everywhere: true,
        };
        s.background = Some([51, 170, 255, 89]);
        s.hole = true;
        s.graph = Some(GraphLayout {
            centre_pull: 2.5,
            ..GraphLayout::default()
        });
        s
    }

    /// What an Area saves reads back as the same Area: its record with a box of the same size,
    /// and its settings.
    #[test]
    fn an_area_is_saved_and_read_back_whole() {
        let (spec, size, pid) = (full(), [400.0, 200.0], Pid::generate());
        let record = record_of(pid, &spec, size);
        assert_eq!(
            record.shape,
            lince_scene::Shape::Polygon(
                vec![[-200.0, -100.0], [200.0, -100.0], [0.0, 100.0]].into()
            ),
            "in units from the centre"
        );
        let settings = settings_of(&spec);
        assert!(is_drawn(&settings));
        assert_eq!(
            from_saved("Area of influence", size, Some(&record), &settings),
            spec
        );
        let plain = Spec::new(Outline::Circle);
        let settings = settings_of(&plain);
        assert_eq!(settings.len(), 2);
        assert_eq!(
            from_saved(
                "",
                [100.0, 100.0],
                Some(&record_of(pid, &plain, [100.0, 100.0])),
                &settings
            ),
            plain
        );
    }

    /// A saved value out of range does not lose the Area: it keeps its shape and name.
    #[test]
    fn a_saved_area_with_a_value_out_of_range_takes_the_defaults() {
        let (spec, pid) = (full(), Pid::generate());
        let mut settings = settings_of(&spec);
        for (k, v) in &mut settings {
            if &**k == SCALE {
                *v = Value::Float(500.0);
            }
        }
        let read = from_saved(
            "x",
            [400.0, 200.0],
            Some(&record_of(pid, &spec, [400.0, 200.0])),
            &settings,
        );
        assert_eq!(
            (read.name.as_ref(), read.scale, read.pull),
            ("Inbox", 1.0, None)
        );
        assert_eq!(read.outline, spec.outline);
    }

    /// What the physics thread gets: the shape in units of the box, the force with its target,
    /// sorting, the multiplier, the depth (the smaller side when not set) and the matches.
    #[test]
    fn an_areas_definition_carries_its_shape_force_and_matches() {
        let mut spec = full();
        let set = Arc::new(RecordSet::from_query_order([7u64, 9]));
        let d = def(&spec, [400.0, 200.0], Some(set.clone()));
        assert_eq!(d.rect, [0.0, 0.0, 400.0, 200.0]);
        assert_eq!(
            d.sort,
            Some(Sort {
                axis: Axis::Vertical,
                reversed: true,
                strength: 250.0
            })
        );
        assert_eq!(d.immunity, Immunity::Containment);
        let drawn = d.drawn.expect("drawn");
        assert_eq!(
            drawn.shape,
            lince_wire::dynamics::Shape::Polygon(
                vec![[-200.0, -100.0], [200.0, -100.0], [0.0, 100.0]].into()
            )
        );
        assert_eq!(
            drawn.reach,
            lince_wire::dynamics::Reach::Shape { radius: 40.0 }
        );
        assert_eq!(
            drawn.forces,
            vec![Force {
                kind: ForceKind::Repel,
                law: ForceLaw::Newtonian,
                strength: 1200.0,
                target: Some([25.0, -10.0])
            }]
        );
        assert_eq!((drawn.scale, drawn.depth, drawn.active), (1.5, 300.0, true));
        assert_eq!(drawn.selector, Some(set));
        let mut area = lince_wire::dynamics::AreaSpec::rect([1_000.0, 500.0], [400.0, 200.0]);
        area.exclude_right_edge = true;
        drawn.apply(&mut area, 2.0);
        assert_eq!(
            area.shape,
            lince_wire::dynamics::Shape::Polygon(
                vec![[-400.0, -200.0], [400.0, -200.0], [0.0, 200.0]].into()
            )
        );
        assert_eq!(area.forces[0].target, Some([50.0, -20.0]));
        assert!(!area.exclude_right_edge && area.active);
        spec.depth = None;
        spec.enabled = false;
        let d = def(&spec, [400.0, 200.0], None).drawn.expect("drawn");
        assert_eq!((d.depth, d.active, d.selector), (200.0, false, None));
    }
}
