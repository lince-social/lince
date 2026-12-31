use crate::kit;
use crate::protein;
use crate::relation::{
    self, Colour, Colours, Comparison, Condition, Direction, Mode, Operator, Rule, Side, Target,
    Unit,
};
use crate::runs::{RecordsRun, RelationRows};
use lince_content::bus::{MutationId, RecordId, Reply};
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, Sizing, Visual, rgba};
use lince_content::template::InstanceTint;
use lince_content::tint::{AreaTints, Tints};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::dropdown::{DropdownDef, dropdown};
use lince_controls::look;
use rustc_hash::FxHashMap;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub const SIZE: [f32; 2] = [460.0, 478.0];

pub const EDIT_RULES: &str = "edit-relation-rules";
pub const RULES_APPLIED: &str = "relation-rules-applied";

#[derive(Clone, Debug, PartialEq)]
pub struct RulesApplied {
    pub owner: ItemId,
    pub rules: Arc<str>,
}

pub const HEADING: &str = "Relation color rules";
pub const CONFIGURE: &str = "Configure color rules";
pub const CONFIGURE_PROTEIN: &str = "Configure Protein";
pub const AREA_SETTINGS: &str = "Area settings…";
pub const APPLY: &str = "Apply color rules";
pub const DISCARD: &str = "Discard changes";
pub const ALWAYS: &str = "This rule always matches.";
pub const NO_AREA: &str =
    "Choose \"Configure color rules\" on a relation Area to edit its rules here.";
pub const NO_QUERY: &str = "Colors need the Area's Protein as a Record query.";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RulesDef {
    pub owner: Option<ItemId>,
}

const TOKEN_RGBA: [[u8; 4]; 19] = [
    [248, 250, 252, 255],
    [18, 18, 20, 255],
    [55, 48, 163, 255],
    [161, 98, 7, 255],
    [185, 28, 28, 255],
    [248, 250, 252, 255],
    [210, 214, 222, 255],
    [198, 204, 214, 255],
    [248, 250, 252, 255],
    [55, 48, 163, 255],
    [18, 18, 20, 255],
    [173, 196, 205, 255],
    [14, 100, 86, 255],
    [98, 70, 154, 255],
    [155, 94, 18, 255],
    [90, 107, 113, 255],
    [0, 105, 120, 255],
    [0, 105, 120, 31],
    [100, 100, 112, 255],
];

pub fn literal(c: Colour) -> u32 {
    let [r, g, b, a] = match c {
        Colour::Token(t) => TOKEN_RGBA
            .get(t as usize)
            .copied()
            .unwrap_or([0, 0, 0, 255]),
        Colour::Specific(c) => c,
    };
    rgba(r, g, b, a)
}

pub struct RuleState {
    scope: ScopeId,
    show_link_names: Cell<bool>,
    saved: RefCell<Vec<Rule>>,
    draft: RefCell<Vec<Rule>>,
    open: Signal<bool>,
    list: Signal<u32>,
    shapes: RefCell<Vec<Signal<u32>>>,
    check: Signal<u32>,
    refused: Signal<bool>,
    notice: Signal<Arc<str>>,
    run: Signal<Option<MutationId>>,
    seen: RefCell<Option<Reply>>,
    refocus: RefCell<Option<Key>>,
    orphan: Cell<bool>,
}

type Key = (usize, usize, &'static str);

impl RuleState {
    pub fn rules_json(&self) -> String {
        relation::to_json(&self.saved.borrow())
    }

    fn shape(&self, w: &mut World, i: usize) -> Signal<u32> {
        let mut shapes = self.shapes.borrow_mut();
        while shapes.len() <= i {
            shapes.push(kit::kept(w, self.scope, 0));
        }
        shapes[i]
    }
}

#[derive(Default)]
pub struct RelationStore {
    areas: RefCell<FxHashMap<ItemId, Rc<RuleState>>>,
    windows: RefCell<FxHashMap<ItemId, Option<ItemId>>>,
}

fn bump(w: &mut World, s: Signal<u32>) {
    let v = w.peek(s).unwrap_or(0);
    w.set(s, v.wrapping_add(1));
}

impl RelationStore {
    pub fn state(&self, w: &mut World, area: ItemId) -> Rc<RuleState> {
        if let Some(st) = self.areas.borrow().get(&area) {
            return st.clone();
        }
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let st = w.within(scope, |w| {
            Rc::new(RuleState {
                scope,
                show_link_names: Cell::new(true),
                saved: RefCell::default(),
                draft: RefCell::default(),
                open: w.signal(false),
                list: w.signal(0),
                shapes: RefCell::default(),
                check: w.signal(0),
                refused: w.signal(false),
                notice: w.signal(Arc::from("")),
                run: w.signal(None),
                seen: RefCell::new(None),
                refocus: RefCell::new(None),
                orphan: Cell::new(false),
            })
        });
        let s = st.clone();
        w.within(scope, |w| follow(w, area, s));
        self.areas.borrow_mut().insert(area, st.clone());
        st
    }

    pub fn link_names(&self, w: &mut World, area: ItemId, show: bool) {
        let st = self.state(w, area);
        if st.show_link_names.replace(show) != show {
            colour(w, &st, area, None);
        }
    }

    pub fn restore(&self, w: &mut World, area: ItemId, rules: &str) {
        let st = self.state(w, area);
        *st.saved.borrow_mut() = relation::from_json(rules).unwrap_or_default();
        bump(w, st.list);
        colour(w, &st, area, None);
    }

    pub fn refresh(&self, w: &mut World, area: ItemId, query: &str) {
        if let Some(st) = self.areas.borrow().get(&area).cloned() {
            colour(w, &st, area, Some(query));
        }
    }

    pub fn saved(&self, area: ItemId) -> Option<String> {
        let st = self.areas.borrow().get(&area).cloned()?;
        let any = !st.saved.borrow().is_empty();
        any.then(|| st.rules_json())
    }

    pub fn owner(&self, window: ItemId) -> Option<ItemId> {
        self.windows.borrow().get(&window).copied().flatten()
    }

    pub fn settings(&self, item: ItemId) -> Option<RulesDef> {
        self.windows
            .borrow()
            .get(&item)
            .map(|owner| RulesDef { owner: *owner })
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        let window = self.windows.borrow_mut().remove(&item);
        if let Some(Some(owner)) = window {
            let last = !self.windows.borrow().values().any(|o| *o == Some(owner));
            let orphan = self
                .areas
                .borrow()
                .get(&owner)
                .is_some_and(|st| st.orphan.get());
            if last && orphan {
                self.drop_state(w, owner);
            }
        }
        if self.areas.borrow().contains_key(&item) {
            if self.windows.borrow().values().any(|o| *o == Some(item)) {
                if let Some(st) = self.areas.borrow().get(&item).cloned() {
                    st.orphan.set(true);
                    end_run(w, &st);
                }
            } else {
                self.drop_state(w, item);
            }
        }
    }

    fn drop_state(&self, w: &mut World, area: ItemId) {
        if let Some(st) = self.areas.borrow_mut().remove(&area) {
            end_run(w, &st);
            if w.rt.scope_alive(st.scope) {
                w.dispose(st.scope);
            }
        }
    }
}

fn end_run(w: &mut World, st: &RuleState) {
    if let Some(id) = w.peek(st.run).flatten() {
        w.forget_run(id);
        w.set(st.run, None);
    }
    *st.seen.borrow_mut() = None;
}

pub fn colour_query(query: &Value, rules: &[Rule]) -> Option<Value> {
    let mut q = query.clone();
    let o = q.as_object_mut()?;
    if o.get("source")
        .and_then(Value::as_str)
        .is_some_and(|s| s != "record")
        || o.get("aggregate").is_some_and(|value| !value.is_null())
    {
        return None;
    }
    o.remove("arrange");
    let include = o.entry("include").or_insert_with(|| json!({}));
    if !include.is_object() {
        *include = json!({});
    }
    if include.get("links").is_none_or(Value::is_null) {
        include["links"] = json!({ "kinds": ["*"], "direction": "both", "depth": 1 });
    }
    if !rules.iter().any(|r| r.enabled) {
        if let Some(options) = include.as_object_mut() {
            options
                .retain(|key, _| matches!(key.as_str(), "links" | "trail_root" | "record_after"));
        }
        o.insert("fields".into(), json!(["uid", "links"]));
        return Some(q);
    }
    include["relation_context"] = json!({ "families": relation::families(rules) });
    let mut fields: Vec<Value> = o
        .get("fields")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for f in ["uid", "links", "quantity", "unit", "relation_context"] {
        if !fields.iter().any(|v| v.as_str() == Some(f)) {
            fields.push(json!(f));
        }
    }
    o.insert("fields".into(), Value::Array(fields));
    Some(q)
}

fn colour(w: &mut World, st: &RuleState, area: ItemId, bound: Option<&str>) {
    end_run(w, st);
    let rules = st.saved.borrow().clone();
    let any = rules.iter().any(|r| r.enabled);
    if !any && !st.show_link_names.get() {
        w.set(st.notice, Arc::from(""));
        return Tints::set(w, area, AreaTints::default());
    }
    let source = match bound {
        Some(query) => serde_json::from_str(query).ok(),
        None => protein::owner_query(w, area).map(|(_, q, _)| q),
    };
    let Some(query) = source.and_then(|q| colour_query(&q, &rules)) else {
        w.set(st.notice, Arc::from(if any { NO_QUERY } else { "" }));
        return Tints::set(w, area, AreaTints::default());
    };
    w.set(st.notice, Arc::from(""));
    let id = w.run(
        Some(area),
        None,
        &RecordsRun::Relation {
            query: query.to_string().into(),
        }
        .spec(),
    );
    w.set(st.run, Some(id));
}

fn follow(w: &mut World, area: ItemId, st: Rc<RuleState>) {
    w.effect(move |w| {
        let Some(id) = w.get(st.run) else { return };
        let Some(state) = w.run_state(id) else { return };
        w.untrack(|w| match &state {
            RunState::Running(p) | RunState::Stopping(p) => {
                let Some(reply) = &p.partial else { return };
                if st.seen.borrow().as_ref() == Some(reply) {
                    return;
                }
                *st.seen.borrow_mut() = Some(reply.clone());
                if let Some(rows) = reply.get::<RelationRows>() {
                    let mut tints = tints(&st.saved.borrow(), &rows);
                    if !st.show_link_names.get() {
                        tints.names.clear();
                    }
                    Tints::set(w, area, tints);
                }
            }
            RunState::Failed(why) => {
                w.set(st.run, None);
                w.set(st.notice, why.clone());
                Tints::set(w, area, AreaTints::default());
            }
            RunState::Done(_) | RunState::Stopped(_) => w.set(st.run, None),
        });
    });
}

pub fn tints(rules: &[Rule], rows: &RelationRows) -> AreaTints {
    let mut out = AreaTints::default();
    let ids: FxHashMap<&str, RecordId> = rows.ids.iter().map(|(uid, id)| (&**uid, *id)).collect();
    let null = Value::Null;
    if rules.iter().any(|r| r.enabled && r.target == Target::Card) {
        for row in rows.rows.iter() {
            let Some(id) = row["uid"].as_str().and_then(|uid| ids.get(uid)) else {
                continue;
            };
            let c = relation::evaluate(rules, Target::Card, row, &null, &null, &null);
            if c.background.is_some() || c.text.is_some() || c.border.is_some() {
                out.cards.insert(
                    *id,
                    InstanceTint {
                        background: c.background.map(literal),
                        text: c.text.map(literal),
                        border: c.border.map(literal),
                    },
                );
            }
        }
    }
    let mut named: rustc_hash::FxHashSet<&str> = Default::default();
    for row in rows.rows.iter() {
        for link in row["links"].as_array().into_iter().flatten() {
            let (Some(uid), Some(from), Some(to), Some(kind)) = (
                link["uid"].as_str(),
                link["from"].as_str(),
                link["to"].as_str(),
                link["kind"].as_str(),
            ) else {
                continue;
            };
            let (Some(a), Some(b)) = (ids.get(from), ids.get(to)) else {
                continue;
            };
            if from == to || kind.is_empty() || !named.insert(uid) {
                continue;
            }
            match out.names.get_mut(&(*a, *b)) {
                Some(name) => {
                    if !name.split(", ").any(|k| k == kind) {
                        *name = format!("{name}, {kind}").into();
                    }
                }
                None => {
                    out.names.insert((*a, *b), Arc::from(kind));
                }
            }
        }
    }
    if !rules.iter().any(|r| r.enabled && r.target == Target::Link) {
        return out;
    }
    let by_uid: FxHashMap<&str, &Value> = rows
        .rows
        .iter()
        .filter_map(|row| Some((row["uid"].as_str()?, row)))
        .collect();
    let assertions: FxHashMap<&str, &Value> = rows
        .rows
        .iter()
        .flat_map(|row| {
            row["relation_context"]["assertions"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .filter_map(|a| Some((a["uid"].as_str()?, a)))
        .collect();
    for row in rows.rows.iter() {
        for link in row["links"].as_array().into_iter().flatten() {
            let (Some(uid), Some(from), Some(to)) = (
                link["uid"].as_str(),
                link["from"].as_str(),
                link["to"].as_str(),
            ) else {
                continue;
            };
            let (Some(a), Some(b)) = (ids.get(from), ids.get(to)) else {
                continue;
            };
            if from == to || out.links.contains_key(&(*a, *b)) {
                continue;
            }
            let (source, destination) = (
                by_uid.get(from).copied().unwrap_or(&null),
                by_uid.get(to).copied().unwrap_or(&null),
            );
            let assertion = assertions.get(uid).copied().unwrap_or(&null);
            if let Some(c) =
                relation::evaluate(rules, Target::Link, &null, source, destination, assertion).link
            {
                out.links.insert((*a, *b), literal(c));
                out.links.entry((*b, *a)).or_insert(literal(c));
            }
        }
    }
    out
}

struct Cx {
    st: Rc<RuleState>,
    rule: usize,
    controls: RefCell<FxHashMap<Key, NodeIdx>>,
}

impl Cx {
    fn note(&self, cond: usize, name: &'static str, n: NodeIdx) {
        self.controls
            .borrow_mut()
            .insert((self.rule, cond, name), n);
    }
}

fn changed(w: &mut World, st: &RuleState) {
    if w.peek(st.refused) == Some(true) {
        w.set(st.refused, false);
    }
    bump(w, st.check);
}

fn edit(w: &mut World, st: &RuleState, i: usize, focus: Option<Key>, f: impl FnOnce(&mut Rule)) {
    {
        let mut draft = st.draft.borrow_mut();
        let Some(rule) = draft.get_mut(i) else { return };
        f(rule);
    }
    *st.refocus.borrow_mut() = focus;
    let shape = st.shape(w, i);
    bump(w, shape);
    changed(w, st);
}

fn edit_list(w: &mut World, st: &RuleState, f: impl FnOnce(&mut Vec<Rule>)) {
    f(&mut st.draft.borrow_mut());
    bump(w, st.list);
    changed(w, st);
}

fn status(w: &mut World, st: &RuleState) -> Arc<str> {
    let _ = w.get(st.check);
    if w.get(st.refused) {
        return relation::REFUSED.into();
    }
    if relation::valid(&st.draft.borrow()) {
        relation::READY.into()
    } else {
        relation::INCOMPLETE.into()
    }
}

fn apply(w: &mut World, st: &RuleState, owner: ItemId) {
    if !relation::valid(&st.draft.borrow()) {
        return w.set(st.refused, true);
    }
    let rules = std::mem::take(&mut *st.draft.borrow_mut());
    *st.saved.borrow_mut() = rules;
    w.set(st.open, false);
    bump(w, st.list);
    colour(w, st, owner, None);
    let (name, root) = (w.rt.event_name(RULES_APPLIED), w.rt.root());
    w.emit(
        root,
        name,
        Rc::new(RulesApplied {
            owner,
            rules: st.rules_json().into(),
        }),
    );
}

fn caption(w: &mut World, parent: NodeIdx, s: &str) -> NodeIdx {
    kit::label(w, parent, kit::SMALL, kit::SAND_INK, s)
}

fn boxed(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        look::column_layout().gap(8.0).pad(10.),
        Visual {
            fill: kit::CODE_FILL,
            radius: look::RADIUS,
            ..Visual::NONE
        },
    )
}

fn button_row(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.0))
            .gaps(8.0, 6.0)
            .align(
                lince_content::style::Align::Start,
                lince_content::style::Align::Centre,
            ),
        Visual::NONE,
    )
}

pub fn section(w: &mut World, parent: NodeIdx, store: &Rc<RelationStore>, owner: ItemId) {
    let st = store.state(w, owner);
    let col = kit::column(w, parent, 6.0);
    w.semantics(
        col,
        Semantics {
            role: Role::Group,
            name: Some(HEADING.into()),
            ..Default::default()
        },
    );
    let heading = look::label(w, col, look::BODY, look::MUTED, HEADING);
    kit::tip(w, heading, relation::ORDER_NOTE);
    let s = st.clone();
    kit::value_label(
        w,
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        12.0,
        kit::WARN,
        "colors",
        move |w| w.get(s.notice),
    );
    let body = kit::column(w, col, 6.0);
    w.effect(move |w| {
        let (open, _) = (w.get(st.open), w.get(st.list));
        w.untrack(|w| {
            if open {
                editor(w, body, &st, owner)
            } else {
                closed(w, body, &st)
            }
        });
    });
}

fn closed(w: &mut World, parent: NodeIdx, st: &Rc<RuleState>) {
    let lines: Vec<String> = st
        .saved
        .borrow()
        .iter()
        .map(|r| {
            format!(
                "{} · {} · {}",
                r.name,
                if r.target == Target::Card {
                    "Card"
                } else {
                    "Link"
                },
                if r.enabled { "on" } else { "off" }
            )
        })
        .collect();
    for line in lines {
        kit::label(w, parent, kit::SMALL, kit::INK, &line);
    }
    let s = st.clone();
    let b = kit::boxed_button(w, parent, CONFIGURE, move |w| start_editing(w, &s));
    look::flat_button(w, b, look::TINT);
}

fn start_editing(w: &mut World, st: &RuleState) {
    if w.peek(st.open) == Some(true) {
        return;
    }
    *st.draft.borrow_mut() = st.saved.borrow().clone();
    w.set(st.refused, false);
    w.set(st.open, true);
    bump(w, st.list);
    bump(w, st.check);
}

fn editor(w: &mut World, parent: NodeIdx, st: &Rc<RuleState>, owner: ItemId) {
    let adds = button_row(w, parent);
    for (name, target) in [
        ("Add card rule", Target::Card),
        ("Add link rule", Target::Link),
    ] {
        let s = st.clone();
        let add = kit::boxed_button(w, adds, name, move |w| {
            if s.draft.borrow().len() < relation::RULES_MAX {
                edit_list(w, &s, |rules| {
                    rules.push(if target == Target::Card {
                        Rule::card()
                    } else {
                        Rule::link()
                    })
                });
            }
        });
        look::flat_button(w, add, look::TINT);
    }
    let count = st.draft.borrow().len();
    for i in 0..count {
        let holder = boxed(w, parent);
        let (s, shape) = (st.clone(), st.shape(w, i));
        w.effect(move |w| {
            let _ = w.get(shape);
            w.untrack(|w| {
                let cx = Cx {
                    st: s.clone(),
                    rule: i,
                    controls: RefCell::default(),
                };
                rule_rows(w, holder, &cx);
                let wanted = *s.refocus.borrow();
                if let Some(n) = wanted
                    .filter(|k| k.0 == i)
                    .and_then(|k| cx.controls.borrow().get(&k).copied())
                {
                    *s.refocus.borrow_mut() = None;
                    w.set_focus(Some(n));
                }
            });
        });
    }
    let s = st.clone();
    kit::status(w, parent, move |w| status(w, &s));
    let actions = button_row(w, parent);
    let s = st.clone();
    kit::boxed_button(w, actions, APPLY, move |w| apply(w, &s, owner));
    let s = st.clone();
    kit::boxed_button(w, actions, DISCARD, move |w| {
        s.draft.borrow_mut().clear();
        w.set(s.refused, false);
        w.set(s.open, false);
        bump(w, s.list);
    });
}

fn press(
    w: &mut World,
    parent: NodeIdx,
    cx: &Cx,
    cond: usize,
    name: &'static str,
    label: &str,
    f: impl Fn(&mut Rule) + 'static,
) -> NodeIdx {
    let (st, i) = (cx.st.clone(), cx.rule);
    let n = kit::boxed_button(w, parent, label, move |w| {
        edit(w, &st, i, Some((i, cond, name)), &f)
    });
    cx.note(cond, name, n);
    n
}

fn choose(
    w: &mut World,
    parent: NodeIdx,
    cx: &Cx,
    cond: usize,
    name: &'static str,
    options: &[&str],
    selected: usize,
    f: impl Fn(&mut Rule, usize) + 'static,
) -> NodeIdx {
    let labels: Vec<Arc<str>> = options.iter().map(|o| Arc::from(*o)).collect();
    let (st, i) = (cx.st.clone(), cx.rule);
    let placeholder = options.get(selected).copied().unwrap_or_default();
    let toggle = dropdown(
        w,
        parent,
        DropdownDef { name, placeholder },
        move |_| labels.clone(),
        move |_| Some(selected),
        move |w, k| edit(w, &st, i, Some((i, cond, name)), |rule| f(rule, k)),
    );
    kit::tip(w, toggle, name);
    cx.note(cond, name, toggle);
    toggle
}

fn typed(
    w: &mut World,
    parent: NodeIdx,
    cx: &Cx,
    name: &'static str,
    value: &str,
    f: impl Fn(&mut Rule, &str) + 'static,
) -> NodeIdx {
    let col = kit::column(w, parent, 8.0);
    caption(w, col, name);
    let field = w.field(
        col,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .pad(6.0)
            .min_h(30.0),
        kit::editor_visual(),
        kit::text(kit::LEAD, kit::SAND_INK),
        lince_content::world::FieldBinding::Local,
        false,
    );
    w.semantics(
        field,
        Semantics {
            role: Role::TextInput,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    if let Some(fs) = w.fields.get_mut(&field) {
        fs.field.max_chars = relation::TEXT_MAX;
    }
    if !value.is_empty() {
        w.set_field_text(field, value);
    }
    let previous = RefCell::new(value.to_string());
    let (st, i) = (cx.st.clone(), cx.rule);
    w.effect(move |w| {
        let Some((text, _)) = w.field_value(field) else {
            return;
        };
        if *text == **previous.borrow() {
            return;
        }
        *previous.borrow_mut() = text.to_string();
        w.untrack(|w| {
            if let Some(rule) = st.draft.borrow_mut().get_mut(i) {
                f(rule, &text);
            }
            changed(w, &st);
        });
    });
    field
}

fn rule_rows(w: &mut World, parent: NodeIdx, cx: &Cx) {
    let i = cx.rule;
    let Some(rule) = cx.st.draft.borrow().get(i).cloned() else {
        return;
    };
    let target = rule.target;
    kit::label(
        w,
        parent,
        kit::LEAD,
        kit::SAND_INK,
        &format!(
            "{} · {}",
            i + 1,
            if target == Target::Card {
                "Card"
            } else {
                "Link"
            }
        ),
    );
    typed(w, parent, cx, "Rule name", &rule.name, |r, text| {
        r.name = text.to_string()
    });
    let actions = button_row(w, parent);
    const TOP: usize = usize::MAX;
    press(
        w,
        actions,
        cx,
        TOP,
        "Enabled",
        if rule.enabled { "Enabled" } else { "Disabled" },
        |r| r.enabled = !r.enabled,
    );
    for (name, by) in [("Move up", -1isize), ("Move down", 1)] {
        let st = cx.st.clone();
        kit::boxed_button(w, actions, name, move |w| {
            let to = i as isize + by;
            if to >= 0 && (to as usize) < st.draft.borrow().len() {
                edit_list(w, &st, |rules| rules.swap(i, to as usize));
            }
        });
    }
    let st = cx.st.clone();
    kit::boxed_button(w, actions, "Delete rule", move |w| {
        edit_list(w, &st, |rules| {
            if i < rules.len() {
                rules.remove(i);
            }
        })
    });
    press(
        w,
        parent,
        cx,
        TOP,
        "Match all conditions",
        if rule.mode == Mode::All {
            "Match all conditions"
        } else {
            "Match any condition"
        },
        |r| {
            r.mode = if r.mode == Mode::All {
                Mode::Any
            } else {
                Mode::All
            }
        },
    );
    if rule.conditions.is_empty() {
        kit::label(w, parent, kit::SMALL, kit::SAND_INK, ALWAYS);
    }
    for (c, condition) in rule.conditions.iter().enumerate() {
        let group = boxed(w, parent);
        condition_rows(w, group, cx, c, target, condition);
    }
    press(
        w,
        parent,
        cx,
        TOP,
        "Add condition",
        "Add condition",
        move |r| {
            if r.conditions.len() < relation::CONDITIONS_MAX {
                r.conditions.push(Condition::new(target));
            }
        },
    );
    match target {
        Target::Card => {
            colour_rows(
                w,
                parent,
                cx,
                "Card background",
                rule.colours.background,
                |c| &mut c.background,
            );
            colour_rows(w, parent, cx, "Card text", rule.colours.text, |c| {
                &mut c.text
            });
            colour_rows(w, parent, cx, "Card border", rule.colours.border, |c| {
                &mut c.border
            });
        }
        Target::Link => colour_rows(w, parent, cx, "Link and label", rule.colours.link, |c| {
            &mut c.link
        }),
    }
}

fn reset(kind: usize, record: Side, target: Target) -> Condition {
    match kind {
        0 => Condition::Quantity {
            record,
            comparison: Comparison::default(),
            unit: Unit::Any,
        },
        1 => Condition::Assertion {
            record,
            predicate: "*".into(),
            family: false,
            direction: Direction::Either,
            present: true,
            quantity: None,
            unit: Unit::Any,
        },
        _ if target == Target::Link => Condition::Link {
            predicate: "*".into(),
            family: false,
            quantity: None,
            unit: Unit::Any,
        },
        _ => Condition::new(target),
    }
}

fn comparison_mut(c: &mut Condition) -> Option<&mut Comparison> {
    match c {
        Condition::Quantity { comparison, .. } => Some(comparison),
        Condition::Assertion { quantity, .. } | Condition::Link { quantity, .. } => {
            quantity.as_mut()
        }
    }
}

fn unit_mut(c: &mut Condition) -> &mut Unit {
    match c {
        Condition::Quantity { unit, .. }
        | Condition::Assertion { unit, .. }
        | Condition::Link { unit, .. } => unit,
    }
}

fn condition_rows(
    w: &mut World,
    parent: NodeIdx,
    cx: &Cx,
    c: usize,
    target: Target,
    condition: &Condition,
) {
    let (kind, side, predicate, family, comparison, unit) = match condition {
        Condition::Quantity {
            record,
            comparison,
            unit,
        } => (0, Some(*record), None, false, Some(comparison), unit),
        Condition::Assertion {
            record,
            predicate,
            family,
            quantity,
            unit,
            ..
        } => (
            1,
            Some(*record),
            Some(predicate),
            *family,
            quantity.as_ref(),
            unit,
        ),
        Condition::Link {
            predicate,
            family,
            quantity,
            unit,
        } => (2, None, Some(predicate), *family, quantity.as_ref(), unit),
    };
    let kinds: &[&str] = if target == Target::Link {
        &[
            "Record quantity",
            "Record assertion or link",
            "This link's assertion",
        ]
    } else {
        &["Record quantity", "Record assertion or link"]
    };
    let start = side.unwrap_or(if target == Target::Card {
        Side::Record
    } else {
        Side::Source
    });
    choose(w, parent, cx, c, "Condition", kinds, kind, move |r, k| {
        if let Some(slot) = r.conditions.get_mut(c) {
            *slot = reset(k, start, target);
        }
    });
    if let (Target::Link, Some(side)) = (target, side) {
        choose(
            w,
            parent,
            cx,
            c,
            "Endpoint",
            &["Source Record", "Destination Record"],
            usize::from(side == Side::Destination),
            move |r, k| {
                if let Some(
                    Condition::Quantity { record, .. } | Condition::Assertion { record, .. },
                ) = r.conditions.get_mut(c)
                {
                    *record = if k == 0 {
                        Side::Source
                    } else {
                        Side::Destination
                    };
                }
            },
        );
    }
    if let Some(predicate) = predicate {
        typed(
            w,
            parent,
            cx,
            "Concept name or UID (* matches any)",
            predicate,
            move |r, text| {
                if let Some(
                    Condition::Assertion { predicate, .. } | Condition::Link { predicate, .. },
                ) = r.conditions.get_mut(c)
                {
                    *predicate = text.to_string();
                }
            },
        );
        press(
            w,
            parent,
            cx,
            c,
            "Exact concept",
            if family {
                "Concept family and counts-as"
            } else {
                "Exact concept"
            },
            move |r| {
                if let Some(Condition::Assertion { family, .. } | Condition::Link { family, .. }) =
                    r.conditions.get_mut(c)
                {
                    *family = !*family;
                }
            },
        );
    }
    if let Condition::Assertion {
        direction, present, ..
    } = condition
    {
        let at = match direction {
            Direction::Outgoing => 0,
            Direction::Incoming => 1,
            Direction::Either => 2,
        };
        choose(
            w,
            parent,
            cx,
            c,
            "Assertion direction",
            &["Outgoing", "Incoming", "Either direction"],
            at,
            move |r, k| {
                if let Some(Condition::Assertion { direction, .. }) = r.conditions.get_mut(c) {
                    *direction =
                        [Direction::Outgoing, Direction::Incoming, Direction::Either][k.min(2)];
                }
            },
        );
        press(
            w,
            parent,
            cx,
            c,
            "Has a matching assertion",
            if *present {
                "Has a matching assertion"
            } else {
                "Has no matching assertion"
            },
            move |r| {
                if let Some(Condition::Assertion { present, .. }) = r.conditions.get_mut(c) {
                    *present = !*present;
                }
            },
        );
    }
    if kind != 0 {
        press(
            w,
            parent,
            cx,
            c,
            "Quantity comparison: on",
            if comparison.is_some() {
                "Quantity comparison: on"
            } else {
                "Quantity comparison: off"
            },
            move |r| {
                if let Some(
                    Condition::Assertion { quantity, .. } | Condition::Link { quantity, .. },
                ) = r.conditions.get_mut(c)
                {
                    *quantity = if quantity.is_some() {
                        None
                    } else {
                        Some(Comparison::default())
                    };
                }
            },
        );
    }
    if let Some(comparison) = comparison {
        let labels: Vec<&str> = Operator::ALL.iter().map(|o| o.label()).collect();
        let at = Operator::ALL
            .iter()
            .position(|o| *o == comparison.operator)
            .unwrap_or(0);
        choose(
            w,
            parent,
            cx,
            c,
            "Quantity comparison",
            &labels,
            at,
            move |r, k| {
                if let Some(comparison) = r.conditions.get_mut(c).and_then(comparison_mut) {
                    comparison.operator = Operator::ALL[k.min(Operator::ALL.len() - 1)];
                }
            },
        );
        let between = comparison.operator == Operator::Between;
        typed(
            w,
            parent,
            cx,
            if between { "From" } else { "Quantity" },
            &comparison.value,
            move |r, text| {
                if let Some(comparison) = r.conditions.get_mut(c).and_then(comparison_mut) {
                    comparison.value = text.to_string();
                }
            },
        );
        if between {
            typed(w, parent, cx, "To", &comparison.upper, move |r, text| {
                if let Some(comparison) = r.conditions.get_mut(c).and_then(comparison_mut) {
                    comparison.upper = text.to_string();
                }
            });
            press(
                w,
                parent,
                cx,
                c,
                "Include lower endpoint",
                if comparison.include_lower {
                    "Include lower endpoint"
                } else {
                    "Exclude lower endpoint"
                },
                move |r| {
                    if let Some(comparison) = r.conditions.get_mut(c).and_then(comparison_mut) {
                        comparison.include_lower = !comparison.include_lower;
                    }
                },
            );
            press(
                w,
                parent,
                cx,
                c,
                "Include upper endpoint",
                if comparison.include_upper {
                    "Include upper endpoint"
                } else {
                    "Exclude upper endpoint"
                },
                move |r| {
                    if let Some(comparison) = r.conditions.get_mut(c).and_then(comparison_mut) {
                        comparison.include_upper = !comparison.include_upper;
                    }
                },
            );
        }
    }
    let at = match unit {
        Unit::Any => 0,
        Unit::Unitless => 1,
        Unit::Exact(_) => 2,
    };
    choose(
        w,
        parent,
        cx,
        c,
        "Unit filter",
        &["Any unit", "Unitless only", "Specific unit"],
        at,
        move |r, k| {
            if let Some(condition) = r.conditions.get_mut(c) {
                let unit = unit_mut(condition);
                *unit = match k {
                    0 => Unit::Any,
                    1 => Unit::Unitless,
                    _ if matches!(unit, Unit::Exact(_)) => unit.clone(),
                    _ => Unit::Exact(String::new()),
                };
            }
        },
    );
    if let Unit::Exact(name) = unit {
        typed(
            w,
            parent,
            cx,
            "Unit name or UID (no conversion)",
            name,
            move |r, text| {
                if let Some(condition) = r.conditions.get_mut(c) {
                    *unit_mut(condition) = Unit::Exact(text.to_string());
                }
            },
        );
    }
    press(
        w,
        parent,
        cx,
        c,
        "Remove condition",
        "Remove condition",
        move |r| {
            if c < r.conditions.len() {
                r.conditions.remove(c);
            }
        },
    );
}

fn colour_rows(
    w: &mut World,
    parent: NodeIdx,
    cx: &Cx,
    name: &'static str,
    colour: Option<Colour>,
    slot: fn(&mut Colours) -> &mut Option<Colour>,
) {
    caption(w, parent, name);
    let mut options = vec!["Unchanged", "Specific color"];
    options.extend(relation::TOKENS);
    let at = match colour {
        None => 0,
        Some(Colour::Specific(_)) => 1,
        Some(Colour::Token(t)) => 2 + t as usize,
    };
    choose(
        w,
        parent,
        cx,
        usize::MAX,
        name,
        &options,
        at,
        move |r, k| {
            *slot(&mut r.colours) = match k {
                0 => None,
                1 => Some(relation::SPECIFIC_START),
                k => Some(Colour::Token((k - 2).min(relation::TOKENS.len() - 1) as u8)),
            };
        },
    );
    if let Some(Colour::Specific(start)) = colour {
        let value = w.signal(start);
        lince_controls::colour::colour_picker(w, parent, name, value, true);
        let (st, i) = (cx.st.clone(), cx.rule);
        let mut shown = start;
        w.effect(move |w| {
            let c = w.get(value);
            if c == shown {
                return;
            }
            shown = c;
            w.untrack(|w| {
                if let Some(rule) = st.draft.borrow_mut().get_mut(i) {
                    *slot(&mut rule.colours) = Some(Colour::Specific(c));
                }
                changed(w, &st);
            });
        });
    }
}

pub fn window(def: RulesDef, store: Rc<RelationStore>) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        store.windows.borrow_mut().insert(item, def.owner);
        let frame = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(12.0)
                .gap(8.0)
                .clip(),
            Visual {
                radius: look::RADIUS,
                ..look::floating_visual()
            },
        );
        w.semantics(
            frame,
            Semantics {
                role: Role::Group,
                name: Some("Relation appearance".into()),
                ..Default::default()
            },
        );
        let header = kit::row(w, frame, 12.0);
        let title = w.label(
            header,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            kit::text(look::TITLE, look::INK),
            "Appearance",
        );
        w.semantics(
            title,
            Semantics {
                role: Role::Label,
                name: Some("Relation appearance".into()),
                ..Default::default()
            },
        );
        w.rows.handlers.entry(title).or_default().drag = true;
        let close = lince_controls::icon::icon_button_sized(
            w,
            header,
            lince_controls::icon::Icon::Close,
            "Remove this Castle from the workspace",
            14.,
            7.,
            move |w| w.remove(&[item]),
        );
        look::flat_button(w, close, 0);
        let tabs = look::wrap_row(w, frame);
        let body = w.node(
            frame,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .gap(8.0)
                .scroll_y(),
            Visual::NONE,
        );
        match def.owner.filter(|o| w.items.contains_key(o)) {
            Some(owner) => {
                let config = store.state(w, owner);
                if config.saved.borrow().is_empty() {
                    start_editing(w, &config);
                }
                let tab = w.signal(0);
                for (index, title) in ["Presentation", "Colors", "Columns"]
                    .into_iter()
                    .enumerate()
                {
                    let b = look::button(w, tabs, title, move |w| w.set(tab, index));
                    look::flat_choice(w, b, move |w| w.get(tab) == index);
                }
                let store = store.clone();
                w.effect(move |w| {
                    let selected = w.get(tab);
                    w.untrack(|w| match selected {
                        1 => section(w, body, &store, owner),
                        0 => {
                            if let Some(controls) =
                                w.ext::<lince_component_hosts::ProteinControls>()
                            {
                                (controls.0)(w, body, owner);
                            }
                        }
                        _ => {
                            crate::columns::add_button(w, body, owner);
                        }
                    });
                });
            }
            None => {
                kit::label(w, body, kit::SMALL, kit::MUTED, NO_AREA);
            }
        }
    })
}

pub fn area_controls(w: &mut World, parent: NodeIdx, area: ItemId, arrows: bool) {
    let row = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row().gap(12.0),
        Visual::NONE,
    );
    kit::boxed_button(w, row, CONFIGURE_PROTEIN, move |w| {
        let (name, scope) = (w.rt.event_name(protein::EDIT_QUERY), w.rt.root());
        w.emit(scope, name, Rc::new(area));
    });
    if arrows {
        kit::boxed_button(w, row, CONFIGURE, move |w| {
            let (name, scope) = (w.rt.event_name(EDIT_RULES), w.rt.root());
            w.emit(scope, name, Rc::new(area));
        });
    }
    crate::columns::add_button(w, row, area);
    kit::boxed_button(w, row, AREA_SETTINGS, move |w| {
        let (name, scope) = (w.rt.event_name(EDIT_RULES), w.rt.root());
        w.emit(scope, name, Rc::new(area));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(rows: Value) -> RelationRows {
        let rows: Vec<Value> = rows.as_array().cloned().unwrap_or_default();
        let ids = rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| Some((Arc::from(r["uid"].as_str()?), i as u64 + 1)))
            .collect();
        RelationRows {
            rows: Arc::new(rows),
            ids: Arc::new(ids),
        }
    }

    #[test]
    fn names_alone_keep_the_trail_without_fetching_colour_rule_inputs() {
        let query = json!({
            "source": "record",
            "fields": ["head", "quantity", "body"],
            "where": [{"kind_eq": "rule"}],
            "limit": 100,
            "include": {
                "trail_root": "alpha", "record_after": "beta", "facts": {"limit": 50},
                "links": {"kinds": ["supplies"], "direction": "in", "depth": 1}
            }
        });
        let mut disabled = Rule::card();
        disabled.enabled = false;
        for rules in [&[][..], &[disabled][..]] {
            let light = colour_query(&query, rules).unwrap();
            assert_eq!(light["fields"], json!(["uid", "links"]));
            for k in ["where", "limit"] {
                assert_eq!(light[k], query[k]);
            }
            for k in ["trail_root", "record_after", "links"] {
                assert_eq!(light["include"][k], query["include"][k]);
            }
            assert_eq!(light["include"].as_object().unwrap().len(), 3);
        }
        let data = rows(json!([
            { "uid": "a" },
            { "uid": "b", "links": [{ "uid": "l1", "from": "a", "to": "b", "kind": "supplies" }] }
        ]));
        let names = tints(&[], &data);
        assert_eq!(&*names.names[&(1, 2)], "supplies");
        assert!(names.cards.is_empty() && names.links.is_empty());
    }

    #[test]
    fn the_colour_query_adds_what_the_rules_read() {
        let mut family = Rule::link();
        family.conditions = vec![Condition::Link {
            predicate: " supplies ".into(),
            family: true,
            quantity: None,
            unit: Unit::Any,
        }];
        let q = colour_query(
            &json!({ "source": "record", "fields": ["head"], "arrange": { "x": 1 }, "limit": 100 }),
            &[family],
        )
        .expect("a Record query");
        assert_eq!(
            q["fields"],
            json!([
                "head",
                "uid",
                "links",
                "quantity",
                "unit",
                "relation_context"
            ])
        );
        assert_eq!(
            q["include"]["relation_context"]["families"],
            json!(["supplies"])
        );
        assert_eq!(q["include"]["links"]["direction"], json!("both"));
        assert!(q.get("arrange").is_none() && q["limit"] == json!(100));
        assert!(
            colour_query(&json!({ "source": "assertion" }), &[]).is_none(),
            "only Record queries"
        );
        assert!(
            colour_query(&json!("kind_eq: task"), &[]).is_none(),
            "a query that is not a Protein"
        );
    }

    #[test]
    fn cards_and_links_take_the_first_matching_colours() {
        let data = rows(json!([
            { "uid": "a", "quantity": "12", "links": [{ "uid": "l1", "from": "a", "to": "b", "kind": "supplies" }], "relation_context": { "assertions": [{ "uid": "l1", "from": "a", "to": "b", "predicate": "supplies" }] } },
            { "uid": "b", "quantity": "3", "links": [{ "uid": "l1", "from": "a", "to": "b", "kind": "supplies" }, { "uid": "l2", "from": "b", "to": "gone", "kind": "x" }], "relation_context": { "assertions": [] } },
        ]));
        let mut card = Rule::card();
        card.conditions = vec![Condition::Quantity {
            record: Side::Record,
            comparison: Comparison {
                operator: Operator::AtLeast,
                value: "10".into(),
                ..Comparison::default()
            },
            unit: Unit::Any,
        }];
        card.colours = Colours {
            background: Some(Colour::Specific([255, 0, 0, 255])),
            border: Some(Colour::Token(4)),
            ..Colours::default()
        };
        let tints = tints(&[card, Rule::link()], &data);
        assert_eq!(tints.cards.len(), 1, "only the Record that matches");
        let a = tints.cards[&1];
        assert_eq!(
            (a.background, a.text, a.border),
            (
                Some(rgba(255, 0, 0, 255)),
                None,
                Some(rgba(185, 28, 28, 255))
            )
        );
        let accent = literal(Colour::Token(2));
        assert_eq!(tints.links.len(), 2);
        assert_eq!(
            (tints.links[&(1, 2)], tints.links[&(2, 1)]),
            (accent, accent)
        );
        assert_eq!(tints.names.len(), 1);
        assert_eq!(&*tints.names[&(1, 2)], "supplies");
    }

    #[test]
    fn rules_that_are_off_colour_nothing() {
        let data = rows(
            json!([{ "uid": "a", "quantity": "1", "links": [], "relation_context": { "assertions": [] } }]),
        );
        let mut off = Rule::card();
        off.enabled = false;
        assert_eq!(tints(&[off], &data), AreaTints::default());
    }
}
