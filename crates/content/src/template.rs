//! Templates (`02b` §4.1 "Templates", `05e` §7, `04` change 12).
//!
//! A definition — a card's rows, its data slots, its events — is compiled once and instanced
//! many times. The tuned design builds real rows (no flyweights: Live cards are bounded by
//! screen area): instancing copies interned style ids row by row, binds each data slot with a
//! function-pointer binding (no closure, no allocation per binding), and shares the template's
//! static labels, whose words are shaped once for every card.

use crate::bus::{FieldId, RecordId, Value};
use crate::reactive::{RtExt, Signal};
use crate::rows::{Action, Handlers, NodeIdx, NodeKind, Role, Semantics, TextData, TextSource, NIL};
use crate::style::{LayoutStyle, LayoutStyleId, TextStyle, TextStyleId, Visual, VisualId};
use crate::world::{FieldBinding, World};
use lince_wire::CursorShape;
use std::sync::Arc;

/// What a data slot writes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SlotProp {
    /// The field's value as the node's text.
    Text,
    /// A colour rule on an integer field: `done` when the value is 0, else `open` (`05e` §7:
    /// "row 7's colour ← rule on quantity").
    DoneColour { done: VisualId, open: VisualId },
}

/// A data-dependent part of a template.
#[derive(Clone, Debug, PartialEq)]
pub struct TplSlot {
    pub node: u16,
    pub field: FieldId,
    pub prop: SlotProp,
    /// Shown when the Record has no value for the field: a local value of the item, not of the
    /// Record (`05y` §6 "Missing fields: show and fill locally").
    pub fallback: Option<Arc<str>>,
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
    /// Click → action id; the instance id is the argument.
    pub click: Option<u32>,
    pub semantics: Option<Semantics>,
}

/// A compiled template.
#[derive(Clone, Debug)]
pub struct Template {
    pub name: Arc<str>,
    pub nodes: Box<[TplNode]>,
    pub slots: Box<[TplSlot]>,
}

/// One instance: the Record it shows (a signal, so a recycled instance can be rebound) and its
/// rows.
#[derive(Clone, Debug)]
pub struct Instance {
    pub tpl: u32,
    pub record: Signal<RecordId>,
    pub root: NodeIdx,
    pub nodes: Box<[NodeIdx]>,
}

/// Builds a template definition.
pub struct TemplateDef<'a> {
    w: &'a mut World,
    name: Arc<str>,
    nodes: Vec<TplNode>,
    slots: Vec<TplSlot>,
}

impl World {
    /// Starts a template definition.
    pub fn template(&mut self, name: &str) -> TemplateDef<'_> {
        TemplateDef { w: self, name: name.into(), nodes: Vec::new(), slots: Vec::new() }
    }

    /// Instantiates template `tpl` for `record` under `parent`, in the current scope.
    pub fn instantiate(&mut self, tpl: u32, parent: NodeIdx, record: RecordId) -> u32 {
        let t = self.templates[tpl as usize].clone();
        let rec = self.signal(record);
        let id = match self.instance_free.pop() {
            Some(i) => i,
            None => {
                self.instances.push(None);
                (self.instances.len() - 1) as u32
            }
        };
        let mut nodes: Vec<NodeIdx> = Vec::with_capacity(t.nodes.len());
        for tn in t.nodes.iter() {
            let p = if tn.parent == u16::MAX { parent } else { nodes[tn.parent as usize] };
            let n = self.node_from_ids(p, tn.kind, tn.l, tn.v, tn.owner);
            if let Some(ts) = tn.text {
                let (text, source) = match &tn.static_text {
                    Some(s) => (s.clone(), TextSource::Static(s.clone())),
                    None => (Arc::from(""), TextSource::Bound),
                };
                self.rows.text.insert(n, TextData { text, style: ts, source, layout: None, version: 0, spans: None, faces: None, mono: None });
            }
            if let Some(s) = &tn.semantics {
                self.rows.semantics.insert(n, s.clone());
            }
            if let Some(a) = tn.click {
                self.rows.handlers.insert(n, Handlers { click: Some(Action::Id(a, [id, 0])), focusable: true, drag: false, cursor: CursorShape::Pointer, ..Default::default() });
            }
            nodes.push(n);
        }
        // Editable fields on the instance's Record.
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
        self.instances[id as usize] = Some(Instance { tpl, record: rec, root, nodes: nodes.clone().into_boxed_slice() });
        for (s, slot) in t.slots.iter().enumerate() {
            let _ = &slot.fallback;
            let n = nodes[slot.node as usize];
            self.bind(bind_slot, [id, s as u32, n, tpl]);
        }
        let _ = Value::None;
        self.on_cleanup(move |w| {
            if let Some(slot) = w.instances.get_mut(id as usize) {
                *slot = None;
                w.instance_free.push(id);
            }
        });
        id
    }

    /// A row from interned style ids (template instancing copies ids, it does not intern).
    pub(crate) fn node_from_ids(&mut self, parent: NodeIdx, kind: NodeKind, l: LayoutStyleId, v: VisualId, owner: bool) -> NodeIdx {
        let item = if parent != NIL { self.rows.item[parent as usize] } else { self.building.unwrap_or(0) };
        let n = self.rows.alloc(kind, item, l, v);
        if owner || matches!(kind, NodeKind::Scroll | NodeKind::List) {
            let slot = self.enc.alloc_inner();
            self.rows.inner[n as usize] = slot;
            self.owners.insert(n, crate::world::Owner { slot, parent_slot: lince_wire::gpu::NONE, ..Default::default() });
        }
        if parent != NIL {
            self.rows.append(parent, n);
            self.rows.mark(parent, crate::rows::dirty::STRUCT | crate::rows::dirty::MEASURE);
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

    /// Rebinds an instance to another Record (a recycled row): its bindings re-run in the next
    /// turn, and its rows get new binding generations (C12.3).
    pub fn rebind_instance(&mut self, id: u32, record: RecordId) {
        let Some(inst) = self.instance(id).cloned() else {
            return;
        };
        self.set(inst.record, record);
        self.rows.rebind(inst.root);
    }
}

/// The binding of one template slot: reads the instance's Record, then the cell, then writes
/// the node (`02b` §4.1 `Binding`: a function pointer and integers, no allocation).
fn bind_slot(w: &mut World, a: [u32; 4]) {
    let [id, s, n, tpl] = a;
    let Some(rec) = w.instance(id).map(|i| i.record) else {
        return;
    };
    let record = w.get(rec);
    let slot = w.templates[tpl as usize].slots[s as usize].clone();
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
    }
}

impl TemplateDef<'_> {
    fn push(&mut self, parent: Option<u16>, kind: NodeKind, l: LayoutStyle, v: Visual) -> u16 {
        let l = self.w.styles.intern_layout(l);
        let v = self.w.styles.intern_visual(v);
        self.nodes.push(TplNode { parent: parent.unwrap_or(u16::MAX), kind, l, v, text: None, static_text: None, owner: false, edit: None, click: None, semantics: None });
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
        self.nodes[k as usize].semantics = Some(Semantics { role: Role::Label, ..Default::default() });
        k
    }

    /// A label showing a field of the instance's Record.
    pub fn field_text(&mut self, parent: u16, l: LayoutStyle, style: TextStyle, field: FieldId, name: &str) -> u16 {
        let k = self.push(Some(parent), NodeKind::Text, l, Visual::NONE);
        self.nodes[k as usize].text = Some(self.w.styles.intern_text(style));
        self.nodes[k as usize].semantics = Some(Semantics { role: Role::Label, name: if name.is_empty() { None } else { Some(name.into()) }, ..Default::default() });
        self.slots.push(TplSlot { node: k, field, prop: SlotProp::Text, fallback: None });
        k
    }

    /// A label showing a field, or `fallback` when the Record has no value for it.
    pub fn field_text_or(&mut self, parent: u16, l: LayoutStyle, style: TextStyle, field: FieldId, name: &str, fallback: &str) -> u16 {
        let k = self.field_text(parent, l, style, field, name);
        if let Some(s) = self.slots.last_mut() {
            s.fallback = Some(fallback.into());
        }
        k
    }

    /// A box row of any kind (scroll containers for the "scroll" overflow modes).
    pub fn kind_node(&mut self, parent: Option<u16>, kind: NodeKind, l: LayoutStyle, v: Visual) -> u16 {
        self.push(parent, kind, l, v)
    }

    /// A box whose colour follows a rule on an integer field.
    pub fn done_box(&mut self, parent: u16, l: LayoutStyle, done: Visual, open: Visual, field: FieldId, name: &str) -> u16 {
        let k = self.push(Some(parent), NodeKind::Box, l, open);
        let done = self.w.styles.intern_visual(done);
        let open = self.w.styles.intern_visual(open);
        self.slots.push(TplSlot { node: k, field, prop: SlotProp::DoneColour { done, open }, fallback: None });
        self.nodes[k as usize].semantics = Some(Semantics { role: Role::CheckBox, name: Some(name.into()), ..Default::default() });
        k
    }

    /// An editable field on a field of the instance's Record.
    #[allow(clippy::too_many_arguments, reason = "one call describes one template row, like the other builders")]
    pub fn edit(&mut self, parent: u16, l: LayoutStyle, v: Visual, style: TextStyle, field: FieldId, multiline: bool, name: &str) -> u16 {
        let k = self.push(Some(parent), NodeKind::Editable, l, v);
        self.nodes[k as usize].owner = true;
        self.nodes[k as usize].edit = Some((field, style, multiline));
        self.nodes[k as usize].semantics = Some(Semantics { role: Role::TextInput, name: Some(name.into()), ..Default::default() });
        k
    }

    /// A click on row `k` runs action `action` with the instance id.
    pub fn on_click(&mut self, k: u16, action: u32, name: &str) {
        self.nodes[k as usize].click = Some(action);
        let s = self.nodes[k as usize].semantics.get_or_insert_with(Semantics::default);
        s.role = Role::Button;
        s.name = Some(name.into());
    }

    /// Compiles the definition; returns the template id.
    pub fn compile(self) -> u32 {
        let t = Template { name: self.name, nodes: self.nodes.into_boxed_slice(), slots: self.slots.into_boxed_slice() };
        self.w.templates.push(Arc::new(t));
        (self.w.templates.len() - 1) as u32
    }
}

impl World {
    /// Turns an existing `Editable` row into a field (shared by `field` and templates).
    pub(crate) fn init_field(&mut self, n: NodeIdx, style: TextStyle, binding: FieldBinding, multiline: bool) {
        let text = match binding {
            FieldBinding::Local => String::new(),
            FieldBinding::Cell { record, field } => match self.store.sessions.get(&(record, field)) {
                Some(s) => s.text.clone(),
                None => self.store.peek(record, field).display().to_string(),
            },
        };
        let f = crate::text::field::Field::new(&self.text, &text, style, multiline);
        // Marked when its text or caret changes: a tracked read of the field (completion lists,
        // live search) re-runs then. Owned by the scope that builds the field.
        let changed = self.signal(()).id;
        self.fields.insert(n, crate::world::FieldState { field: f, binding, on_submit: None, changed });
        let h = self.rows.handlers.entry(n).or_default();
        h.focusable = true;
        h.cursor = CursorShape::Text;
        self.rows.semantics.entry(n).or_insert(Semantics { role: Role::TextInput, ..Default::default() });
        if let FieldBinding::Cell { record, field } = binding {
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
