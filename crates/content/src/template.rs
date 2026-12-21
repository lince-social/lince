//! Templates (`02b` §4.1 "Templates", `05e` §7 and §9, `04` change 12).
//!
//! A definition — a card's rows, its data slots, its events — is compiled once and instanced
//! many times. The tuned design builds real rows (no flyweights: Live cards are bounded by
//! screen area): instancing copies interned style ids row by row, binds each data slot with a
//! function-pointer binding (no closure, no allocation per binding), and shares the template's
//! static labels, whose words are shaped once for every card.
//!
//! What a template computes beyond its Record's fields — values of its own, texts computed from
//! them, what its clicks and listeners do, parts it builds itself — is its [`TemplateLogic`],
//! one per template. A built-in written in Rust and a user composition (`05e` §9: "a template,
//! exactly like a built-in card's") are instanced the same way and pay the same: an instance
//! holds rows, function-pointer bindings and listeners, and its locals, never closures of its
//! own (C-116).

use crate::bus::{FieldId, RecordId, Value};
use crate::reactive::{EventMsg, EventName, RtExt, ScopeId, Signal, SignalId};
use crate::rows::{
    Action, Handlers, NIL, NodeIdx, NodeKind, Role, Semantics, TextData, TextSource,
};
use crate::style::{LayoutStyle, LayoutStyleId, TextStyle, TextStyleId, Visual, VisualId};
use crate::world::{FieldBinding, World};
use lince_wire::{CursorShape, ItemId};
use std::rc::Rc;
use std::sync::Arc;

/// What a data slot writes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SlotProp {
    /// The field's value as the node's text.
    Text,
    /// A colour rule on an integer field: `done` when the value is 0, else `open` (`05e` §7:
    /// "row 7's colour ← rule on quantity").
    DoneColour { done: VisualId, open: VisualId },
    /// Text the template's logic computes ([`TemplateLogic::text`] with this number), from the
    /// instance's locals or anything else it reads; it re-runs when what it read changes.
    Computed(u16),
}

/// A data-dependent part of a template.
#[derive(Clone, Debug, PartialEq)]
pub struct TplSlot {
    pub node: u16,
    /// The Record's field it reads (none for a computed text).
    pub field: FieldId,
    pub prop: SlotProp,
    /// Shown when the Record has no value for the field: a local value of the item, not of the
    /// Record (`05y` §6 "Missing fields: show and fill locally").
    pub fallback: Option<Arc<str>>,
}

/// What a click on a template row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// A registered action ([`World::register_action`]); the instance id is its argument.
    Action(u32),
    /// The template's logic ([`TemplateLogic::click`] with this number).
    Logic(u16),
}

/// One row of a template, in pre-order.
#[derive(Clone, Debug)]
pub struct TplNode {
    /// Index of the parent row; `u16::MAX` for the template's root.
    pub parent: u16,
    pub kind: NodeKind,
    pub l: LayoutStyleId,
    pub v: VisualId,
    pub text: Option<TextStyleId>,
    /// Fixed text of a label.
    pub static_text: Option<Arc<str>>,
    /// The row has its own chunk (an editable field, a repaint boundary).
    pub owner: bool,
    /// An editable field on a Record field.
    pub edit: Option<(FieldId, TextStyle, bool)>,
    pub click: Option<Click>,
    pub semantics: Option<Semantics>,
}

/// What a template computes beyond its rows and its Record's fields, shared by every instance
/// (one per template). Every method has a default that does nothing, so a template uses only
/// what it needs.
pub trait TemplateLogic {
    /// The locals of a new instance in item `item`: signals the logic makes in the current
    /// scope (they go with the instance's rows) or keeps for the item, under its kept scope
    /// ([`World::kept_scope`]: they outlive the rows, as view state does). Read with
    /// [`World::local`].
    fn locals(&self, _w: &mut World, _item: ItemId) -> Option<Rc<[SignalId]>> {
        None
    }

    /// Computed text `k` of instance `inst` ([`SlotProp::Computed`]); tracked, so it runs again
    /// when what it read changes.
    fn text(&self, _w: &mut World, _inst: u32, _k: u16) -> Arc<str> {
        Arc::from("")
    }

    /// A click on a row of instance `inst` that names `k` ([`Click::Logic`]).
    fn click(&self, _w: &mut World, _inst: u32, _k: u16) {}

    /// Instance `inst`'s listener `k` heard `msg` ([`TemplateDef::listen`]).
    fn event(&self, _w: &mut World, _inst: u32, _k: u16, _msg: &EventMsg) {}

    /// Builds part `k` of instance `inst` under `node` ([`TemplateDef::part`]): what a row list
    /// cannot say, such as a card shown by a query of its own or another component.
    fn build(&self, _w: &mut World, _inst: u32, _k: u16, _node: NodeIdx) {}
}

/// A compiled template.
#[derive(Clone)]
pub struct Template {
    pub name: Arc<str>,
    pub nodes: Box<[TplNode]>,
    pub slots: Box<[TplSlot]>,
    /// The listeners every instance registers in its scope: the event, the logic's handler.
    pub listens: Box<[(EventName, u16)]>,
    /// Rows whose content the logic builds: (row, part).
    pub parts: Box<[(u16, u16)]>,
    pub logic: Option<Rc<dyn TemplateLogic>>,
    /// Instances read a Record (Record slots or fields), so each holds one in a signal.
    pub record: bool,
}

impl std::fmt::Debug for Template {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Template")
            .field("name", &self.name)
            .field("nodes", &self.nodes.len())
            .field("slots", &self.slots.len())
            .field("logic", &self.logic.is_some())
            .finish_non_exhaustive()
    }
}

/// One instance: the Record it shows (a signal, so a recycled instance can be rebound), its rows
/// and its locals.
#[derive(Clone, Debug)]
pub struct Instance {
    pub tpl: u32,
    /// Only for a template that reads a Record ([`Template::record`]).
    pub record: Option<Signal<RecordId>>,
    pub root: NodeIdx,
    pub nodes: Box<[NodeIdx]>,
    /// What [`TemplateLogic::locals`] gave it.
    pub locals: Option<Rc<[SignalId]>>,
    /// The scope it was built in: events its logic emits start there.
    pub scope: ScopeId,
}

/// Colours of its own for one instance of a template ([`World::tint_instance`]): premultiplied
/// literals; `None` keeps the template's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InstanceTint {
    pub background: Option<u32>,
    pub text: Option<u32>,
    pub border: Option<u32>,
}

/// Builds a template definition.
pub struct TemplateDef<'a> {
    w: &'a mut World,
    name: Arc<str>,
    nodes: Vec<TplNode>,
    slots: Vec<TplSlot>,
    listens: Vec<(EventName, u16)>,
    parts: Vec<(u16, u16)>,
    logic: Option<Rc<dyn TemplateLogic>>,
}

impl World {
    /// Starts a template definition.
    pub fn template(&mut self, name: &str) -> TemplateDef<'_> {
        TemplateDef {
            w: self,
            name: name.into(),
            nodes: Vec::new(),
            slots: Vec::new(),
            listens: Vec::new(),
            parts: Vec::new(),
            logic: None,
        }
    }

    /// Instantiates template `tpl` for `record` under `parent`, in the current scope.
    pub fn instantiate(&mut self, tpl: u32, parent: NodeIdx, record: RecordId) -> u32 {
        let t = self.templates[tpl as usize].clone();
        let item = if parent != NIL {
            self.rows.item[parent as usize]
        } else {
            self.building.unwrap_or(0)
        };
        let id = match self.instance_free.pop() {
            Some(i) => i,
            None => {
                self.instances.push(None);
                (self.instances.len() - 1) as u32
            }
        };
        let rec = t.record.then(|| self.signal(record));
        let locals = match &t.logic {
            Some(l) => l.locals(self, item),
            None => None,
        };
        let mut nodes: Vec<NodeIdx> = Vec::with_capacity(t.nodes.len());
        for tn in t.nodes.iter() {
            let p = if tn.parent == u16::MAX {
                parent
            } else {
                nodes[tn.parent as usize]
            };
            let n = self.node_from_ids(p, tn.kind, tn.l, tn.v, tn.owner);
            if let Some(ts) = tn.text {
                let (text, source) = match &tn.static_text {
                    Some(s) => (s.clone(), TextSource::Static(s.clone())),
                    None => (Arc::from(""), TextSource::Bound),
                };
                self.rows.text.insert(
                    n,
                    TextData {
                        text,
                        style: ts,
                        source,
                        layout: None,
                        version: 0,
                        spans: None,
                        faces: None,
                        mono: None,
                    },
                );
            }
            if let Some(s) = &tn.semantics {
                self.rows.semantics.insert(n, s.clone());
            }
            if let Some(c) = tn.click {
                let action = match c {
                    Click::Action(a) => Action::Id(a, [id, 0]),
                    Click::Logic(k) => Action::Id(self.logic_click_action(), [id, u32::from(k)]),
                };
                self.rows.handlers.insert(
                    n,
                    Handlers {
                        click: Some(action),
                        focusable: true,
                        drag: false,
                        cursor: CursorShape::Pointer,
                        ..Default::default()
                    },
                );
            }
            nodes.push(n);
        }
        for (k, tn) in t.nodes.iter().enumerate() {
            if let Some((field, style, multiline)) = tn.edit {
                let n = nodes[k];
                self.init_field(n, style, FieldBinding::Cell { record, field }, multiline);
            }
        }
        let root = nodes.first().copied().unwrap_or(NIL);
        if root != NIL {
            self.rows.instance.insert(root, id);
        }
        let scope = self.current_scope();
        self.instances[id as usize] = Some(Instance {
            tpl,
            record: rec,
            root,
            nodes: nodes.into_boxed_slice(),
            locals,
            scope,
        });
        for (s, slot) in t.slots.iter().enumerate() {
            let n = self.instance_node(id, slot.node);
            self.bind(bind_slot, [id, s as u32, n, tpl]);
        }
        for &(name, k) in t.listens.iter() {
            self.listen_bind(name, listen_slot, [id, u32::from(k), tpl, 0]);
        }
        if let Some(logic) = &t.logic {
            for &(row, k) in t.parts.iter() {
                let n = self.instance_node(id, row);
                logic.build(self, id, k, n);
            }
        }
        self.on_cleanup_fn(free_instance, id);
        id
    }

    fn instance_node(&self, id: u32, row: u16) -> NodeIdx {
        self.instance(id)
            .and_then(|i| i.nodes.get(row as usize).copied())
            .unwrap_or(NIL)
    }

    /// The action every logic click goes through, registered once.
    fn logic_click_action(&mut self) -> u32 {
        if let Some(a) = self.tpl_click {
            return a;
        }
        let a = self.register_action(Rc::new(|w: &mut World, _n, [id, k]: [u32; 2]| {
            let Some(tpl) = w.instance(id).map(|i| i.tpl) else {
                return;
            };
            if let Some(logic) = w.templates[tpl as usize].logic.clone() {
                logic.click(w, id, k as u16);
            }
        }));
        self.tpl_click = Some(a);
        a
    }

    /// Local `k` of template instance `inst` ([`TemplateLogic::locals`]), as the type its logic
    /// made it with (a read with another type panics, as any mistyped signal does).
    pub fn local<T>(&self, inst: u32, k: u16) -> Option<Signal<T>> {
        self.instance(inst)?
            .locals
            .as_ref()?
            .get(k as usize)
            .map(|&id| Signal::from_id(id))
    }

    /// The item a template instance's rows belong to.
    pub fn instance_item(&self, inst: u32) -> Option<ItemId> {
        let root = self.instance(inst)?.root;
        (root != NIL).then(|| self.rows.item[root as usize])
    }

    /// A row from interned style ids (template instancing copies ids, it does not intern).
    pub(crate) fn node_from_ids(
        &mut self,
        parent: NodeIdx,
        kind: NodeKind,
        l: LayoutStyleId,
        v: VisualId,
        owner: bool,
    ) -> NodeIdx {
        let item = if parent != NIL {
            self.rows.item[parent as usize]
        } else {
            self.building.unwrap_or(0)
        };
        let scope = self.styles.scope_of(item);
        let (l, v) = if scope == 0 {
            (l, v)
        } else {
            (
                self.styles.rescope_layout(l, scope),
                self.styles.rescope_visual(v, scope),
            )
        };
        let n = self.rows.alloc(kind, item, l, v);
        if owner || matches!(kind, NodeKind::Scroll | NodeKind::List) {
            let slot = self.enc.alloc_inner();
            self.rows.inner[n as usize] = slot;
            self.owners.insert(
                n,
                crate::world::Owner {
                    slot,
                    parent_slot: lince_wire::gpu::NONE,
                    ..Default::default()
                },
            );
        }
        if parent != NIL {
            self.rows.append(parent, n);
            self.rows.mark(
                parent,
                crate::rows::dirty::STRUCT | crate::rows::dirty::MEASURE,
            );
        }
        self.own_node(n);
        self.layout_dirty.insert(item);
        self.hit_dirty.insert(item);
        self.sem_dirty.insert(n);
        self.paint_dirty.insert(self.rows.boundary[n as usize]);
        if owner {
            self.paint_dirty.insert(n);
            self.moved_owners.insert(n);
        }
        self.stats.nodes_built += 1;
        n
    }

    /// Gives template instance `id` colours of its own (a relation view's colour rules): every row
    /// of it that draws a fill takes `background`, its root's border `border` (at least 1 px
    /// thick; a thicker border keeps its thickness), every fixed or bound text `text`. A colour
    /// that is `None` is the template's own again. Rows a colour rule of the template itself
    /// paints ([`SlotProp::DoneColour`]) and editable fields keep their own look.
    pub fn tint_instance(&mut self, id: u32, tint: InstanceTint) {
        let Some((tpl, nodes)) = self.instance(id).map(|i| (i.tpl, i.nodes.clone())) else {
            return;
        };
        let t = self.templates[tpl as usize].clone();
        for (k, (tn, &n)) in t.nodes.iter().zip(nodes.iter()).enumerate() {
            if !self.rows.is_live(n)
                || tn.edit.is_some()
                || t.slots
                    .iter()
                    .any(|s| s.node as usize == k && matches!(s.prop, SlotProp::DoneColour { .. }))
            {
                continue;
            }
            let drawn = self.styles.v(tn.v).fill >> 24 != 0;
            let mut v = self.styles.v_src(tn.v);
            if let Some(c) = tint.background.filter(|_| drawn || k == 0) {
                v.fill = c;
            }
            if let Some(c) = tint.border.filter(|_| k == 0) {
                v.border_colour = c;
                v.border = self.styles.v(tn.v).border.max(1.0);
            }
            self.set_visual(n, v);
            if let Some(ts) = tn.text {
                let mut style = self.styles.t_src(ts);
                if let Some(c) = tint.text {
                    style.colour = c;
                }
                let style = self.styles.intern_text(style);
                self.set_text_style(n, style);
            }
        }
    }

    /// Rebinds an instance to another Record (a recycled row): its bindings re-run in the next
    /// turn, and its rows get new binding generations (C12.3).
    pub fn rebind_instance(&mut self, id: u32, record: RecordId) {
        let Some((rec, root)) = self.instance(id).map(|i| (i.record, i.root)) else {
            return;
        };
        if let Some(r) = rec {
            self.set(r, record);
        }
        self.rows.rebind(root);
    }
}

/// An instance's scope went: its slot is free for the next.
fn free_instance(w: &mut World, id: u32) {
    if let Some(slot) = w.instances.get_mut(id as usize) {
        *slot = None;
        w.instance_free.push(id);
    }
}

/// An instance's listener: its template's logic hears the event.
fn listen_slot(w: &mut World, msg: &EventMsg, [id, k, tpl, _]: [u32; 4]) {
    if let Some(logic) = w.templates[tpl as usize].logic.clone() {
        logic.event(w, id, k as u16, msg);
    }
}

/// The binding of one template slot: reads the instance's Record, then the cell, then writes
/// the node; or the logic's text (`02b` §4.1 `Binding`: a function pointer and integers, no
/// allocation).
fn bind_slot(w: &mut World, a: [u32; 4]) {
    let [id, s, n, tpl] = a;
    let t = w.templates[tpl as usize].clone();
    let slot = &t.slots[s as usize];
    if let SlotProp::Computed(k) = slot.prop {
        if let Some(logic) = &t.logic {
            let text = logic.text(w, id, k);
            w.set_text(n, text);
        }
        return;
    }
    let Some(rec) = w.instance(id).and_then(|i| i.record) else {
        return;
    };
    let record = w.get(rec);
    let v = w.cell(record, slot.field);
    match slot.prop {
        SlotProp::Text => {
            let t = match (&v, &slot.fallback) {
                (Value::None, Some(f)) => f.clone(),
                _ => v.display(),
            };
            w.set_text(n, t);
        }
        SlotProp::DoneColour { done, open } => {
            let vis = if v.as_int() == Some(0) { done } else { open };
            if w.rows.vstyle[n as usize] != vis {
                w.rows.vstyle[n as usize] = vis;
                w.paint_dirty.insert(w.rows.boundary[n as usize]);
            }
        }
        SlotProp::Computed(_) => {}
    }
}

impl TemplateDef<'_> {
    fn push(&mut self, parent: Option<u16>, kind: NodeKind, l: LayoutStyle, v: Visual) -> u16 {
        let l = self.w.styles.intern_layout(l);
        let v = self.w.styles.intern_visual(v);
        self.nodes.push(TplNode {
            parent: parent.unwrap_or(u16::MAX),
            kind,
            l,
            v,
            text: None,
            static_text: None,
            owner: false,
            edit: None,
            click: None,
            semantics: None,
        });
        (self.nodes.len() - 1) as u16
    }

    /// A box row.
    pub fn node(&mut self, parent: Option<u16>, l: LayoutStyle, v: Visual) -> u16 {
        self.push(parent, NodeKind::Box, l, v)
    }

    /// A label with fixed text.
    pub fn label(&mut self, parent: u16, l: LayoutStyle, style: TextStyle, text: &str) -> u16 {
        let k = self.push(Some(parent), NodeKind::Text, l, Visual::NONE);
        self.nodes[k as usize].text = Some(self.w.styles.intern_text(style));
        self.nodes[k as usize].static_text = Some(text.into());
        self.nodes[k as usize].semantics = Some(Semantics {
            role: Role::Label,
            ..Default::default()
        });
        k
    }

    /// A label showing a field of the instance's Record.
    pub fn field_text(
        &mut self,
        parent: u16,
        l: LayoutStyle,
        style: TextStyle,
        field: FieldId,
        name: &str,
    ) -> u16 {
        let k = self.push(Some(parent), NodeKind::Text, l, Visual::NONE);
        self.nodes[k as usize].text = Some(self.w.styles.intern_text(style));
        self.nodes[k as usize].semantics = Some(Semantics {
            role: Role::Label,
            name: if name.is_empty() {
                None
            } else {
                Some(name.into())
            },
            ..Default::default()
        });
        self.slots.push(TplSlot {
            node: k,
            field,
            prop: SlotProp::Text,
            fallback: None,
        });
        k
    }

    /// A label showing a field, or `fallback` when the Record has no value for it.
    pub fn field_text_or(
        &mut self,
        parent: u16,
        l: LayoutStyle,
        style: TextStyle,
        field: FieldId,
        name: &str,
        fallback: &str,
    ) -> u16 {
        let k = self.field_text(parent, l, style, field, name);
        if let Some(s) = self.slots.last_mut() {
            s.fallback = Some(fallback.into());
        }
        k
    }

    /// A label whose text the logic computes ([`TemplateLogic::text`] with `k`).
    pub fn computed_text(&mut self, parent: u16, l: LayoutStyle, style: TextStyle, k: u16) -> u16 {
        let row = self.push(Some(parent), NodeKind::Text, l, Visual::NONE);
        self.nodes[row as usize].text = Some(self.w.styles.intern_text(style));
        self.nodes[row as usize].semantics = Some(Semantics {
            role: Role::Label,
            ..Default::default()
        });
        self.slots.push(TplSlot {
            node: row,
            field: 0,
            prop: SlotProp::Computed(k),
            fallback: None,
        });
        row
    }

    /// A box row of any kind (scroll containers for the "scroll" overflow modes).
    pub fn kind_node(
        &mut self,
        parent: Option<u16>,
        kind: NodeKind,
        l: LayoutStyle,
        v: Visual,
    ) -> u16 {
        self.push(parent, kind, l, v)
    }

    /// A box whose colour follows a rule on an integer field.
    pub fn done_box(
        &mut self,
        parent: u16,
        l: LayoutStyle,
        done: Visual,
        open: Visual,
        field: FieldId,
        name: &str,
    ) -> u16 {
        let k = self.push(Some(parent), NodeKind::Box, l, open);
        let done = self.w.styles.intern_visual(done);
        let open = self.w.styles.intern_visual(open);
        self.slots.push(TplSlot {
            node: k,
            field,
            prop: SlotProp::DoneColour { done, open },
            fallback: None,
        });
        self.nodes[k as usize].semantics = Some(Semantics {
            role: Role::CheckBox,
            name: Some(name.into()),
            ..Default::default()
        });
        k
    }

    /// An editable field on a field of the instance's Record.
    #[allow(
        clippy::too_many_arguments,
        reason = "one call describes one template row, like the other builders"
    )]
    pub fn edit(
        &mut self,
        parent: u16,
        l: LayoutStyle,
        v: Visual,
        style: TextStyle,
        field: FieldId,
        multiline: bool,
        name: &str,
    ) -> u16 {
        let k = self.push(Some(parent), NodeKind::Editable, l, v);
        self.nodes[k as usize].owner = true;
        self.nodes[k as usize].edit = Some((field, style, multiline));
        self.nodes[k as usize].semantics = Some(Semantics {
            role: Role::TextInput,
            name: Some(name.into()),
            ..Default::default()
        });
        k
    }

    /// A click on row `k` runs action `action` with the instance id.
    pub fn on_click(&mut self, k: u16, action: u32, name: &str) {
        self.nodes[k as usize].click = Some(Click::Action(action));
        let s = self.nodes[k as usize]
            .semantics
            .get_or_insert_with(Semantics::default);
        s.role = Role::Button;
        s.name = Some(name.into());
    }

    /// A click on row `row` runs the logic's click `k`: a button, named `name` when its name is
    /// fixed.
    pub fn on_logic_click(&mut self, row: u16, k: u16, name: Option<&str>) {
        self.nodes[row as usize].click = Some(Click::Logic(k));
        let s = self.nodes[row as usize]
            .semantics
            .get_or_insert_with(Semantics::default);
        s.role = Role::Button;
        s.name = name.map(Arc::from);
    }

    /// Sets (or, with `None`, removes) what row `row` is to assistive technology.
    pub fn semantics(&mut self, row: u16, s: Option<Semantics>) {
        self.nodes[row as usize].semantics = s;
    }

    /// Every instance listens for `event` in its scope's event boundary (`05e` §10), running the
    /// logic's handler `k`; the listener goes with the instance.
    pub fn listen(&mut self, event: &str, k: u16) {
        let name = self.w.rt.event_name(event);
        self.listens.push((name, k));
    }

    /// An event name, interned: what a logic emits, resolved once at compile time.
    pub fn event_name(&mut self, event: &str) -> EventName {
        self.w.rt.event_name(event)
    }

    /// A row whose content the logic builds when it is instanced ([`TemplateLogic::build`] with
    /// `k`).
    pub fn part(&mut self, parent: Option<u16>, l: LayoutStyle, v: Visual, k: u16) -> u16 {
        let row = self.push(parent, NodeKind::Box, l, v);
        self.parts.push((row, k));
        row
    }

    /// The template's logic: its locals, computed texts, logic clicks, listeners and parts.
    pub fn logic(&mut self, logic: Rc<dyn TemplateLogic>) {
        self.logic = Some(logic);
    }

    /// Compiles the definition; returns the template id.
    pub fn compile(self) -> u32 {
        let record = self
            .slots
            .iter()
            .any(|s| !matches!(s.prop, SlotProp::Computed(_)))
            || self.nodes.iter().any(|n| n.edit.is_some());
        let t = Template {
            name: self.name,
            nodes: self.nodes.into_boxed_slice(),
            slots: self.slots.into_boxed_slice(),
            listens: self.listens.into_boxed_slice(),
            parts: self.parts.into_boxed_slice(),
            logic: self.logic,
            record,
        };
        self.w.templates.push(Rc::new(t));
        (self.w.templates.len() - 1) as u32
    }
}

impl World {
    /// Turns an existing `Editable` row into a field (shared by `field` and templates).
    pub(crate) fn init_field(
        &mut self,
        n: NodeIdx,
        style: TextStyle,
        binding: FieldBinding,
        multiline: bool,
    ) {
        let text = match binding {
            FieldBinding::Local => String::new(),
            FieldBinding::Cell { record, field } => match self.store.sessions.get(&(record, field))
            {
                Some(s) => s.text.clone(),
                None => self.store.peek(record, field).display().to_string(),
            },
        };
        self.styles.field_src.insert(n, style);
        let style = self
            .styles
            .resolved_text(self.styles.scope_of(self.rows.item[n as usize]), style);
        let f = crate::text::field::Field::new(&self.text, &text, style, multiline);
        let changed = self.signal(()).id;
        self.fields.insert(
            n,
            crate::world::FieldState {
                field: f,
                binding,
                save_border: None,
                on_submit: None,
                changed,
                history: Default::default(),
                history_held: false,
                before_history: None,
                line_scroll: 0.0,
                rows: None,
            },
        );
        self.init_field_rows(n);
        let h = self.rows.handlers.entry(n).or_default();
        h.focusable = true;
        h.cursor = CursorShape::Text;
        self.rows.semantics.entry(n).or_insert(Semantics {
            role: Role::TextInput,
            ..Default::default()
        });
        if let FieldBinding::Cell { record, field } = binding {
            self.watch_field_save(n, record, field);
            if let Some(s) = self.store.sessions.get_mut(&(record, field)) {
                s.editors += 1;
            }
            self.effect(move |w| {
                let v = w.cell(record, field).display();
                let changed = {
                    let World { fields, text, .. } = &mut *w;
                    match fields.get_mut(&n) {
                        Some(fs) if fs.field.text() != &*v => {
                            fs.field.replace_text(text, &v);
                            true
                        }
                        _ => false,
                    }
                };
                if changed {
                    w.field_changed(n);
                }
            });
            self.on_cleanup(move |w| {
                if let Some(s) = w.store.sessions.get_mut(&(record, field)) {
                    s.editors = s.editors.saturating_sub(1);
                }
            });
        }
    }
}
