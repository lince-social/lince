use crate::actions::RecordAction;
use crate::ext::{Kind, Schema};
use crate::kit;
use crate::pick;
use crate::queries::Pick;
use lince_content::list::ListDef;
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::store::ReceiptState;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::dropdown::{self, DropdownDef};
use serde_json::{Value as J, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub const MAX_FIELDS: usize = 64;
pub const MAX_CHOICES: usize = 512;
pub const MAX_PRESETS: usize = 16;
pub const NAME_MAX: usize = 160;
pub const PART_BYTES: usize = 160;
pub const QUANTITY_BYTES: usize = 128;
pub const SCHEMA_BYTES: usize = 512 * 1024;
const ROW_H: f32 = 28.0;

pub const NEW_SCHEMA: &str = "New schema";
pub const NEW_CHOICE: &str = "New choice";
pub const HINT: &str = "Rename or reorder freely. Archive fields and choices to keep existing selections. Saved field types stay fixed; add a new field for a different type.";
pub const CHOICE_HINT: &str = "Selecting this choice applies the assertions below when you press Apply. Use existing concept names and optional Record names; no code or JSON is needed. Editing a preset affects selections when their values are next applied.";
pub const SAVED: &str = "Schema saved. Labels changed without changing selection IDs.";
pub const UNSAVED: &str = "Save or discard your draft first";
pub const FIXED_TYPE: &str = "Saved field types stay fixed. Add a new field for another type.";
pub const TOO_MANY_FIELDS: &str = "A schema can have at most 64 fields";
pub const TOO_MANY_CHOICES: &str = "A field can have at most 512 choices";
pub const TOO_MANY_PRESETS: &str = "A choice can have at most 16 preset assertions";

pub const KINDS: [Kind; 5] = [
    Kind::Text,
    Kind::Number,
    Kind::Checkbox,
    Kind::Single,
    Kind::Multiple,
];

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Text => "Text",
            Kind::Number => "Number",
            Kind::Checkbox => "Checkbox",
            Kind::Single => "Single choice",
            Kind::Multiple => "Multiple choices",
        }
    }

    pub fn wire(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Number => "number",
            Kind::Checkbox => "boolean",
            Kind::Single => "select",
            Kind::Multiple => "multi_select",
        }
    }

    pub fn has_choices(self) -> bool {
        matches!(self, Kind::Single | Kind::Multiple)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Part {
    pub text: String,
    stored: Option<(String, String)>,
    picked: Option<(u64, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PartValue {
    Text(String),
    Picked(u64),
}

impl Part {
    pub fn stored(identity: &str, name: &str) -> Part {
        Part {
            text: name.to_string(),
            stored: Some((identity.to_string(), name.to_string())),
            picked: None,
        }
    }

    pub fn pick(&mut self, id: u64, name: &str) {
        self.text = name.to_string();
        self.picked = Some((id, name.to_string()));
    }

    pub fn value(&self) -> Option<PartValue> {
        let t = self.text.trim();
        if t.is_empty() {
            return None;
        }
        match (&self.picked, &self.stored) {
            (Some((id, name)), _) if name.trim() == t => Some(PartValue::Picked(*id)),
            (_, Some((identity, name))) if name.trim() == t => {
                Some(PartValue::Text(identity.clone()))
            }
            _ => Some(PartValue::Text(t.to_string())),
        }
    }

    fn json(&self) -> J {
        match self.value() {
            Some(PartValue::Text(t)) => J::String(t),
            Some(PartValue::Picked(id)) => json!({ "id": id }),
            None => J::Null,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DraftPreset {
    pub key: u32,
    pub concept: Part,
    pub object: Part,
    pub quantity: String,
    pub unit: Part,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftChoice {
    pub id: Arc<str>,
    pub name: String,
    pub archived: bool,
    pub presets: Vec<DraftPreset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftField {
    pub key: u32,
    pub id: Arc<str>,
    pub name: String,
    pub kind: Kind,
    pub archived: bool,
    pub saved: bool,
    pub choices: Vec<DraftChoice>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub schema: Option<u64>,
    pub revision: u64,
    pub name: String,
    pub fields: Vec<DraftField>,
    next_key: u32,
}

fn valid_name(s: &str) -> bool {
    !s.trim().is_empty()
        && !s
            .chars()
            .enumerate()
            .any(|(i, c)| i >= NAME_MAX || c.is_control())
}

fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn new_choice() -> DraftChoice {
    DraftChoice {
        id: kit::new_id("choice"),
        name: NEW_CHOICE.to_string(),
        archived: false,
        presets: Vec::new(),
    }
}

impl Draft {
    pub fn new() -> Draft {
        let mut d = Draft {
            schema: None,
            revision: 0,
            name: NEW_SCHEMA.to_string(),
            fields: Vec::new(),
            next_key: 1,
        };
        let _ = d.add_field(Kind::Single);
        d
    }

    pub fn of(schema: &Schema, name: &str) -> Draft {
        let mut next_key = 1;
        let fields = schema
            .fields
            .iter()
            .map(|f| DraftField {
                key: {
                    next_key += 1;
                    next_key - 1
                },
                id: Arc::from(f.id.as_str()),
                name: f.name.clone(),
                kind: f.kind,
                archived: f.archived,
                saved: true,
                choices: f
                    .choices
                    .iter()
                    .map(|c| DraftChoice {
                        id: Arc::from(c.id.as_str()),
                        name: c.name.clone(),
                        archived: c.archived,
                        presets: c
                            .presets
                            .iter()
                            .map(|p| {
                                let key = next_key;
                                next_key += 1;
                                let part = |stored: &Option<String>, shown: &Option<String>| match (
                                    stored, shown,
                                ) {
                                    (Some(identity), Some(name)) => Part::stored(identity, name),
                                    (Some(identity), None) => Part::stored(identity, identity),
                                    _ => Part::default(),
                                };
                                DraftPreset {
                                    key,
                                    concept: Part::stored(&p.stored.0, &p.concept),
                                    object: part(&p.stored.1, &p.object),
                                    quantity: p.quantity.clone().unwrap_or_default(),
                                    unit: part(&p.stored.2, &p.unit),
                                }
                            })
                            .collect(),
                    })
                    .collect(),
            })
            .collect();
        Draft {
            schema: Some(schema.id),
            revision: schema.revision,
            name: name.to_string(),
            fields,
            next_key,
        }
    }

    pub fn field(&self, id: &str) -> Option<&DraftField> {
        self.fields.iter().find(|f| &*f.id == id)
    }

    pub fn field_mut(&mut self, id: &str) -> Option<&mut DraftField> {
        self.fields.iter_mut().find(|f| &*f.id == id)
    }

    pub fn choice_mut(&mut self, field: &str, choice: &str) -> Option<&mut DraftChoice> {
        self.field_mut(field)?
            .choices
            .iter_mut()
            .find(|c| &*c.id == choice)
    }

    pub fn add_field(&mut self, kind: Kind) -> Result<Arc<str>, &'static str> {
        if self.fields.len() >= MAX_FIELDS {
            return Err(TOO_MANY_FIELDS);
        }
        let id = kit::new_id("field");
        let choices = if kind.has_choices() {
            vec![new_choice()]
        } else {
            Vec::new()
        };
        self.fields.push(DraftField {
            key: self.next_key,
            id: id.clone(),
            name: kind.label().to_string(),
            kind,
            archived: false,
            saved: false,
            choices,
        });
        self.next_key += 1;
        Ok(id)
    }

    pub fn set_kind(&mut self, field: &str, kind: Kind) -> Result<(), &'static str> {
        let Some(f) = self.field_mut(field) else {
            return Ok(());
        };
        if f.saved {
            return Err(FIXED_TYPE);
        }
        f.kind = kind;
        if !kind.has_choices() {
            f.choices.clear();
        } else if f.choices.is_empty() {
            f.choices.push(new_choice());
        }
        Ok(())
    }

    pub fn move_field(&mut self, field: &str, up: bool) -> bool {
        let Some(i) = self.fields.iter().position(|f| &*f.id == field) else {
            return false;
        };
        let j = if up {
            i.checked_sub(1)
        } else {
            (i + 1 < self.fields.len()).then_some(i + 1)
        };
        j.map(|j| self.fields.swap(i, j)).is_some()
    }

    pub fn add_choice(&mut self, field: &str) -> Result<Arc<str>, &'static str> {
        let Some(f) = self.field_mut(field).filter(|f| f.kind.has_choices()) else {
            return Err("This field has no choices");
        };
        if f.choices.len() >= MAX_CHOICES {
            return Err(TOO_MANY_CHOICES);
        }
        let c = new_choice();
        let id = c.id.clone();
        f.choices.push(c);
        Ok(id)
    }

    pub fn move_choice(&mut self, field: &str, choice: &str, up: bool) -> bool {
        let Some(f) = self.field_mut(field) else {
            return false;
        };
        let Some(i) = f.choices.iter().position(|c| &*c.id == choice) else {
            return false;
        };
        let j = if up {
            i.checked_sub(1)
        } else {
            (i + 1 < f.choices.len()).then_some(i + 1)
        };
        j.map(|j| f.choices.swap(i, j)).is_some()
    }

    pub fn add_preset(&mut self, field: &str, choice: &str) -> Result<u32, &'static str> {
        let key = self.next_key;
        let Some(c) = self.choice_mut(field, choice) else {
            return Err("Choose a choice");
        };
        if c.presets.len() >= MAX_PRESETS {
            return Err(TOO_MANY_PRESETS);
        }
        c.presets.push(DraftPreset {
            key,
            ..Default::default()
        });
        self.next_key += 1;
        Ok(key)
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if !valid_name(&self.name) || self.fields.is_empty() || self.fields.len() > MAX_FIELDS {
            return Err("Give the schema a name and 1–64 fields");
        }
        let mut fields: Vec<&str> = Vec::with_capacity(self.fields.len());
        for f in &self.fields {
            if !valid_id(&f.id)
                || !valid_name(&f.name)
                || fields.contains(&&*f.id)
                || f.choices.len() > MAX_CHOICES
                || (!f.kind.has_choices() && !f.choices.is_empty())
            {
                return Err("Fields need unique IDs, names and at most 512 choices");
            }
            fields.push(&f.id);
            let mut choices: rustc_hash::FxHashSet<&str> = rustc_hash::FxHashSet::default();
            for c in &f.choices {
                if !valid_id(&c.id)
                    || !valid_name(&c.name)
                    || !choices.insert(&c.id)
                    || c.presets.len() > MAX_PRESETS
                {
                    return Err("Choices need unique IDs, names and at most 16 preset assertions");
                }
                for p in &c.presets {
                    let over = |part: &Part| matches!(part.value(), Some(PartValue::Text(v)) if v.len() > PART_BYTES);
                    if p.concept.value().is_none()
                        || over(&p.concept)
                        || over(&p.object)
                        || over(&p.unit)
                        || p.quantity.trim().len() > QUANTITY_BYTES
                    {
                        return Err("Invalid preset assertion");
                    }
                }
            }
        }
        if self.definition().to_string().len() > SCHEMA_BYTES {
            return Err("The schema is too large");
        }
        Ok(())
    }

    pub fn definition(&self) -> J {
        let fields: Vec<J> = self
            .fields
            .iter()
            .map(|f| {
                let choices: Vec<J> = f
                    .choices
                    .iter()
                    .map(|c| {
                        let presets: Vec<J> = c
                            .presets
                            .iter()
                            .map(|p| {
                                let quantity = Some(p.quantity.trim()).filter(|q| !q.is_empty());
                                json!({ "predicate": p.concept.json(), "object": p.object.json(), "quantity": quantity, "unit": p.unit.json() })
                            })
                            .collect();
                        json!({ "id": &*c.id, "name": c.name.trim(), "archived": c.archived, "assertions": presets })
                    })
                    .collect();
                json!({ "id": &*f.id, "name": f.name.trim(), "kind": f.kind.wire(), "archived": f.archived, "choices": choices })
            })
            .collect();
        json!({ "name": self.name.trim(), "fields": fields })
    }
}

impl Default for Draft {
    fn default() -> Self {
        Draft::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    Saved(Option<u64>),
    Closed,
}

pub type OnDone = Rc<dyn Fn(&mut World, Done)>;

pub struct FormState {
    draft: RefCell<Option<Draft>>,
    pub open: Signal<bool>,
    pub opened: Signal<u32>,
    fields: Signal<u32>,
    field: Signal<Option<Arc<str>>>,
    kind: Signal<u32>,
    choices: Signal<u32>,
    choice: Signal<Option<Arc<str>>>,
    presets: Signal<u32>,
    saving: Signal<bool>,
    edited: Cell<bool>,
    entering: Cell<bool>,
}

impl FormState {
    pub fn new(w: &mut World) -> FormState {
        FormState {
            draft: RefCell::new(None),
            open: w.signal(false),
            opened: w.signal(0),
            fields: w.signal(0),
            field: w.signal(None),
            kind: w.signal(0),
            choices: w.signal(0),
            choice: w.signal(None),
            presets: w.signal(0),
            saving: w.signal(false),
            edited: Cell::new(false),
            entering: Cell::new(false),
        }
    }

    pub fn start(&self, w: &mut World, draft: Draft) {
        let first = draft.fields.first().map(|f| f.id.clone());
        *self.draft.borrow_mut() = Some(draft);
        self.edited.set(false);
        self.entering.set(true);
        w.set(self.field, first);
        w.set(self.choice, None);
        w.set(self.saving, false);
        self.bump(w, self.fields);
        self.bump(w, self.kind);
        self.bump(w, self.choices);
        self.bump(w, self.presets);
        self.bump(w, self.opened);
        w.set(self.open, true);
    }

    pub fn close(&self, w: &mut World) {
        *self.draft.borrow_mut() = None;
        self.edited.set(false);
        w.set(self.open, false);
    }

    pub fn edited(&self) -> bool {
        self.edited.get()
    }

    pub fn draft(&self) -> Option<Draft> {
        self.draft.borrow().clone()
    }

    fn bump(&self, w: &mut World, s: Signal<u32>) {
        let n = w.peek(s).unwrap_or(0);
        w.set(s, n.wrapping_add(1));
    }

    fn with<R>(&self, f: impl FnOnce(&Draft) -> R) -> Option<R> {
        self.draft.borrow().as_ref().map(f)
    }

    fn change<R>(&self, f: impl FnOnce(&mut Draft) -> R) -> Option<R> {
        let r = self.draft.borrow_mut().as_mut().map(f);
        if r.is_some() {
            self.edited.set(true);
        }
        r
    }
}

fn text_input(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    text: &str,
    max: usize,
    on_text: impl Fn(&mut World, &str) + 'static,
) -> NodeIdx {
    let col = kit::column(w, parent, 2.0);
    w.label(
        col,
        LayoutStyle::default(),
        kit::text(kit::SMALL, kit::MUTED),
        name,
    );
    let input = kit::input(w, col, name, max);
    w.rows.handlers.entry(input).or_default().tooltip = Some(name.into());
    if !text.is_empty() {
        w.set_field_text(input, text);
    }
    let last = RefCell::new(text.to_string());
    w.effect(move |w| {
        let Some((t, _)) = w.field_value(input) else {
            return;
        };
        if *last.borrow() == *t {
            return;
        }
        *last.borrow_mut() = t.to_string();
        w.untrack(|w| on_text(w, &t));
    });
    input
}

pub fn form(
    w: &mut World,
    parent: NodeIdx,
    st: &Rc<FormState>,
    message: Signal<Option<Arc<str>>>,
    done: OnDone,
) {
    let Some((name, is_new)) = st.with(|d| (d.name.clone(), d.schema.is_none())) else {
        return;
    };
    let h = w.label(
        parent,
        LayoutStyle::default(),
        kit::text(kit::LEAD, kit::INK),
        if is_new { NEW_SCHEMA } else { "Edit schema" },
    );
    w.semantics(
        h,
        Semantics {
            role: Role::Label,
            name: Some("Schema form".into()),
            ..Default::default()
        },
    );
    let s = st.clone();
    let name_input = text_input(w, parent, "Schema name", &name, NAME_MAX, move |_, t| {
        s.change(|d| d.name = t.to_string());
    });
    if st.entering.replace(false) {
        w.set_focus(Some(name_input));
    }
    kit::label(w, parent, kit::SMALL, kit::MUTED, HINT);
    let bar = kit::row(w, parent, 8.0);
    let (s, d2) = (st.clone(), done.clone());
    kit::button(w, bar, "Save schema", move |w| save(w, &s, message, &d2));
    let (s, d2) = (st.clone(), done.clone());
    kit::button(w, bar, kit::tr(kit::Tr::Back), move |w| {
        if s.edited() {
            w.set(message, Some(Arc::from(UNSAVED)));
            return;
        }
        s.close(w);
        d2(w, Done::Closed);
    });
    let (s, d2) = (st.clone(), done.clone());
    kit::button(w, bar, "Discard draft", move |w| {
        if w.peek(s.saving).unwrap_or(false) {
            return;
        }
        s.close(w);
        w.set(message, Some(Arc::from("Draft discarded")));
        d2(w, Done::Closed);
    });

    let buttons = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::wrap().w(Sizing::Fill(1.0)).gaps(8.0, 6.0),
        Visual::NONE,
    );
    w.semantics(
        buttons,
        Semantics {
            role: Role::List,
            name: Some("Fields".into()),
            ..Default::default()
        },
    );
    let (s, s2) = (st.clone(), st.clone());
    kit::keyed(
        w,
        buttons,
        move |w| {
            let _ = w.get(s.fields);
            s.with(|d| d.fields.iter().map(|f| f.key).collect())
                .unwrap_or_default()
        },
        move |w, parent, key: u32| {
            let id = s2
                .with(|d| d.fields.iter().find(|f| f.key == key).map(|f| f.id.clone()))
                .flatten()
                .unwrap_or_else(|| Arc::from(""));
            field_button(w, parent, &s2, id)
        },
    );
    let s = st.clone();
    dropdown::dropdown(
        w,
        parent,
        DropdownDef {
            name: "Add field",
            placeholder: "Add field…",
        },
        |_| KINDS.iter().map(|k| Arc::from(k.label())).collect(),
        |_| None,
        move |w, i| {
            let Some(kind) = KINDS.get(i).copied() else {
                return;
            };
            match s.change(|d| d.add_field(kind)) {
                Some(Ok(id)) => {
                    s.bump(w, s.fields);
                    w.set(s.choice, None);
                    w.set(s.field, Some(id));
                }
                Some(Err(reason)) => w.set(message, Some(Arc::from(reason))),
                None => {}
            }
        },
    );

    let part = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0),
        Visual::NONE,
    );
    let s = st.clone();
    w.effect(move |w| {
        let Some(field) = w.get(s.field) else { return };
        w.untrack(|w| field_part(w, part, &s, field, message));
    });
}

fn field_button(w: &mut World, parent: NodeIdx, st: &Rc<FormState>, id: Arc<str>) -> NodeIdx {
    let (s, i) = (st.clone(), id.clone());
    let label = move |w: &mut World| -> Arc<str> {
        let _ = w.get(s.fields);
        s.with(|d| {
            d.field(&i).map(|f| {
                if f.archived {
                    format!("{} (archived)", f.name)
                } else {
                    f.name.clone()
                }
            })
        })
        .flatten()
        .map(Arc::from)
        .unwrap_or_else(|| Arc::from(""))
    };
    let (s, i) = (st.clone(), id.clone());
    let b = kit::text_button(
        w,
        parent,
        lince_controls::look::button_layout(),
        kit::text(kit::BODY, kit::INK),
        label,
        move |w| {
            if w.peek(s.field).flatten().as_deref() != Some(&*i) {
                w.set(s.choice, None);
                w.set(s.field, Some(i.clone()));
            }
        },
    );
    let (s, i) = (st.clone(), id);
    w.effect(move |w| {
        let on = w.get(s.field).as_deref() == Some(&*i);
        lince_controls::look::set_button_selected(w, b, on);
    });
    b
}

fn field_part(
    w: &mut World,
    parent: NodeIdx,
    st: &Rc<FormState>,
    field: Arc<str>,
    message: Signal<Option<Arc<str>>>,
) {
    let Some((name, saved)) = st
        .with(|d| d.field(&field).map(|f| (f.name.clone(), f.saved)))
        .flatten()
    else {
        return;
    };
    let group = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0),
        Visual::NONE,
    );
    w.semantics(
        group,
        Semantics {
            role: Role::Group,
            name: Some("Selected field".into()),
            ..Default::default()
        },
    );
    let (s, f) = (st.clone(), field.clone());
    text_input(w, group, "Field name", &name, NAME_MAX, move |w, t| {
        s.change(|d| {
            if let Some(x) = d.field_mut(&f) {
                x.name = t.to_string();
            }
        });
        s.bump(w, s.fields);
    });
    let (s, f) = (st.clone(), field.clone());
    kit::value_label(
        w,
        group,
        LayoutStyle::default(),
        13.0,
        kit::INK,
        "Field type shown",
        move |w| {
            let _ = w.get(s.kind);
            Arc::from(format!(
                "Type: {}",
                s.with(|d| d.field(&f).map(|x| x.kind.label()))
                    .flatten()
                    .unwrap_or("")
            ))
        },
    );
    if saved {
        kit::label(w, group, kit::STATUS, kit::MUTED, FIXED_TYPE);
    } else {
        let (s, f) = (st.clone(), field.clone());
        let (s2, f2) = (st.clone(), field.clone());
        dropdown::dropdown(
            w,
            group,
            DropdownDef {
                name: "Field type",
                placeholder: "",
            },
            |_| KINDS.iter().map(|k| Arc::from(k.label())).collect(),
            move |w| {
                let _ = w.get(s.kind);
                s.with(|d| {
                    d.field(&f)
                        .and_then(|x| KINDS.iter().position(|k| *k == x.kind))
                })
                .flatten()
            },
            move |w, i| {
                let Some(kind) = KINDS.get(i).copied() else {
                    return;
                };
                match s2.change(|d| d.set_kind(&f2, kind)) {
                    Some(Ok(())) => {
                        w.set(s2.choice, None);
                        s2.bump(w, s2.kind);
                        s2.bump(w, s2.choices);
                    }
                    Some(Err(reason)) => w.set(message, Some(Arc::from(reason))),
                    None => {}
                }
            },
        );
    }
    let bar = kit::row(w, group, 8.0);
    let (s, f) = (st.clone(), field.clone());
    let (s2, f2) = (st.clone(), field.clone());
    kit::text_button(
        w,
        bar,
        LayoutStyle::default().pad(3.0),
        kit::text(kit::SMALL, kit::ACCENT),
        move |w| {
            let _ = w.get(s.fields);
            Arc::from(
                if s.with(|d| d.field(&f).is_some_and(|x| x.archived))
                    .unwrap_or(false)
                {
                    "Restore field"
                } else {
                    "Archive field"
                },
            )
        },
        move |w| {
            s2.change(|d| {
                if let Some(x) = d.field_mut(&f2) {
                    x.archived = !x.archived;
                }
            });
            s2.bump(w, s2.fields);
        },
    );
    for (label, up) in [("Move field up", true), ("Move field down", false)] {
        let (s, f) = (st.clone(), field.clone());
        kit::button(w, bar, label, move |w| {
            if s.change(|d| d.move_field(&f, up)) == Some(true) {
                s.bump(w, s.fields);
            }
        });
    }
    let holder = w.node(
        group,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0),
        Visual::NONE,
    );
    let (s, f) = (st.clone(), field);
    w.effect(move |w| {
        let _ = w.get(s.kind);
        if s.with(|d| d.field(&f).is_some_and(|x| x.kind.has_choices())) != Some(true) {
            return;
        }
        w.untrack(|w| choices_part(w, holder, &s, f.clone(), message));
    });
}

fn choices_part(
    w: &mut World,
    parent: NodeIdx,
    st: &Rc<FormState>,
    field: Arc<str>,
    message: Signal<Option<Arc<str>>>,
) {
    kit::label(w, parent, kit::SMALL, kit::MUTED, "Choices");
    let filter = kit::input(w, parent, "Find choice", NAME_MAX);
    let (s, f) = (st.clone(), field.clone());
    kit::button(w, parent, "Add choice", move |w| {
        match s.change(|d| d.add_choice(&f)) {
            Some(Ok(id)) => {
                s.bump(w, s.choices);
                w.set(s.choice, Some(id));
            }
            Some(Err(reason)) => w.set(message, Some(Arc::from(reason))),
            None => {}
        }
    });
    let (s, f) = (st.clone(), field.clone());
    let shown: Memo<Vec<Arc<str>>> = w.memo(move |w| {
        let text = w
            .field_value(filter)
            .map(|(t, _)| t.trim().to_lowercase())
            .unwrap_or_default();
        let _ = w.get(s.choices);
        s.with(|d| {
            d.field(&f).map(|x| {
                x.choices
                    .iter()
                    .filter(|c| text.is_empty() || c.name.to_lowercase().contains(&text))
                    .map(|c| c.id.clone())
                    .collect()
            })
        })
        .flatten()
        .unwrap_or_default()
    });
    let (s, f) = (st.clone(), field.clone());
    let rows: lince_content::list::RowBuilder =
        Rc::new(move |w: &mut World, list: NodeIdx, index| {
            let at = w.memo(move |w| {
                let i = w.get(index) as usize;
                w.read(shown).get(i).cloned()
            });
            let row = w.owner_node(
                list,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(ROW_H))
                    .pad(2.0),
                Visual::NONE,
            );
            let (s2, f2) = (s.clone(), f.clone());
            let label = move |w: &mut World| -> Arc<str> {
                let Some(id) = w.read(at) else {
                    return Arc::from("");
                };
                let _ = w.get(s2.choices);
                s2.with(|d| {
                    d.field(&f2)
                        .and_then(|x| x.choices.iter().find(|c| c.id == id))
                        .map(|c| {
                            format!(
                                "{}{} · {} assertions",
                                c.name,
                                if c.archived { " (archived)" } else { "" },
                                c.presets.len()
                            )
                        })
                })
                .flatten()
                .map(Arc::from)
                .unwrap_or_else(|| Arc::from(""))
            };
            let s3 = s.clone();
            kit::text_button(
                w,
                row,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                kit::text(kit::BODY, kit::INK),
                label,
                move |w| {
                    if let Some(id) = w.untrack(|w| w.read(at)) {
                        w.set(s3.choice, Some(id));
                    }
                },
            );
            let s4 = s.clone();
            w.effect(move |w| {
                let on = w
                    .read(at)
                    .is_some_and(|id| w.get(s4.choice).as_deref() == Some(&*id));
                w.untrack(|w| {
                    w.set_visual(
                        row,
                        if on {
                            Visual {
                                fill: kit::SELECTED,
                                radius: 4.0,
                                ..Visual::NONE
                            }
                        } else {
                            Visual::NONE
                        },
                    )
                });
            });
            row
        });
    let mut ll = LayoutStyle::column()
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fixed(6.0 * ROW_H));
    ll.max[1] = 6.0 * ROW_H;
    let list = w.list(
        parent,
        ll,
        kit::field_visual(),
        ListDef {
            count: 0,
            row_h: ROW_H,
            estimate: None,
        },
        rows,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("Choices".into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let n = w.read(shown).len() as u32;
        w.untrack(|w| w.set_list_count(list, n));
    });
    let none = w.bound_label(
        parent,
        LayoutStyle::default(),
        kit::text(kit::STATUS, kit::MUTED),
        move |w| {
            Arc::from(if w.read(shown).is_empty() {
                "No matching choices"
            } else {
                ""
            })
        },
    );
    w.semantics(
        none,
        Semantics {
            role: Role::Label,
            name: Some("Choices status".into()),
            ..Default::default()
        },
    );
    let part = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0),
        Visual::NONE,
    );
    let (s, f) = (st.clone(), field);
    w.effect(move |w| {
        let Some(choice) = w.get(s.choice) else {
            return;
        };
        w.untrack(|w| choice_part(w, part, &s, f.clone(), choice, message));
    });
}

fn choice_part(
    w: &mut World,
    parent: NodeIdx,
    st: &Rc<FormState>,
    field: Arc<str>,
    choice: Arc<str>,
    message: Signal<Option<Arc<str>>>,
) {
    let Some(name) = st
        .with(|d| {
            d.field(&field)
                .and_then(|f| f.choices.iter().find(|c| c.id == choice))
                .map(|c| c.name.clone())
        })
        .flatten()
    else {
        return;
    };
    let group = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0),
        Visual::NONE,
    );
    w.semantics(
        group,
        Semantics {
            role: Role::Group,
            name: Some("Selected choice".into()),
            ..Default::default()
        },
    );
    let (s, f, c) = (st.clone(), field.clone(), choice.clone());
    text_input(w, group, "Choice label", &name, NAME_MAX, move |w, t| {
        s.change(|d| {
            if let Some(x) = d.choice_mut(&f, &c) {
                x.name = t.to_string();
            }
        });
        s.bump(w, s.choices);
    });
    let bar = kit::row(w, group, 8.0);
    let (s, f, c) = (st.clone(), field.clone(), choice.clone());
    let (s2, f2, c2) = (st.clone(), field.clone(), choice.clone());
    kit::text_button(
        w,
        bar,
        LayoutStyle::default().pad(3.0),
        kit::text(kit::SMALL, kit::ACCENT),
        move |w| {
            let _ = w.get(s.choices);
            Arc::from(
                if s.with(|d| {
                    d.field(&f)
                        .and_then(|x| x.choices.iter().find(|y| y.id == c))
                        .is_some_and(|y| y.archived)
                })
                .unwrap_or(false)
                {
                    "Restore choice"
                } else {
                    "Archive choice"
                },
            )
        },
        move |w| {
            s2.change(|d| {
                if let Some(x) = d.choice_mut(&f2, &c2) {
                    x.archived = !x.archived;
                }
            });
            s2.bump(w, s2.choices);
        },
    );
    for (label, up) in [("Move choice up", true), ("Move choice down", false)] {
        let (s, f, c) = (st.clone(), field.clone(), choice.clone());
        kit::button(w, bar, label, move |w| {
            if s.change(|d| d.move_choice(&f, &c, up)) == Some(true) {
                s.bump(w, s.choices);
            }
        });
    }
    let (s, f, c) = (st.clone(), field.clone(), choice.clone());
    kit::button(w, bar, "Add preset assertion", move |w| {
        match s.change(|d| d.add_preset(&f, &c)) {
            Some(Ok(_)) => {
                s.bump(w, s.presets);
                s.bump(w, s.choices);
            }
            Some(Err(reason)) => w.set(message, Some(Arc::from(reason))),
            None => {}
        }
    });
    kit::label(w, group, kit::STATUS, kit::MUTED, CHOICE_HINT);
    let presets = w.node(
        group,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(8.0),
        Visual::NONE,
    );
    let (s, f, c) = (st.clone(), field.clone(), choice.clone());
    let (s2, f2, c2) = (st.clone(), field, choice);
    kit::keyed(
        w,
        presets,
        move |w| {
            let _ = w.get(s.presets);
            s.with(|d| {
                d.field(&f)
                    .and_then(|x| x.choices.iter().find(|y| y.id == c))
                    .map(|y| y.presets.iter().map(|p| p.key).collect())
            })
            .flatten()
            .unwrap_or_default()
        },
        move |w, parent, key: u32| preset_rows(w, parent, &s2, f2.clone(), c2.clone(), key),
    );
}

fn preset_rows(
    w: &mut World,
    parent: NodeIdx,
    st: &Rc<FormState>,
    field: Arc<str>,
    choice: Arc<str>,
    key: u32,
) -> NodeIdx {
    let group = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(8.0),
        Visual::NONE,
    );
    w.semantics(
        group,
        Semantics {
            role: Role::Group,
            name: Some("Preset assertion".into()),
            ..Default::default()
        },
    );
    let now = st
        .with(|d| {
            d.field(&field)
                .and_then(|f| f.choices.iter().find(|c| c.id == choice))
                .and_then(|c| c.presets.iter().find(|p| p.key == key))
                .cloned()
        })
        .flatten()
        .unwrap_or_default();
    type Set = fn(&mut DraftPreset, &str);
    type Take = fn(&mut DraftPreset, u64, &str);
    type Chooser = Option<(&'static str, Pick, Take)>;
    let parts: [(&str, &str, usize, Set, Chooser); 4] = [
        (
            "Assertion concept",
            &now.concept.text,
            PART_BYTES,
            |p, t| p.concept.text = t.to_string(),
            Some(("Choose assertion concept", Pick::Concepts, |p, id, n| {
                p.concept.pick(id, n)
            })),
        ),
        (
            "Object Record (optional)",
            &now.object.text,
            PART_BYTES,
            |p, t| p.object.text = t.to_string(),
            Some(("Choose object Record", Pick::Records, |p, id, n| {
                p.object.pick(id, n)
            })),
        ),
        (
            "Quantity (optional)",
            &now.quantity,
            QUANTITY_BYTES,
            |p, t| p.quantity = t.to_string(),
            None,
        ),
        (
            "Unit concept (optional)",
            &now.unit.text,
            PART_BYTES,
            |p, t| p.unit.text = t.to_string(),
            Some(("Choose unit concept", Pick::Concepts, |p, id, n| {
                p.unit.pick(id, n)
            })),
        ),
    ];
    for (name, text, max, set, chooser) in parts {
        let line = kit::row(w, group, 8.0);
        let (s, f, c) = (st.clone(), field.clone(), choice.clone());
        let input = text_input(w, line, name, text, max, move |_, t| {
            s.change(|d| {
                if let Some(p) = d
                    .choice_mut(&f, &c)
                    .and_then(|x| x.presets.iter_mut().find(|p| p.key == key))
                {
                    set(p, t);
                }
            });
        });
        if let Some((label, what, take)) = chooser {
            let (s, f, c) = (st.clone(), field.clone(), choice.clone());
            pick::button(
                w,
                line,
                label,
                what,
                Rc::new(move |w: &mut World, id, picked: Arc<str>| {
                    w.set_field_text(input, &picked);
                    s.change(|d| {
                        if let Some(p) = d
                            .choice_mut(&f, &c)
                            .and_then(|x| x.presets.iter_mut().find(|p| p.key == key))
                        {
                            take(p, id, &picked);
                        }
                    });
                }),
            );
        }
    }
    let (s, f, c) = (st.clone(), field, choice);
    kit::button(w, group, "Remove preset", move |w| {
        s.change(|d| {
            if let Some(x) = d.choice_mut(&f, &c) {
                x.presets.retain(|p| p.key != key);
            }
        });
        s.bump(w, s.presets);
        s.bump(w, s.choices);
    });
    group
}

fn save(w: &mut World, st: &Rc<FormState>, message: Signal<Option<Arc<str>>>, done: &OnDone) {
    if w.peek(st.saving).unwrap_or(false) {
        return;
    }
    let Some(draft) = st.draft() else { return };
    if let Err(reason) = draft.validate() {
        w.set(message, Some(Arc::from(reason)));
        return;
    }
    let action = RecordAction::SaveSchema {
        schema: draft.schema,
        revision: draft.revision,
        definition: Arc::from(draft.definition().to_string()),
    };
    let id = w.action(None, &action.json());
    w.set(st.saving, true);
    w.set(message, Some(Arc::from(kit::tr(kit::Tr::Saving))));
    let (s, d2) = (st.clone(), done.clone());
    w.on_receipt(id, move |w, result| {
        w.set(s.saving, false);
        match result {
            Ok(()) => {
                let created = match w.untrack(|w| w.receipt(id)) {
                    Some(ReceiptState::Accepted { created, .. }) => created,
                    _ => None,
                };
                let saved = draft.schema.or(created);
                s.close(w);
                w.set(message, Some(Arc::from(SAVED)));
                d2(w, Done::Saved(saved));
            }
            Err(reason) => w.set(message, Some(reason)),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ext::{Choice, Field, Preset};

    #[test]
    fn a_new_schema_has_one_single_choice_field_with_one_choice() {
        let d = Draft::new();
        assert_eq!(
            (d.name.as_str(), d.schema, d.fields.len()),
            (NEW_SCHEMA, None, 1)
        );
        let f = &d.fields[0];
        assert_eq!(
            (f.name.as_str(), f.kind, f.saved, f.choices.len()),
            ("Single choice", Kind::Single, false, 1)
        );
        assert_eq!(f.choices[0].name, NEW_CHOICE);
        assert!(f.id.starts_with("field_") && f.choices[0].id.starts_with("choice_"));
        assert!(d.validate().is_ok());
        let j = d.definition();
        assert_eq!(
            (
                j["name"].clone(),
                j["fields"][0]["kind"].clone(),
                j["fields"][0]["choices"][0]["name"].clone()
            ),
            (json!(NEW_SCHEMA), json!("select"), json!(NEW_CHOICE))
        );
        assert_eq!(j["fields"][0]["choices"][0]["assertions"], json!([]));
    }

    #[test]
    fn fields_and_choices_are_added_moved_and_limited() {
        let mut d = Draft::new();
        let first = d.fields[0].id.clone();
        let text = d.add_field(Kind::Text).expect("a field");
        assert_eq!(
            d.field(&text).map(|f| (f.name.as_str(), f.choices.len())),
            Some(("Text", 0)),
            "named after its type"
        );
        assert!(
            d.move_field(&text, true) && !d.move_field(&text, true),
            "up once, then at the top"
        );
        assert_eq!(
            d.fields.iter().map(|f| f.id.clone()).collect::<Vec<_>>(),
            vec![text.clone(), first.clone()]
        );
        assert!(d.set_kind(&first, Kind::Number).is_ok());
        assert!(d.field(&first).is_some_and(|f| f.choices.is_empty()));
        assert!(d.set_kind(&first, Kind::Multiple).is_ok());
        assert_eq!(d.field(&first).map(|f| f.choices.len()), Some(1));
        let c = d.add_choice(&first).expect("a choice");
        assert!(d.move_choice(&first, &c, true) && !d.move_choice(&first, &c, true));
        assert!(d.add_choice(&text).is_err(), "a text field has no choices");
        for _ in 2..MAX_CHOICES {
            d.add_choice(&first).expect("under the limit");
        }
        assert_eq!(d.add_choice(&first), Err(TOO_MANY_CHOICES));
        for _ in 2..MAX_FIELDS {
            d.add_field(Kind::Checkbox).expect("under the limit");
        }
        assert_eq!(d.add_field(Kind::Text), Err(TOO_MANY_FIELDS));
        for _ in 0..MAX_PRESETS {
            d.add_preset(&first, &c).expect("under the limit");
        }
        assert_eq!(d.add_preset(&first, &c), Err(TOO_MANY_PRESETS));
    }

    fn saved() -> Schema {
        let preset = Preset {
            concept: "needs".into(),
            object: Some("Dairy".into()),
            quantity: Some("2".into()),
            unit: None,
            stored: ("c_need".into(), Some("r_dairy".into()), None),
        };
        let choice = Choice {
            id: "open".into(),
            name: "Open".into(),
            archived: false,
            presets: vec![preset],
        };
        Schema {
            id: 42,
            uid: "r_S".into(),
            revision: 3,
            editable: true,
            fields: vec![Field {
                id: "state".into(),
                name: "State".into(),
                kind: Kind::Single,
                archived: false,
                choices: vec![choice],
            }],
        }
    }

    #[test]
    fn a_saved_schema_keeps_its_identities_and_its_presets_stored_parts() {
        let mut d = Draft::of(&saved(), "Task");
        assert_eq!(
            (d.schema, d.revision, d.name.as_str()),
            (Some(42), 3, "Task")
        );
        assert_eq!(
            d.set_kind("state", Kind::Text),
            Err(FIXED_TYPE),
            "a saved field keeps its type"
        );
        let j = d.definition();
        let p = &j["fields"][0]["choices"][0]["assertions"][0];
        assert_eq!(
            p,
            &json!({ "predicate": "c_need", "object": "r_dairy", "quantity": "2", "unit": null }),
            "untouched parts go back as stored"
        );
        let c = d.choice_mut("state", "open").expect("the choice");
        c.name = " Started ".into();
        c.presets[0].object.text = "Bakery".into();
        c.presets[0].unit.text = " litre ".into();
        let j = d.definition();
        assert_eq!(j["fields"][0]["choices"][0]["id"], "open");
        assert_eq!(j["fields"][0]["choices"][0]["name"], "Started");
        let p = &j["fields"][0]["choices"][0]["assertions"][0];
        assert_eq!(
            p,
            &json!({ "predicate": "c_need", "object": "Bakery", "quantity": "2", "unit": "litre" })
        );
    }

    #[test]
    fn a_picked_part_is_saved_by_what_was_picked_until_it_is_retyped() {
        let mut d = Draft::of(&saved(), "Task");
        let p = &mut d.choice_mut("state", "open").expect("the choice").presets[0];
        p.concept.pick(77, "requires");
        p.unit.pick(78, "litre");
        assert_eq!(p.concept.text, "requires", "shown by its name");
        let j = d.definition();
        let preset = &j["fields"][0]["choices"][0]["assertions"][0];
        assert_eq!(
            preset,
            &json!({ "predicate": { "id": 77 }, "object": "r_dairy", "quantity": "2", "unit": { "id": 78 } })
        );
        assert!(d.validate().is_ok());
        d.choice_mut("state", "open").expect("the choice").presets[0]
            .concept
            .text = "wants".into();
        assert_eq!(
            d.definition()["fields"][0]["choices"][0]["assertions"][0]["predicate"],
            "wants"
        );
        d.choice_mut("state", "open").expect("the choice").presets[0]
            .concept
            .text = "needs".into();
        assert_eq!(
            d.definition()["fields"][0]["choices"][0]["assertions"][0]["predicate"],
            "c_need"
        );
    }

    #[test]
    fn a_draft_is_checked_as_the_backend_checks_it() {
        let mut d = Draft::of(&saved(), "Task");
        assert!(d.validate().is_ok());
        d.name = "  ".into();
        assert_eq!(d.validate(), Err("Give the schema a name and 1–64 fields"));
        d.name = "Task".into();
        d.fields[0].name = "x".repeat(NAME_MAX + 1);
        assert_eq!(
            d.validate(),
            Err("Fields need unique IDs, names and at most 512 choices")
        );
        d.fields[0].name = "State".into();
        d.fields[0].choices[0].name = "a\u{7}b".into();
        assert_eq!(
            d.validate(),
            Err("Choices need unique IDs, names and at most 16 preset assertions"),
            "no control characters"
        );
        d.fields[0].choices[0].name = "Open".into();
        d.fields[0].choices[0].presets[0].concept.text = String::new();
        assert_eq!(
            d.validate(),
            Err("Invalid preset assertion"),
            "a preset needs its concept"
        );
        d.fields[0].choices[0].presets[0].concept.text = "needs".into();
        d.fields[0].choices[0].presets[0].quantity = "9".repeat(QUANTITY_BYTES + 1);
        assert_eq!(d.validate(), Err("Invalid preset assertion"));
        d.fields[0].choices[0].presets[0].quantity = "2".into();
        let twin = d.fields[0].clone();
        d.fields.push(twin);
        assert_eq!(
            d.validate(),
            Err("Fields need unique IDs, names and at most 512 choices"),
            "two fields with one id"
        );
    }
}
