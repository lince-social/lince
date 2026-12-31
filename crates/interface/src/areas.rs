use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::bus::SubDemand;
use lince_content::reactive::{RtExt, Signal};
use lince_content::vocab::{GraphLayout, Immunity, ItemId, OrbitForces, RecordSet};
use lince_content::world::World;
use lince_scene::{Area, Content, Pid, SceneOp, Text, Value};
use lince_wire::dynamics::{Axis, Force, ForceKind, ForceLaw, Sort};
use lince_wire::{AreaDef, DrawnArea, TargetAnchor, TargetBinding};
use lince_workspace::areas::{self as ui, Areas, NewArea, Outline, Pull, Reach, Sorting, Spec};

use crate::adding::NewItem;

pub const DRAWN: &str = "area.drawn";
pub const NAME: &str = "area.name";
pub const FORCE: &str = "area.force";
pub const TARGET: &str = "area.target";
pub const SORT: &str = "area.sort";
pub const SCALE: &str = "area.scale";
pub const IMMUNITY: &str = "area.immunity";
const ISOLATE_UI: &str = "area.isolate-ui";
pub const FILTER: &str = "area.filter";
pub const CHANGES_OFF: &str = "area.changes.off";
pub const ENTER: &str = "area.changes.enter";
pub const LEAVE: &str = "area.changes.leave";
pub const ORIGIN: &str = "area.creation.origin";
pub const ASSERTIONS: &str = "area.creation.assertions";
pub const EVERYWHERE: &str = "area.creation.everywhere";
pub const BACKGROUND: &str = "area.background";
pub const HOLE: &str = "area.hole";
pub const GRAPH: &str = "area.graph";
pub const ORBIT: &str = "area.relation-orbit";

pub(crate) fn orbit_setting(cfg: OrbitForces) -> (Text, Value) {
    (
        Text::from(ORBIT),
        Value::List(
            cfg.values()
                .into_iter()
                .map(Value::Float)
                .chain([
                    Value::Float(f64::from(cfg.page_ms)),
                    Value::Bool(cfg.center_selected),
                ])
                .collect::<Vec<_>>()
                .into(),
        ),
    )
}

fn read_orbit(value: &Value) -> Option<OrbitForces> {
    let Value::List(values) = value else {
        return None;
    };
    let mut slots = [0.; 7];
    if values.len() != slots.len() && values.len() != slots.len() + 2 {
        return None;
    }
    for (slot, value) in slots.iter_mut().zip(values.iter()) {
        let Value::Float(n) = value else { return None };
        *slot = *n;
    }
    let mut cfg = OrbitForces::checked(slots)?;
    if let [Value::Float(ms), Value::Bool(center)] = &values[slots.len()..] {
        cfg.page_ms = (*ms as u16).min(OrbitForces::MAX_PAGE_MS);
        cfg.center_selected = *center;
    }
    Some(cfg)
}
pub const MEMBERS: &str = "area.members";
pub const IMMUNE: &str = "area.immune";
pub const FOLLOWS: &str = "area.target.follows";
pub const FOLLOW_OFFSET: &str = "area.target.offset";
pub const FOLLOW_ITEM: &str = "area.target.item";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Refs {
    pub members: Vec<Pid>,
    pub immune: Vec<Pid>,
    pub binding: Option<(SavedAnchor, [f32; 2])>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavedAnchor {
    Cursor,
    Camera,
    Item(Pid),
}

impl Refs {
    pub fn is_empty(&self) -> bool {
        self.members.is_empty() && self.immune.is_empty() && self.binding.is_none()
    }
}

fn pids(settings: &[(Text, Value)], key: &str) -> Vec<Pid> {
    match setting(settings, key) {
        Some(Value::List(l)) => l
            .iter()
            .filter_map(|v| match v {
                Value::Pid(p) => Some(*p),
                _ => None,
            })
            .take(ui::MAX_OBJECTS)
            .collect(),
        _ => Vec::new(),
    }
}

fn offset_of(settings: &[(Text, Value)]) -> [f32; 2] {
    if let Some(Value::List(l)) = setting(settings, FOLLOW_OFFSET)
        && let [x, y] = &l[..]
        && let (Some(x), Some(y)) = (number(x), number(y))
        && [x, y]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= *ui::SIDE.end())
    {
        return [x, y];
    }
    [0.0, 0.0]
}

pub fn saved_refs(settings: &[(Text, Value)]) -> Refs {
    let anchor = match text(settings, FOLLOWS) {
        Some("cursor") => Some(SavedAnchor::Cursor),
        Some("camera") => Some(SavedAnchor::Camera),
        Some("item") => match setting(settings, FOLLOW_ITEM) {
            Some(Value::Pid(p)) => Some(SavedAnchor::Item(*p)),
            _ => None,
        },
        _ => None,
    };
    Refs {
        members: pids(settings, MEMBERS),
        immune: pids(settings, IMMUNE),
        binding: anchor.map(|a| (a, offset_of(settings))),
    }
}

pub fn refs_settings(
    spec: &Spec,
    pending: &Refs,
    pid_of: &dyn Fn(ItemId) -> Option<Pid>,
) -> Vec<(Text, Value)> {
    let mut out = Vec::new();
    for (key, items, waiting) in [
        (MEMBERS, &spec.members, &pending.members),
        (IMMUNE, &spec.immune, &pending.immune),
    ] {
        let mut list: Vec<Value> = items
            .iter()
            .filter_map(|i| pid_of(*i))
            .map(Value::Pid)
            .collect();
        list.extend(waiting.iter().map(|p| Value::Pid(*p)));
        if !list.is_empty() {
            out.push((Text::from(key), Value::List(list.into())));
        }
    }
    let binding = match spec.binding {
        Some(b) => {
            let anchor = match b.anchor {
                ui::Anchor::Cursor => Some(SavedAnchor::Cursor),
                ui::Anchor::Camera => Some(SavedAnchor::Camera),
                ui::Anchor::Item(i) => pid_of(i).map(SavedAnchor::Item),
            };
            anchor.map(|a| (a, b.offset))
        }
        None => pending.binding,
    };
    if let Some((anchor, offset)) = binding {
        let word = match anchor {
            SavedAnchor::Cursor => "cursor",
            SavedAnchor::Camera => "camera",
            SavedAnchor::Item(_) => "item",
        };
        out.push((Text::from(FOLLOWS), Value::Text(Text::from(word))));
        out.push((
            Text::from(FOLLOW_OFFSET),
            Value::List(Arc::from(vec![
                Value::Float(f64::from(offset[0])),
                Value::Float(f64::from(offset[1])),
            ])),
        ));
        if let SavedAnchor::Item(p) = anchor {
            out.push((Text::from(FOLLOW_ITEM), Value::Pid(p)));
        }
    }
    out
}

pub struct Placed {
    by_pid: RefCell<HashMap<Pid, ItemId>>,
    by_item: RefCell<HashMap<ItemId, Pid>>,
    generation: Signal<u32>,
}

impl Placed {
    pub fn item_of(&self, pid: Pid) -> Option<ItemId> {
        self.by_pid.borrow().get(&pid).copied()
    }

    pub fn pid_of(&self, item: ItemId) -> Option<Pid> {
        self.by_item.borrow().get(&item).copied()
    }
}

fn registry(w: &mut World) -> Rc<Placed> {
    if let Some(p) = w.ext::<Placed>() {
        return p;
    }
    let root = w.rt.root();
    let generation = w.within(root, |w| w.signal(0u32));
    let p = Rc::new(Placed {
        by_pid: RefCell::new(HashMap::new()),
        by_item: RefCell::new(HashMap::new()),
        generation,
    });
    w.set_ext(p.clone());
    p
}

pub fn placed(w: &mut World, item: ItemId, pid: Pid) {
    let r = registry(w);
    r.by_pid.borrow_mut().insert(pid, item);
    r.by_item.borrow_mut().insert(item, pid);
    let g = w.peek(r.generation).unwrap_or(0);
    w.set(r.generation, g.wrapping_add(1));
}

fn take_declared(reg: &Placed, list: &mut Vec<Pid>) -> Vec<ItemId> {
    let mut found = Vec::new();
    list.retain(|pid| match reg.item_of(*pid) {
        Some(i) => {
            found.push(i);
            false
        }
        None => true,
    });
    found
}

fn joined(old: &[ItemId], new: &[ItemId]) -> Arc<[ItemId]> {
    let mut all = old.to_vec();
    for i in new {
        if !all.contains(i) {
            all.push(*i);
        }
    }
    all.truncate(ui::MAX_OBJECTS);
    Arc::from(all)
}

fn resolve(w: &mut World, areas: &Areas, item: ItemId, reg: &Placed, pending: &RefCell<Refs>) {
    let (members, immune, binding) = {
        let mut p = pending.borrow_mut();
        let members = take_declared(reg, &mut p.members);
        let immune = take_declared(reg, &mut p.immune);
        let binding = match p.binding {
            Some((SavedAnchor::Cursor, offset)) => Some((ui::Anchor::Cursor, offset)),
            Some((SavedAnchor::Camera, offset)) => Some((ui::Anchor::Camera, offset)),
            Some((SavedAnchor::Item(pid), offset)) => {
                reg.item_of(pid).map(|i| (ui::Anchor::Item(i), offset))
            }
            None => None,
        };
        if binding.is_some() {
            p.binding = None;
        }
        (members, immune, binding)
    };
    if members.is_empty() && immune.is_empty() && binding.is_none() {
        return;
    }
    areas.edit(w, item, |s| {
        s.members = joined(&s.members, &members);
        s.immune = joined(&s.immune, &immune);
        if s.binding.is_none()
            && let Some((anchor, offset)) = binding
        {
            s.binding = Some(ui::Binding { anchor, offset });
        }
    });
}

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

pub fn is_drawn(settings: &[(Text, Value)]) -> bool {
    matches!(setting(settings, DRAWN), Some(Value::Bool(true)))
}

fn plain_relation(settings: &[(Text, Value)]) -> bool {
    !is_drawn(settings) && text(settings, "area.layout") == Some("relation")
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
    for (key, field) in ui::navigation::FIELDS {
        if let Some(value) = text(settings, key) {
            field.write(&mut spec.navigation, value);
        }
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
    spec.isolate_ui = spec.immunity == Immunity::Isolation
        && matches!(setting(settings, ISOLATE_UI), Some(Value::Bool(true)));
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
    if plain_relation(settings) {
        spec.graph = Some(GraphLayout {
            orbit: Some(
                setting(settings, ORBIT)
                    .and_then(read_orbit)
                    .unwrap_or_default(),
            ),
            ..Default::default()
        });
    } else if let Some(Value::List(l)) = setting(settings, GRAPH)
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
            orbit: None,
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

pub fn settings_of(spec: &Spec) -> Vec<(Text, Value)> {
    saved_settings(spec, false)
}

fn saved_settings(spec: &Spec, relation: bool) -> Vec<(Text, Value)> {
    let t = |s: &str| Value::Text(Text::from(s));
    let mut out = Vec::new();
    if !relation || spec.graph.is_some_and(|g| g.orbit.is_none()) {
        out.push((Text::from(DRAWN), Value::Bool(true)));
    }
    out.push((Text::from(NAME), t(&spec.name)));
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
    for (key, field) in ui::navigation::FIELDS {
        let value = field.read(&spec.navigation);
        if !value.is_empty() {
            out.push((Text::from(key), t(&value)));
        }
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
        if spec.immunity == Immunity::Isolation && spec.isolate_ui {
            out.push((Text::from(ISOLATE_UI), Value::Bool(true)));
        }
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
    if let Some(cfg) = spec.graph.and_then(|g| g.orbit) {
        out.push(orbit_setting(cfg));
    } else if let Some(g) = spec.graph {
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
            navigation: Some((spec.name.clone(), spec.navigation.clone())),
            shape,
            reach,
            forces,
            scale: f64::from(spec.scale),
            depth,
            selector,
            active: spec.enabled,
            graph: spec.graph.filter(|g| g.orbit.is_none()),
            binding: spec.binding.map(|b| TargetBinding {
                anchor: match b.anchor {
                    ui::Anchor::Cursor => TargetAnchor::Cursor,
                    ui::Anchor::Camera => TargetAnchor::Camera,
                    ui::Anchor::Item(i) => TargetAnchor::Item(i),
                },
                offset: [f64::from(b.offset[0]), f64::from(b.offset[1])],
            }),
            members: spec.members.clone(),
            immune: spec.immune.clone(),
        })),
    }
}

struct Program;

impl ui::Host for Program {
    fn membership_preview(
        &self,
        w: &mut World,
        areas: &Areas,
        entry: &ui::Entry,
        items: &[ItemId],
    ) -> Arc<str> {
        use lince_content::explain::Influence;
        use lince_laboratory::geist::runtime::membership::Selection;

        let reg = registry(w);
        w.get(reg.generation);
        let spec = w.get(entry.spec);
        let mode = match w.get(entry.preview) {
            ui::PreviewScope::Listed => Selection::Listed,
            ui::PreviewScope::Inside => Selection::Inside,
            ui::PreviewScope::Both => Selection::Both,
            ui::PreviewScope::Either => Selection::Either,
        };
        let selector = w.get(entry.selector);
        let named = w.placed_signal();
        w.track_signal(named);
        let physics = w.area_id(entry.item, 0);
        let mut lines = Vec::new();
        for &id in items {
            let Some(item) = w.items.get(&id) else {
                continue;
            };
            if item.presentational {
                continue;
            }
            let title: String = item
                .title
                .chars()
                .filter(|c| !c.is_control())
                .take(26)
                .collect();
            let title = if title.is_empty() { "Object" } else { &title };
            let Some(pid) = reg.pid_of(id).filter(|p| reg.item_of(*p) == Some(id)) else {
                lines.push(format!("{title} · placement unavailable"));
                continue;
            };
            let explicit = spec.members.contains(&id);
            let matched = selector
                .as_ref()
                .is_some_and(|set| item.record.is_some_and(|r| set.contains(r)));
            let listed = explicit || matched;
            let reports = w.influence(id);
            let line = reports
                .as_ref()
                .and_then(|lines| lines.iter().find(|line| Some(line.area) == physics));
            let inside = physics.is_some_and(|area| areas.inside(id).contains(&area));
            let immune = spec.immune.contains(&id)
                || line.is_some_and(|l| {
                    matches!(l.influence, Influence::Immune { .. } | Influence::Exempt)
                });
            let scope = if immune {
                "immune"
            } else if !spec.enabled {
                "Area off"
            } else if reports.is_none() || physics.is_none() {
                "pending"
            } else if line.is_none() {
                "body unavailable"
            } else if !explicit && !spec.filter.trim().is_empty() && selector.is_none() {
                "filter unavailable"
            } else if mode.matches(listed, inside, immune) {
                "included"
            } else {
                "outside scope"
            };
            let source = if explicit {
                "listed"
            } else if matched {
                "Protein match"
            } else {
                "unlisted"
            };
            let boundary = if line.is_none() {
                "unknown"
            } else if inside {
                "inside"
            } else {
                "outside"
            };
            let influence = match line.map(|l| l.influence) {
                Some(Influence::Active) => "active",
                Some(Influence::OutOfReach) => "out of reach",
                Some(Influence::NoMatch) => "no effect match",
                Some(Influence::Inactive) => "paused",
                Some(Influence::Immune { .. } | Influence::Exempt) => "blocked",
                None => "unresolved",
            };
            lines.push(format!(
                "{title} · {:08x} · {scope} · {source}, {boundary} · influence {influence}",
                pid.0 as u32,
            ));
        }
        if lines.is_empty() {
            return Arc::from("No visible placement to inspect.");
        }
        Arc::from(lines.join("\n"))
    }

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

pub fn install(w: &mut World) -> Rc<Areas> {
    if let Some(a) = w.ext::<Areas>() {
        crate::geist::area::install(w);
        return a;
    }
    let areas = Areas::of(w);
    crate::geist::area::install(w);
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

pub fn forget(w: &mut World, items: &[ItemId]) {
    crate::geist::area::forget(w, items);
    if let Some(a) = w.ext::<Areas>() {
        a.forget(w, items);
    }
    if let Some(r) = w.ext::<Placed>() {
        let mut by_item = r.by_item.borrow_mut();
        let mut by_pid = r.by_pid.borrow_mut();
        for i in items {
            if let Some(pid) = by_item.remove(i)
                && by_pid.get(&pid) == Some(i)
            {
                by_pid.remove(&pid);
            }
        }
    }
}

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
    let reg = registry(w);
    let pending = Rc::new(RefCell::new(saved_refs(&n.settings)));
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
        if spec.graph.is_some_and(|g| g.orbit.is_some()) {
            let signal = entry.spec;
            let layout = w.memo(move |w| w.with(signal, |s| s.graph));
            w.effect(move |w| {
                if let Some(graph) = w.read(layout) {
                    w.arrange(item, lince_content::place::Arrangement::Graph(graph));
                }
            });
        }
        let (a, r, p) = (areas.clone(), reg.clone(), pending.clone());
        w.effect(move |w| {
            if p.borrow().is_empty() {
                return;
            }
            w.get(r.generation);
            w.untrack(|w| resolve(w, &a, item, &r, &p));
        });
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
        let signal = e.spec;
        let drawn = spec.graph.is_some_and(|g| g.orbit.is_some()).then(|| {
            w.memo(move |w| {
                let mut spec = w.get(signal);
                spec.graph = None;
                spec
            })
        });
        w.effect(move |w| {
            let spec = match drawn {
                Some(model) => w.read(model),
                None => w.get(e.spec),
            };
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
            w.set(e.selector, selector.clone());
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
                    if drawn.is_none() {
                        w.set_overlay(item, None, volume);
                    }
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
    let relation = plain_relation(&n.settings);
    crate::media::areas::remember(w, item, &n.settings, spec_signal);
    crate::saving::watch(
        w,
        item,
        pid,
        &n.settings,
        Rc::new(move |w: &mut World, _| {
            let Some(spec) = w.peek(spec_signal) else {
                return crate::media::areas::settings(w, item);
            };
            let mut out = saved_settings(&spec, relation);
            out.extend(refs_settings(&spec, &pending.borrow(), &|i| reg.pid_of(i)));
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

    #[test]
    fn orbit_saves_its_own_forces_and_uses_only_the_card_owners_graph() {
        let item = crate::records::relation_area();
        let p = &item.placement;
        let cards = crate::components::protein_def_of(
            &p.summary.title,
            |name| setting(&item.settings, name),
            1,
            crate::fixtures::CARD,
        )
        .unwrap();
        assert!(cards.orbit && cards.arrows);
        assert!(cards.link_names);
        let hidden = Value::Text(r#"{"link_names":false}"#.into());
        let reopened = crate::components::protein_def_of(
            &p.summary.title,
            |name| match name {
                "area.presentation" => Some(&hidden),
                _ => setting(&item.settings, name),
            },
            1,
            crate::fixtures::CARD,
        )
        .unwrap();
        assert!(!reopened.link_names);
        let read = |settings: &[(Text, Value)]| {
            from_saved(&p.summary.title, p.natural, item.area.as_ref(), settings)
        };
        let mut spec = read(&item.settings);
        let cfg = spec.graph.as_mut().unwrap().orbit.as_mut().unwrap();
        assert_eq!(cfg.values(), [-500., 195., 20., 0.04, 0.08, 100., 0.30]);
        assert_eq!(cfg.page_ms, 625);
        assert!(cfg.center_selected);
        cfg.page_ms = 412;
        cfg.center_selected = false;
        cfg.charge = -400.;
        cfg.cooling_rate = 0.12;
        cfg.wake_reach = 37.;
        let saved = saved_settings(&spec, true);
        assert!(!is_drawn(&saved));
        let mut updated = item.settings.clone();
        updated.retain(|(name, _)| name.as_ref() != ORBIT);
        updated.extend(saved);
        let restored = read(&updated);
        assert_eq!(restored.graph, spec.graph);
        assert!(
            def(&restored, p.natural, None)
                .drawn
                .unwrap()
                .graph
                .is_none()
        );
        let mut defaults = item.settings;
        defaults.retain(|(name, _)| name.as_ref() != ORBIT);
        assert_eq!(
            read(&defaults).graph.unwrap().orbit,
            Some(OrbitForces::default())
        );
    }

    #[test]
    fn the_default_relation_graph_leaves_fiote_sketches_out_of_the_layout() {
        let mut relation = crate::fixtures::scene_batches(&[], 1)
            .into_iter()
            .flat_map(|batch| batch.ops)
            .find_map(|op| match op {
                SceneOp::AddPlacement(item)
                    if text(&item.settings, "area.layout") == Some("relation") =>
                {
                    Some(item)
                }
                _ => None,
            })
            .unwrap();
        let p = &relation.placement;
        let cards = crate::components::protein_def_of(
            &p.summary.title,
            |name| setting(&relation.settings, name),
            1,
            crate::fixtures::CARD,
        )
        .unwrap();
        assert_eq!(cards.view, lince_components::protein::View::Relation);
        let graph = |settings: &[(Text, Value)]| {
            let spec = from_saved(
                &p.summary.title,
                p.natural,
                relation.area.as_ref(),
                settings,
            );
            def(&spec, p.natural, None).drawn.unwrap().graph
        };
        assert!(graph(&relation.settings).is_none());
        let mut spec = from_saved(
            &p.summary.title,
            p.natural,
            relation.area.as_ref(),
            &relation.settings,
        );
        assert!(!is_drawn(&saved_settings(&spec, true)));
        spec.graph = Some(GraphLayout::default());
        assert!(is_drawn(&saved_settings(&spec, true)));
        relation
            .settings
            .push((Text::from(DRAWN), Value::Bool(true)));
        assert_eq!(graph(&relation.settings).unwrap().repulsion, 900.0);
    }

    #[test]
    fn delivery_rechecks_overlapping_outlines_and_disabled_isolation() {
        use lince_content::harness::{StageDouble, headless_content};
        use lince_content::{vocab::Lod, world::ShellEvent};
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1200., 800.]);
        let areas = Areas::of(stage.w());
        let mut spec = Spec::new(Outline::Square);
        spec.immunity = Immunity::Isolation;
        spec.isolate_ui = true;
        for i in 1..=4 {
            let w = stage.w();
            w.add_item(i, "Piece", Rc::new(|_, _, _| {}));
            if i <= 2 {
                areas.insert(w, i, 0, spec.clone());
                w.areas(i, vec![def(&spec, [300., 300.], None)]);
            }
            stage.place(i, [i as f32 * 120., 0.], [100., 100.], Lod::Live);
        }
        stage.attach();
        stage.pump();
        let w = stage.w();
        let (a, b) = (w.area_id(1, 0).unwrap(), w.area_id(2, 0).unwrap());
        let change = |w: &mut World, item, entered: Vec<u32>, left: Vec<u32>| {
            w.shell_event(&ShellEvent::AreaMembership {
                item,
                change: lince_wire::dynamics::AreaChange {
                    tick: 1,
                    row: item,
                    left: left.into(),
                    entered: entered.into(),
                    held: false,
                },
            });
        };
        let event = w.rt.event_name("toggle-square");
        let hits = w.signal(0);
        let from = w.kept_scope(3);
        let to = w.kept_scope(4);
        for scope in [from, to] {
            w.within(scope, |w| {
                w.listen(event, move |w, _| {
                    let n = w.peek(hits).unwrap();
                    w.set(hits, n + 1);
                });
            });
        }
        change(w, 3, vec![a, b], vec![]);
        change(w, 4, vec![a, b], vec![]);
        w.emit_to(from, event, Rc::new(()), Some(4));
        w.flush();
        assert_eq!(w.get(hits), 1);
        w.emit_to(from, event, Rc::new(()), Some(4));
        change(w, 4, vec![], vec![b]);
        w.emit_to(to, event, Rc::new(()), Some(3));
        w.flush();
        assert_eq!(
            w.get(hits),
            1,
            "either direction across either outline is blocked"
        );
        assert!(areas.edit(w, 2, |s| s.enabled = false));
        w.emit_to(from, event, Rc::new(()), Some(4));
        w.flush();
        assert_eq!(w.get(hits), 2);
        assert!(areas.edit(w, 2, |s| s.enabled = true));
        change(w, 3, vec![], vec![b]);
        w.emit_to(to, event, Rc::new(()), Some(3));
        w.flush();
        assert_eq!(w.get(hits), 3);
    }

    #[test]
    fn legacy_isolation_stays_effects_only_until_explicitly_enabled() {
        let mut spec = Spec::new(Outline::Square);
        spec.immunity = Immunity::Isolation;
        let size = [320., 320.];
        let record = record_of(Pid::generate(), &spec, size);
        let settings = settings_of(&spec);
        assert!(!from_saved("Legacy", size, Some(&record), &settings).isolate_ui);
        spec.isolate_ui = true;
        assert!(from_saved("Current", size, Some(&record), &settings_of(&spec)).isolate_ui);
    }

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

    #[test]
    fn what_an_area_names_of_other_elements_is_saved_by_placement() {
        let (a, b, c, waiting) = (
            Pid::generate(),
            Pid::generate(),
            Pid::generate(),
            Pid::generate(),
        );
        let mut spec = Spec::new(Outline::Square);
        spec.members = Arc::from(vec![1, 2]);
        spec.immune = Arc::from(vec![3]);
        spec.binding = Some(ui::Binding {
            anchor: ui::Anchor::Item(2),
            offset: [0.0, -40.0],
        });
        let pid_of = |i: ItemId| match i {
            1 => Some(a),
            2 => Some(b),
            3 => Some(c),
            _ => None,
        };
        let pending = Refs {
            members: vec![waiting],
            ..Refs::default()
        };
        let read = saved_refs(&refs_settings(&spec, &pending, &pid_of));
        assert_eq!(read.members, vec![a, b, waiting]);
        assert_eq!(read.immune, vec![c]);
        assert_eq!(read.binding, Some((SavedAnchor::Item(b), [0.0, -40.0])));
        assert!(
            saved_refs(&settings_of(&spec)).is_empty(),
            "the old settings name no element"
        );
        let mut camera = Spec::new(Outline::Square);
        camera.binding = Some(ui::Binding {
            anchor: ui::Anchor::Camera,
            offset: [5.0, 0.0],
        });
        assert_eq!(
            saved_refs(&refs_settings(&camera, &Refs::default(), &pid_of)).binding,
            Some((SavedAnchor::Camera, [5.0, 0.0]))
        );
        let d = def(&spec, [100.0, 100.0], None).drawn.expect("drawn");
        assert_eq!(&d.members[..], &[1, 2][..]);
        assert_eq!(&d.immune[..], &[3][..]);
        assert_eq!(
            d.binding,
            Some(TargetBinding {
                anchor: TargetAnchor::Item(2),
                offset: [0.0, -40.0],
            })
        );
    }
}
