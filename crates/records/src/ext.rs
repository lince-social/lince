//! Record extensions (RX): typed fields from reusable schemas — the Extension Editor, and the
//! Dropdown Sand, the editor narrowed to one choice field of one Record (RX69).
//!
//! A schema is a Record holding named fields of five types (text, number, checkbox, single and
//! multiple choices); a choice may carry preset assertions. The editor lists the schemas a Record
//! may use (one live query, `RecordQuery::Extensions`, RX11 changed: no polling, row changes),
//! lets the user choose one, enter its values as a draft (RX40) and apply them, discard them, undo
//! the last change or hide the schema (RX45–RX49).
//!
//! Each row of the query stands for a pair of Record and schema with an id of its own, so values
//! of different Records never share a cell. Applying writes the pair's `schema_values` cell: the
//! values show at once everywhere and the panel stays usable (RX46, RX50 changed, `05f` §8); a
//! refusal brings the earlier values back, shows its reason and keeps the draft (RX52). The draft,
//! the chosen schema and the last change kept for undo live apart from the rows (RX74: the draft
//! is not saved with the workspace; the chosen schema is, RX73).

use crate::kit;
use crate::queries::RecordQuery;
use crate::schema;
use lince_content::bus::{FieldId, RecordId, SubDemand, SubId, Value};
use lince_content::list::ListDef;
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::view_state::PerItem;
use lince_content::vocab::{ItemId, PopupSide, layer};
use lince_content::world::{Builder, World};
use lince_controls::popup::{self, PopupDef};
use lince_controls::{dropdown, look};
use serde_json::{Map, Value as J, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The panel's size when placed (RX2, RX5).
pub const SIZE: [f32; 2] = [660.0, 640.0];
/// Text values are held in fields of at most this many characters (RX10).
pub const TEXT_MAX: usize = 4_096;

/// What a panel is (RX6): the Extension Editor, or a Dropdown Sand — the editor narrowed to one
/// choice field of one Record (RX69).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Editor,
    /// The choice field chosen (its id in the schema), restored with the workspace.
    Dropdown { field: Option<Arc<str>> },
}

/// An Extension Editor's settings: plain data the Program saves (RX73).
#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionsDef {
    /// The Record whose values it edits; none: schemas only, values read-only (RX22).
    pub record: Option<RecordId>,
    /// The subscription of its schema rows.
    pub sub: SubId,
    /// The schema chosen (its id), restored with the workspace.
    pub schema: Option<u64>,
    /// The whole editor, or a Dropdown Sand with its field.
    pub scope: Scope,
}

impl ExtensionsDef {
    /// The Extension Editor on `record`, `schema` chosen.
    pub fn editor(record: Option<RecordId>, sub: SubId, schema: Option<u64>) -> ExtensionsDef {
        ExtensionsDef {
            record,
            sub,
            schema,
            scope: Scope::Editor,
        }
    }
}

/// A field's type (`nucleus::record_extension::FieldKind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Number,
    Checkbox,
    Single,
    Multiple,
}

/// A preset assertion of a choice (RX42): its parts as shown — a name when the adapter names
/// the part — and as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preset {
    pub concept: String,
    pub object: Option<String>,
    pub quantity: Option<String>,
    pub unit: Option<String>,
    /// The concept, the target and the unit as stored (identities): what a schema saved again
    /// sends back for a part that was not retyped (RX61).
    pub stored: (String, Option<String>, Option<String>),
}

impl Preset {
    /// "#concept → Record: quantity unit".
    fn line(&self) -> String {
        let mut s = format!("#{}", self.concept);
        if let Some(o) = &self.object {
            s.push_str(&format!(" → {o}"));
        }
        if let Some(q) = &self.quantity {
            s.push_str(&format!(": {q}"));
            if let Some(u) = &self.unit {
                s.push_str(&format!(" {u}"));
            }
        }
        s
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub archived: bool,
    pub presets: Vec<Preset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub archived: bool,
    pub choices: Vec<Choice>,
}

/// A schema as its row's `schema` cell holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schema {
    pub id: u64,
    /// The schema Record's identity, which a column's binding names (RX72); empty when the
    /// adapter did not give one.
    pub uid: String,
    pub revision: u64,
    pub editable: bool,
    pub fields: Vec<Field>,
}

/// A Record's values of one schema, as its row's `schema_values` cell holds them.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Values {
    pub attached: bool,
    pub revision: u64,
    pub writable: bool,
    pub fields: Map<String, J>,
}

fn text_of(j: &J, k: &str) -> String {
    j.get(k).and_then(J::as_str).unwrap_or("").to_string()
}

/// A preset as a `schema` cell holds it: each part as stored, and as shown — its name when the
/// adapter names it (`predicate_name`, `object_name`, `unit_name`); for a part without a name,
/// "Selected concept" or "Selected Record" when it is an identity, the reference as written
/// otherwise (RX43).
fn preset_of(p: &J) -> Preset {
    let stored = |k: &str| {
        p.get(k)
            .and_then(J::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let shown = |k: &str, unknown: &str| -> Option<String> {
        let s = stored(k)?;
        Some(
            match p
                .get(format!("{k}_name"))
                .and_then(J::as_str)
                .filter(|n| !n.is_empty())
            {
                Some(name) => name.to_string(),
                None if is_identity(&s) => unknown.to_string(),
                None => s,
            },
        )
    };
    Preset {
        concept: shown("predicate", "Selected concept").unwrap_or_default(),
        object: shown("object", "Selected Record"),
        quantity: stored("quantity"),
        unit: shown("unit", "Selected concept"),
        stored: (
            stored("predicate").unwrap_or_default(),
            stored("object"),
            stored("unit"),
        ),
    }
}

/// Whether a stored part is an identity — lower-case letters, "_" and the 26 characters of a
/// ULID — rather than a reference as it was written.
fn is_identity(s: &str) -> bool {
    s.split_once('_').is_some_and(|(prefix, id)| {
        !prefix.is_empty()
            && prefix.bytes().all(|b| b.is_ascii_lowercase())
            && id.len() == 26
            && id.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// The schema of a `schema` cell, if it holds one.
pub fn schema_of(v: &Value) -> Option<Schema> {
    let Value::Text(t) = v else { return None };
    let j: J = serde_json::from_str(t).ok()?;
    let kind = |k: &str| match k {
        "number" => Kind::Number,
        "boolean" => Kind::Checkbox,
        "select" => Kind::Single,
        "multi_select" => Kind::Multiple,
        _ => Kind::Text,
    };
    let fields = j
        .get("fields")?
        .as_array()?
        .iter()
        .map(|f| Field {
            id: text_of(f, "id"),
            name: text_of(f, "name"),
            kind: kind(&text_of(f, "kind")),
            archived: f.get("archived").and_then(J::as_bool).unwrap_or(false),
            choices: f
                .get("choices")
                .and_then(J::as_array)
                .map(|cs| {
                    cs.iter()
                        .map(|c| Choice {
                            id: text_of(c, "id"),
                            name: text_of(c, "name"),
                            archived: c.get("archived").and_then(J::as_bool).unwrap_or(false),
                            presets: c
                                .get("assertions")
                                .and_then(J::as_array)
                                .map(|ps| ps.iter().map(preset_of).collect())
                                .unwrap_or_default(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect();
    Some(Schema {
        id: j.get("id")?.as_u64()?,
        uid: text_of(&j, "uid"),
        revision: j.get("revision").and_then(J::as_u64).unwrap_or(0),
        editable: j.get("editable").and_then(J::as_bool).unwrap_or(false),
        fields,
    })
}

/// The values of a `schema_values` cell; none without a Record.
pub fn values_of(v: &Value) -> Option<Values> {
    let Value::Text(t) = v else { return None };
    let j: J = serde_json::from_str(t).ok()?;
    let o = j.as_object()?;
    Some(Values {
        attached: o.get("attached").and_then(J::as_bool).unwrap_or(false),
        revision: o.get("revision").and_then(J::as_u64).unwrap_or(0),
        writable: o.get("writable").and_then(J::as_bool).unwrap_or(false),
        fields: o
            .get("fields")
            .and_then(J::as_object)
            .cloned()
            .unwrap_or_default(),
    })
}

/// The ids a choice value holds: a single choice's id, or a multiple choice's list.
fn chosen(v: Option<&J>) -> Vec<String> {
    match v {
        Some(J::String(s)) if !s.is_empty() => vec![s.clone()],
        Some(J::Array(a)) => a.iter().filter_map(J::as_str).map(str::to_string).collect(),
        _ => Vec::new(),
    }
}

/// Whether a value holds something.
fn holds(v: Option<&J>) -> bool {
    match v {
        None | Some(J::Null) => false,
        Some(J::String(s)) => !s.is_empty(),
        Some(J::Array(a)) => !a.is_empty(),
        Some(_) => true,
    }
}

/// A value as a read-only line shows it (RX33–RX35).
fn shown(f: &Field, v: Option<&J>) -> String {
    match f.kind {
        Kind::Checkbox => if v.and_then(J::as_bool).unwrap_or(false) {
            "Yes"
        } else {
            "No"
        }
        .to_string(),
        Kind::Single | Kind::Multiple => choice_text(f, v),
        Kind::Text | Kind::Number => match v {
            Some(J::String(s)) if !s.is_empty() => s.clone(),
            Some(J::Number(n)) => n.to_string(),
            _ => "—".to_string(),
        },
    }
}

/// "Choose…" while nothing is chosen, the chosen choices' names, or "Unavailable choice" (RX35).
fn choice_text(f: &Field, v: Option<&J>) -> String {
    let ids = chosen(v);
    if ids.is_empty() {
        return "Choose…".to_string();
    }
    let names: Vec<&str> = ids
        .iter()
        .filter_map(|id| {
            f.choices
                .iter()
                .find(|c| &c.id == id)
                .map(|c| c.name.as_str())
        })
        .collect();
    if names.is_empty() {
        "Unavailable choice".to_string()
    } else {
        names.join(", ")
    }
}

/// The last confirmed change, kept for "Undo last change": the schema, the values before it and
/// whether the schema was attached (RX48).
type Undo = Option<(u64, Map<String, J>, bool)>;

/// A change as it was sent (RX9): the pair's row, its values field, the write, the values before
/// it and what its success says.
#[derive(Clone)]
struct Retry {
    row: RecordId,
    field: FieldId,
    next: J,
    before: Values,
    done: &'static str,
}

/// What an editor keeps apart from its rows.
pub struct ExtState {
    /// The Record whose values it edits (RX20, RX21: another can be opened; saved, RX73).
    pub record: Signal<Option<RecordId>>,
    /// The name the Record was picked under, until its title is known here.
    record_name: Signal<Option<Arc<str>>>,
    /// The subscription that finds the Record a typed reference names (RX20).
    lookup: SubId,
    /// The chosen schema's id (RX73: saved).
    pub chosen: Signal<Option<u64>>,
    /// Field id → the value typed or chosen, until applied or discarded (RX40).
    draft: Signal<Map<String, J>>,
    /// The values before the last confirmed change, and whether the schema was attached (RX48).
    undo: Signal<Undo>,
    message: Signal<Option<Arc<str>>>,
    /// A change on its way (RX50 changed: the panel stays usable; only the same change waits).
    waiting: Signal<bool>,
    /// The change the backend refused last, to send again as it was (RX9).
    retry: RefCell<Option<Retry>>,
    can_retry: Signal<bool>,
    /// The schema form (RX55–RX65), when one is open.
    pub schema_form: Rc<schema::FormState>,
    /// A schema just saved, chosen before its row arrived (RX63).
    expecting: Cell<Option<u64>>,
    /// A Dropdown Sand (RX69), and the choice field it shows (saved, RX73).
    dropdown: bool,
    field: Signal<Option<Arc<str>>>,
    /// An extension column of a card (RX70): one field of any type, its control, its preview and
    /// the apply buttons only.
    column: bool,
}

impl ExtState {
    /// The state of a card's extension column: `record`'s value of the field `field` (RX70).
    /// Made in the scope it should live in.
    pub(crate) fn column(w: &mut World, record: RecordId, field: &str) -> ExtState {
        ExtState {
            record: w.signal(Some(record)),
            record_name: w.signal(None),
            lookup: w.own_sub(),
            chosen: w.signal(None),
            draft: w.signal(Map::new()),
            undo: w.signal(None),
            message: w.signal(None),
            waiting: w.signal(false),
            retry: RefCell::new(None),
            can_retry: w.signal(false),
            schema_form: Rc::new(schema::FormState::new(w)),
            expecting: Cell::new(None),
            dropdown: false,
            field: w.signal(Some(Arc::from(field))),
            column: true,
        }
    }

    /// What the column says of its last change ("Saving…", the backend's refusal).
    pub(crate) fn message(&self) -> Signal<Option<Arc<str>>> {
        self.message
    }
}

/// The editors' state, kept apart from their rows.
#[derive(Default)]
pub struct ExtStore {
    items: PerItem<ExtState>,
}

impl ExtStore {
    fn state(&self, w: &mut World, item: ItemId, def: &ExtensionsDef) -> Rc<ExtState> {
        let (record, schema) = (def.record, def.schema);
        let (dropdown, field) = match &def.scope {
            Scope::Editor => (false, None),
            Scope::Dropdown { field } => (true, field.clone()),
        };
        self.items.get_or_make(w, item, |w| ExtState {
            record: w.signal(record),
            record_name: w.signal(None),
            lookup: w.own_sub(),
            chosen: w.signal(schema),
            draft: w.signal(Map::new()),
            undo: w.signal(None),
            message: w.signal(None),
            waiting: w.signal(false),
            retry: RefCell::new(None),
            can_retry: w.signal(false),
            schema_form: Rc::new(schema::FormState::new(w)),
            expecting: Cell::new(None),
            dropdown,
            field: w.signal(field),
            column: false,
        })
    }

    /// What an editor saves: its settings with the Record it shows and the schema chosen now
    /// (RX73).
    pub fn settings(&self, w: &World, item: ItemId, def: &ExtensionsDef) -> ExtensionsDef {
        match self.items.get(w, item) {
            Some(s) => {
                let scope = if s.dropdown {
                    Scope::Dropdown {
                        field: w.peek(s.field).flatten(),
                    }
                } else {
                    Scope::Editor
                };
                ExtensionsDef {
                    record: w.peek(s.record).flatten(),
                    schema: w.peek(s.chosen).flatten(),
                    scope,
                    sub: def.sub,
                }
            }
            None => def.clone(),
        }
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.items.forget(w, item);
    }
}

/// The fields of the rows.
#[derive(Clone, Copy)]
pub(crate) struct Cells {
    pub(crate) name: Option<FieldId>,
    pub(crate) schema: Option<FieldId>,
    pub(crate) values: Option<FieldId>,
}

impl Cells {
    /// The rows' fields, by their names in the Program's catalogue.
    pub(crate) fn of(w: &World) -> Cells {
        Cells {
            name: w.schema.id("name"),
            schema: w.schema.id("schema"),
            values: w.schema.id("schema_values"),
        }
    }

    /// What a subscription of schema rows asks for.
    pub(crate) fn demand(&self) -> SubDemand {
        SubDemand {
            live: true,
            window: 0..256,
            fields: [self.name, self.schema, self.values]
                .into_iter()
                .flatten()
                .collect(),
            keys_only: false,
        }
    }
}

/// The builder of an Extension Editor.
pub fn editor(def: ExtensionsDef, store: Rc<ExtStore>) -> Builder {
    Rc::new(move |w: &mut World, item, root| build(w, item, root, &def, &store))
}

fn build(w: &mut World, item: ItemId, root: NodeIdx, def: &ExtensionsDef, store: &Rc<ExtStore>) {
    let st = store.state(w, item, def);
    let sub = def.sub;
    let cells = Cells::of(w);
    let demand = cells.demand();
    let (s0, d0) = (st.clone(), demand.clone());
    w.effect(move |w| {
        let record = w.get(s0.record);
        let d = d0.clone();
        w.untrack(|w| w.open_query(item, sub, RecordQuery::Extensions { record }.to_query(), d));
    });
    let scroll = w.node(
        root,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .scroll_y(),
        kit::castle_visual(),
    );
    let col = w.node(
        scroll,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).pad(10.0),
        Visual::NONE,
    );
    let heading = if st.dropdown {
        "Dropdown Sand"
    } else {
        "Extension Editor"
    };
    let h = w.label(
        col,
        LayoutStyle::default(),
        kit::text(kit::TITLE, kit::INK),
        heading,
    );
    w.semantics(
        h,
        Semantics {
            role: Role::Label,
            name: Some(heading.into()),
            ..Default::default()
        },
    );
    let head = w.schema.id("head");
    let s0 = st.clone();
    kit::line_when_said(w, col, 14.0, kit::INK, "Record", false, move |w| {
        let Some(record) = w.get(s0.record) else {
            return Arc::from("");
        };
        let picked = w.get(s0.record_name);
        let title = head
            .map(|f| w.cell(record, f).display())
            .filter(|t| !t.trim().is_empty())
            .or(picked);
        Arc::from(format!(
            "Record: {}",
            title.as_deref().unwrap_or("Selected Record")
        ))
    });
    let bar = record_row(w, item, col, &st);
    let s1 = st.clone();
    kit::button(w, bar, "New schema", move |w| {
        if w.peek(s1.draft).is_some_and(|d| !d.is_empty()) || s1.schema_form.edited() {
            w.set(s1.message, Some(Arc::from(schema::UNSAVED)));
            return;
        }
        w.set(s1.message, None);
        s1.schema_form.start(w, schema::Draft::new());
    });
    let s2 = st.clone();
    kit::button(w, bar, "Reload", move |w| {
        if w.peek(s2.draft).is_some_and(|d| !d.is_empty()) {
            w.set(
                s2.message,
                Some(Arc::from("Discard your draft before reloading")),
            );
            return;
        }
        w.set(s2.message, None);
        let record = w.peek(s2.record).flatten();
        w.subscribe(
            sub,
            RecordQuery::Extensions { record }.to_query(),
            demand.clone(),
        );
    });
    let s3 = st.clone();
    kit::line_when_said(w, col, 12.0, kit::MUTED, "status", true, move |w| {
        let message = w.get(s3.message);
        let _ = w.sub_keys(sub);
        if let Some(m) = message {
            return m;
        }
        match w.store.subs.get(&sub) {
            Some(s) if s.closed.is_some() => s.closed.clone().unwrap_or_default(),
            Some(s) if s.rev == 0 => Arc::from("Loading schemas and fields…"),
            _ => Arc::from(""),
        }
    });
    let s0 = st.clone();
    kit::line_when_said(w, col, 14.0, kit::INK, "Record hint", false, move |w| {
        Arc::from(
            if w.get(s0.record).is_none() && w.get(s0.chosen).is_some() {
                NO_RECORD
            } else {
                ""
            },
        )
    });
    let body = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let s4 = st.clone();
    let row_of = w.memo(move |w| {
        let id = w.get(s4.chosen)?;
        let keys = w.sub_keys(sub);
        let records: Vec<RecordId> = keys
            .iter()
            .map(|k| w.sub_record(sub, *k).unwrap_or(*k))
            .collect();
        records.into_iter().find(|r| {
            cells
                .schema
                .and_then(|f| schema_of(&w.cell(*r, f)))
                .is_some_and(|s| s.id == id)
        })
    });
    let s5 = st.clone();
    w.effect(move |w| {
        let editing = w.get(s5.schema_form.open);
        let _ = w.get(s5.schema_form.opened);
        let chosen = w.get(s5.chosen);
        let row = w.read(row_of);
        w.untrack(|w| {
            if editing {
                let s = s5.clone();
                let done: schema::OnDone = Rc::new(move |w: &mut World, done| {
                    if let schema::Done::Saved(Some(id)) = done {
                        s.expecting.set(Some(id));
                        w.set(s.chosen, Some(id));
                    }
                });
                schema::form(w, body, &s5.schema_form, s5.message, done);
                return;
            }
            match (chosen, row) {
                (None, _) => list(w, item, body, sub, cells, &s5),
                (Some(_), Some(r)) => {
                    s5.expecting.set(None);
                    form(w, item, body, r, cells, &s5);
                }
                (Some(_), None) if s5.expecting.get() == chosen => {
                    kit::label(
                        w,
                        body,
                        kit::SMALL,
                        kit::MUTED,
                        "Loading schemas and fields…",
                    );
                }
                (Some(_), None) if w.store.subs.get(&sub).is_some_and(|s| s.rev > 0) => {
                    kit::label(
                        w,
                        body,
                        kit::SMALL,
                        kit::DANGER,
                        "Schema unavailable; reload or choose another schema.",
                    );
                    let s = s5.clone();
                    kit::button(w, body, "Choose schema", move |w| w.set(s.chosen, None));
                }
                (Some(_), None) => {}
            }
        });
    });
}

/// Shown while the editor has no Record (RX22).
pub const NO_RECORD: &str = "Open a Record to enter values. Schemas are reusable across Records.";
/// A typed reference is at most this many bytes (RX20).
pub const REFERENCE_BYTES: usize = 200;

/// Makes `record` the editor's Record (RX20, RX21): the undo step goes, and the query is issued
/// again for it. Refused over a draft of values or an edited schema form.
fn set_record(
    w: &mut World,
    st: &Rc<ExtState>,
    record: Option<RecordId>,
    name: Option<Arc<str>>,
    over_draft: &'static str,
) -> bool {
    if w.peek(st.draft).is_some_and(|d| !d.is_empty()) {
        w.set(st.message, Some(Arc::from(over_draft)));
        return false;
    }
    if st.schema_form.edited() {
        w.set(st.message, Some(Arc::from(schema::UNSAVED)));
        return false;
    }
    if w.peek(st.schema_form.open) == Some(true) {
        st.schema_form.close(w);
    }
    w.set(st.undo, None);
    w.set(st.message, None);
    w.set(st.record_name, name);
    w.set(st.record, record);
    true
}

/// The Record's row (RX7, RX20, RX21): "Record reference (optional)" with "Open Record", and
/// "Browse Records".
fn record_row(w: &mut World, item: ItemId, parent: NodeIdx, st: &Rc<ExtState>) -> NodeIdx {
    kit::label(
        w,
        parent,
        kit::SMALL,
        kit::INK,
        "Record reference (optional)",
    );
    let reference = kit::input(w, parent, "Record reference (optional)", TEXT_MAX);
    let row = w.node(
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
    );
    w.rows.handlers.entry(reference).or_default().tooltip =
        Some("Record reference (optional)".into());
    let lookup = st.lookup;
    let fields: Arc<[FieldId]> = ["head", "slug"]
        .iter()
        .filter_map(|n| w.schema.id(n))
        .collect();
    let demand = SubDemand {
        live: true,
        window: 0..1,
        fields,
        keys_only: false,
    };
    let s = st.clone();
    let open = Rc::new(move |w: &mut World| {
        let text = kit::field_text(w, reference);
        if text.len() > REFERENCE_BYTES || text.contains('\0') {
            w.set(
                s.message,
                Some(Arc::from(
                    "Choose a Record from the list or enter its reference",
                )),
            );
            return;
        }
        if text.is_empty() {
            set_record(
                w,
                &s,
                None,
                None,
                "Apply or discard your draft before changing Records",
            );
            return;
        }
        if w.peek(s.draft).is_some_and(|d| !d.is_empty()) {
            w.set(
                s.message,
                Some(Arc::from(
                    "Apply or discard your draft before changing Records",
                )),
            );
            return;
        }
        w.set(s.message, Some(Arc::from("Finding the Record…")));
        w.unsubscribe(lookup);
        w.open_query(
            item,
            lookup,
            RecordQuery::Reference { text: text.into() }.to_query(),
            demand.clone(),
        );
    });
    let o = open.clone();
    kit::button(w, row, "Open Record", move |w| o(w));
    kit::on_submit(w, reference, move |w| open(w));
    let head = w.schema.id("head");
    let s = st.clone();
    w.effect(move |w| {
        let keys = w.sub_keys(lookup);
        let answered = w
            .store
            .subs
            .get(&lookup)
            .is_some_and(|s| s.rev > 0 || s.closed.is_some());
        if !answered {
            return;
        }
        let found = keys.first().map(|k| w.sub_record(lookup, *k).unwrap_or(*k));
        w.untrack(|w| {
            match found {
                Some(record) => {
                    let name = head
                        .map(|f| w.store.peek(record, f).display())
                        .filter(|t| !t.trim().is_empty());
                    set_record(
                        w,
                        &s,
                        Some(record),
                        name,
                        "Apply or discard your draft before changing Records",
                    );
                }
                None => w.set(s.message, Some(Arc::from("This Record is unavailable"))),
            }
            w.unsubscribe(lookup);
        });
    });
    let s = st.clone();
    crate::pick::button(
        w,
        row,
        "Browse Records",
        crate::queries::Pick::Records,
        Rc::new(move |w: &mut World, record, name: Arc<str>| {
            set_record(
                w,
                &s,
                Some(record),
                Some(name),
                "Save or discard your draft first",
            );
        }),
    );
    row
}

/// "Edit schema" (RX55): the schema form on the saved schema of row `row`.
fn edit_schema(w: &mut World, st: &Rc<ExtState>, row: RecordId, cells: Cells) {
    if w.peek(st.draft).is_some_and(|d| !d.is_empty()) || st.schema_form.edited() {
        w.set(st.message, Some(Arc::from(schema::UNSAVED)));
        return;
    }
    let Some(sch) = cells.schema.and_then(|f| schema_of(&w.store.peek(row, f))) else {
        w.set(st.message, Some(Arc::from("Schema unavailable")));
        return;
    };
    if !sch.editable {
        w.set(st.message, Some(Arc::from("This schema is read only")));
        return;
    }
    let name = cells
        .name
        .map(|f| w.store.peek(row, f).display().to_string())
        .unwrap_or_default();
    w.set(st.message, None);
    st.schema_form.start(w, schema::Draft::of(&sch, &name));
}

/// The schemas to choose from (RX23–RX26): a filter that narrows as it is typed (RX23 changed), one
/// continuous list (RX25 changed).
fn list(w: &mut World, item: ItemId, parent: NodeIdx, sub: SubId, cells: Cells, st: &Rc<ExtState>) {
    let top = kit::column(w, parent, 0.0);
    kit::label(
        w,
        top,
        kit::BODY,
        kit::INK,
        "Choose a reusable schema. A Record can use several schemas.",
    );
    let filter = look::field(w, top, "Find schema", "", TEXT_MAX);
    let query = look::filter_text(w, filter);
    let matching: Memo<Rc<[RecordId]>> = w.memo(move |w| {
        let text = w.read(query);
        let keys = w.sub_keys(sub);
        let records: Vec<RecordId> = keys
            .iter()
            .map(|k| w.sub_record(sub, *k).unwrap_or(*k))
            .collect();
        records
            .into_iter()
            .filter(|r| {
                text.is_empty()
                    || cells
                        .name
                        .is_some_and(|f| w.cell(*r, f).display().to_lowercase().contains(&text))
            })
            .collect()
    });
    kit::line_when_said(
        w,
        parent,
        14.0,
        kit::INK,
        "Schemas status",
        true,
        move |w| {
            Arc::from(if w.read(matching).is_empty() {
                "No saved schemas match. Create a schema to define your fields and choices."
            } else {
                ""
            })
        },
    );
    let s = st.clone();
    let rows: lince_content::list::RowBuilder =
        Rc::new(move |w: &mut World, list: NodeIdx, index| {
            let record = w.memo(move |w| {
                let i = w.get(index) as usize;
                w.read(matching).get(i).copied()
            });
            let row = w.owner_node(
                list,
                NodeKind::Box,
                LayoutStyle::wrap()
                    .w(Sizing::Fill(1.0))
                    .min_h(look::BUTTON_MIN_H)
                    .gaps(look::ROW_GAP[0], look::ROW_GAP[1])
                    .align(
                        lince_content::style::Align::Start,
                        lince_content::style::Align::Centre,
                    ),
                Visual::NONE,
            );
            let name = w.bound_label(
                row,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(look::BODY, look::INK),
                move |w| {
                    w.read(record)
                        .and_then(|r| cells.name.map(|f| w.cell(r, f).display()))
                        .unwrap_or_default()
                },
            );
            w.semantics(
                name,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
            if s.dropdown {
                let fields = look::wrap_row(w, row);
                let s2 = s.clone();
                w.effect(move |w| {
                    let Some(r) = w.read(record) else { return };
                    let Some(sch) = cells.schema.and_then(|f| schema_of(&w.cell(r, f))) else {
                        return;
                    };
                    w.untrack(|w| {
                        for f in sch
                            .fields
                            .iter()
                            .filter(|f| !f.archived && f.kind.has_choices())
                        {
                            let (s3, id, field) =
                                (s2.clone(), sch.id, Arc::<str>::from(f.id.as_str()));
                            kit::button(
                                w,
                                fields,
                                &format!("{} · {}", f.name, f.kind.label()),
                                move |w| {
                                    if w.peek(s3.draft).is_some_and(|d| !d.is_empty()) {
                                        w.set(
                                            s3.message,
                                            Some(Arc::from("Apply or discard your draft first")),
                                        );
                                        return;
                                    }
                                    w.set(s3.message, None);
                                    w.set(s3.field, Some(field.clone()));
                                    w.set(s3.chosen, Some(id));
                                },
                            );
                        }
                    });
                });
                return row;
            }
            let s2 = s.clone();
            kit::text_button(
                w,
                row,
                look::button_layout(),
                look::text(look::SMALL, kit::ACCENT),
                move |w| {
                    let attached = w
                        .read(record)
                        .and_then(|r| cells.values.and_then(|f| values_of(&w.cell(r, f))))
                        .is_some_and(|v| v.attached);
                    Arc::from(if attached {
                        "Edit Record values"
                    } else {
                        "Use this schema"
                    })
                },
                move |w| {
                    let Some(r) = w.untrack(|w| w.read(record)) else {
                        return;
                    };
                    let id = cells
                        .schema
                        .and_then(|f| schema_of(&w.store.peek(r, f)))
                        .map(|s| s.id);
                    if w.peek(s2.draft).is_some_and(|d| !d.is_empty()) {
                        w.set(
                            s2.message,
                            Some(Arc::from("Apply or discard your draft first")),
                        );
                        return;
                    }
                    w.set(s2.message, None);
                    w.set(s2.chosen, id);
                },
            );
            let editable = w.memo(move |w| {
                w.read(record)
                    .and_then(|r| cells.schema.and_then(|f| schema_of(&w.cell(r, f))))
                    .is_some_and(|s| s.editable)
            });
            let holder = w.node(row, NodeKind::Box, LayoutStyle::row(), Visual::NONE);
            let s3 = s.clone();
            w.effect(move |w| {
                if !w.read(editable) {
                    return;
                }
                let s4 = s3.clone();
                w.untrack(|w| {
                    kit::button(w, holder, "Edit schema", move |w| {
                        if let Some(r) = w.untrack(|w| w.read(record)) {
                            edit_schema(w, &s4, r, cells);
                        }
                    });
                });
            });
            row
        });
    let mut ll = LayoutStyle::column()
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fixed(420.0));
    ll.max[1] = 420.0;
    // A schema can offer several field buttons. Measure each row after
    // wrapping instead of allocating one fixed line for all of them.
    let row_h = dropdown::row_height(w, item);
    let l = w.list(
        parent,
        ll,
        Visual::NONE,
        ListDef {
            count: 0,
            row_h,
            estimate: Some(&|_| row_h),
        },
        rows,
    );
    w.semantics(
        l,
        Semantics {
            role: Role::List,
            name: Some("Schemas".into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let n = w.read(matching).len() as u32;
        w.untrack(|w| w.set_list_count(l, n));
    });
    // Filtering is live. Search and Enter move to the matches without
    // activating a schema or changing the draft.
    let search = move |w: &mut World| {
        if w.read(matching).is_empty() {
            w.focus_field(filter);
            return;
        }
        w.list_scroll_to(l, 0);
        let first = w
            .lists
            .get(&l)
            .and_then(|list| list.rows.get(&0))
            .map(|r| r.root);
        if let Some(target) = first.and_then(|root| w.focus_order_under(root).first().copied()) {
            w.set_focus(Some(target));
            w.reveal_after_layout(target);
        } else {
            w.reveal_after_layout(l);
        }
    };
    look::on_submit(w, filter, search);
    let button = kit::boxed_button(w, top, "Search", search);
    w.set_layout(
        button,
        look::button_size(LayoutStyle::row().w(Sizing::Fill(1.0))).align(
            lince_content::style::Align::Start,
            lince_content::style::Align::Centre,
        ),
    );
}

/// The chosen schema's values for the Record (RX31–RX49); for a card's column (RX70), its one
/// field's control, the preview and the apply buttons.
pub(crate) fn form(
    w: &mut World,
    item: ItemId,
    parent: NodeIdx,
    row: RecordId,
    cells: Cells,
    st: &Rc<ExtState>,
) {
    let (Some(sf), Some(vf)) = (cells.schema, cells.values) else {
        return;
    };
    let schema: Memo<Option<Schema>> = w.memo(move |w| schema_of(&w.cell(row, sf)));
    let values: Memo<Option<Values>> = w.memo(move |w| values_of(&w.cell(row, vf)));
    let name = cells.name;
    let writable = w.memo(move |w| st_record(w, values).is_some_and(|v| v.writable));
    let attached = w.memo(move |w| w.read(values).is_some_and(|v| v.attached));
    if !st.column {
        let h = w.bound_label(
            parent,
            LayoutStyle::default(),
            kit::text(kit::LEAD, kit::INK),
            move |w| name.map(|f| w.cell(row, f).display()).unwrap_or_default(),
        );
        w.semantics(
            h,
            Semantics {
                role: Role::Label,
                name: Some("Schema".into()),
                ..Default::default()
            },
        );
        let hint = w.bound_label(
            parent,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            kit::text(kit::SMALL, kit::MUTED),
            move |w| {
                Arc::from(if w.read(values).is_some() && !w.read(attached) {
                    "Apply to attach this schema to the Record. Its other schemas are kept."
                } else {
                    ""
                })
            },
        );
        w.semantics(
            hint,
            Semantics {
                role: Role::Label,
                name: Some("Schema hint".into()),
                ..Default::default()
            },
        );
    }
    let fields_box = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(8.0),
        Visual::NONE,
    );
    let s = st.clone();
    w.effect(move |w| {
        let sch = w.read(schema);
        let can = w.read(writable);
        let only = if s.dropdown || s.column {
            Some(w.get(s.field))
        } else {
            None
        };
        let Some(sch) = sch else { return };
        w.untrack(|w| {
            if let Some(field) = &only
                && !sch.fields.iter().any(|f| {
                    !f.archived
                        && (s.column || f.kind.has_choices())
                        && field.as_deref() == Some(f.id.as_str())
                })
            {
                kit::label(w, fields_box, kit::SMALL, kit::DANGER, "Field unavailable");
                return;
            }
            for f in sch
                .fields
                .iter()
                .filter(|f| {
                    only.as_ref()
                        .is_none_or(|field| field.as_deref() == Some(f.id.as_str()))
                })
                .cloned()
            {
                let current = current_of(w, &s, values, &f.id);
                if f.archived && !holds(current.as_ref()) {
                    continue;
                }
                if can && !f.archived {
                    control(w, fields_box, item, &s, values, f);
                } else {
                    let label = if f.archived {
                        format!("{} (archived)", f.name)
                    } else {
                        f.name.clone()
                    };
                    let id = f.id.clone();
                    let s2 = s.clone();
                    kit::value_label(
                        w,
                        fields_box,
                        LayoutStyle::default().w(Sizing::Fill(1.0)),
                        14.0,
                        kit::INK,
                        &label.clone(),
                        move |w| {
                            Arc::from(format!(
                                "{label}: {}",
                                shown(&f, current_of(w, &s2, values, &id).as_ref())
                            ))
                        },
                    );
                }
            }
        });
    });
    let s = st.clone();
    let preview = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(2.0),
        Visual::NONE,
    );
    w.effect(move |w| {
        let Some(sch) = w.read(schema) else { return };
        let before = w.read(values).map(|v| v.fields).unwrap_or_default();
        let draft = w.get(s.draft);
        let only = if s.column { w.get(s.field) } else { None };
        let mut lines = Vec::new();
        for f in sch.fields.iter().filter(|f| {
            matches!(f.kind, Kind::Single | Kind::Multiple)
                && only.as_deref().is_none_or(|id| id == f.id)
        }) {
            let was = chosen(before.get(&f.id));
            let now = if draft.contains_key(&f.id) {
                chosen(draft.get(&f.id))
            } else {
                was.clone()
            };
            for c in &f.choices {
                let (a, b) = (was.contains(&c.id), now.contains(&c.id));
                let kind = match (a, b) {
                    (false, true) => "Apply if missing",
                    (true, true) => "Keep or restore",
                    (true, false) => "Remove if created by this selection",
                    (false, false) => continue,
                };
                for p in &c.presets {
                    lines.push(format!("{kind}: {}", p.line()));
                }
            }
        }
        if lines.is_empty() {
            return;
        }
        w.untrack(|w| {
            kit::label(
                w,
                preview,
                kit::SMALL,
                kit::MUTED,
                "Preset assertion preview · Manual assertions are preserved.",
            );
            for l in lines {
                kit::label(w, preview, kit::SMALL, kit::INK, &l);
            }
        });
    });
    let commands = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0),
        Visual::NONE,
    );
    let s = st.clone();
    w.effect(move |w| {
        let can = w.read(writable);
        let has_undo = w.get(s.undo).is_some();
        let can_retry = w.get(s.can_retry);
        let is_attached = w.read(attached);
        let editable = w.read(schema).is_some_and(|s| s.editable);
        w.untrack(|w| {
            let r = kit::row(w, commands, 8.0);
            if !can {
                kit::label(w, r, kit::SMALL, kit::MUTED, "Read only");
            } else {
                let s2 = s.clone();
                kit::button(w, r, "Apply values and assertions", move |w| {
                    apply(w, &s2, row, vf, schema, values, false)
                });
                let s2 = s.clone();
                kit::button(w, r, "Discard draft", move |w| {
                    w.set(s2.draft, Map::new());
                    *s2.retry.borrow_mut() = None;
                    w.set(s2.can_retry, false);
                    w.set(s2.message, Some(Arc::from("Draft discarded")));
                });
                if can_retry {
                    let s2 = s.clone();
                    kit::button(w, r, "Retry same change", move |w| {
                        if w.peek(s2.waiting).unwrap_or(false) {
                            return;
                        }
                        let again = s2.retry.borrow().clone();
                        if let Some(c) = again {
                            write(w, &s2, c.row, c.field, c.next, c.before, c.done);
                        }
                    });
                }
                if has_undo {
                    let s2 = s.clone();
                    kit::button(w, r, "Undo last change", move |w| {
                        undo(w, &s2, row, vf, schema, values)
                    });
                }
            }
            if s.column {
                return;
            }
            let r2 = kit::row(w, commands, 8.0);
            if can && is_attached {
                let s2 = s.clone();
                kit::button(
                    w,
                    r2,
                    "Hide schema and remove its managed assertions",
                    move |w| apply(w, &s2, row, vf, schema, values, true),
                );
            }
            let s2 = s.clone();
            kit::button(w, r2, "Choose schema or field", move |w| {
                if w.peek(s2.waiting).unwrap_or(false)
                    || w.peek(s2.draft).is_some_and(|d| !d.is_empty())
                {
                    return;
                }
                w.set(s2.field, None);
                w.set(s2.chosen, None);
            });
            if editable {
                let s2 = s.clone();
                kit::button(w, r2, "Edit schema", move |w| {
                    edit_schema(w, &s2, row, cells)
                });
            }
        });
    });
}

/// The values, when the editor has a Record.
fn st_record(w: &mut World, values: Memo<Option<Values>>) -> Option<Values> {
    w.read(values)
}

/// A field's value as the editor shows it: the draft's, else the Record's.
fn current_of(w: &mut World, st: &ExtState, values: Memo<Option<Values>>, id: &str) -> Option<J> {
    let d = w.get(st.draft);
    if let Some(v) = d.get(id) {
        return Some(v.clone());
    }
    w.read(values).and_then(|v| v.fields.get(id).cloned())
}

/// Sets a field's draft value; a value equal to the Record's leaves the draft.
fn set_draft(w: &mut World, st: &ExtState, values: Memo<Option<Values>>, id: &str, v: J) {
    let record = w
        .untrack(|w| w.read(values))
        .and_then(|vs| vs.fields.get(id).cloned());
    let mut d = w.peek(st.draft).unwrap_or_default();
    let same = record.as_ref() == Some(&v) || (!holds(record.as_ref()) && !holds(Some(&v)));
    if same {
        d.remove(id);
    } else {
        d.insert(id.to_string(), v);
    }
    w.set_always(st.draft, d);
}

/// One field's control (RX33–RX39).
fn control(
    w: &mut World,
    parent: NodeIdx,
    item: ItemId,
    st: &Rc<ExtState>,
    values: Memo<Option<Values>>,
    f: Field,
) {
    let col = kit::column(w, parent, 4.0);
    let id: Arc<str> = Arc::from(f.id.as_str());
    match f.kind {
        Kind::Text | Kind::Number => {
            w.label(
                col,
                LayoutStyle::default(),
                kit::text(kit::SMALL, kit::MUTED),
                &f.name,
            );
            let input = kit::input(w, col, &f.name, TEXT_MAX);
            w.rows.handlers.entry(input).or_default().tooltip = Some(f.name.as_str().into());
            let start = w.untrack(|w| current_of(w, st, values, &id));
            w.set_field_text(
                input,
                &match start {
                    Some(J::String(s)) => s,
                    Some(J::Number(n)) => n.to_string(),
                    _ => String::new(),
                },
            );
            let (s, i2) = (st.clone(), id.clone());
            w.effect(move |w| {
                let Some((t, _)) = w.field_value(input) else {
                    return;
                };
                w.untrack(|w| set_draft(w, &s, values, &i2, J::String(t.to_string())));
            });
            let (s, i3) = (st.clone(), id.clone());
            w.effect(move |w| {
                let d = w.get(s.draft);
                let rec = w.read(values).and_then(|v| v.fields.get(&*i3).cloned());
                if !d.contains_key(&*i3) {
                    let t = match rec {
                        Some(J::String(s)) => s,
                        Some(J::Number(n)) => n.to_string(),
                        _ => String::new(),
                    };
                    w.untrack(|w| {
                        if w.field_text(input) != Some(t.as_str()) {
                            w.set_field_text(input, &t);
                        }
                    });
                }
            });
            clear_button(w, col, st, values, &id, J::String(String::new()));
        }
        Kind::Checkbox => {
            let (s, i2, name) = (st.clone(), id.clone(), f.name.clone());
            let s3 = st.clone();
            let i3 = id.clone();
            let b = kit::text_button(
                w,
                col,
                LayoutStyle::default(),
                kit::text(kit::BODY, kit::INK),
                move |w| {
                    let on = current_of(w, &s3, values, &i3)
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    Arc::from(format!("{} {name}", if on { "☑" } else { "☐" }))
                },
                move |w| {
                    let on = w
                        .untrack(|w| current_of(w, &s, values, &i2))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    set_draft(w, &s, values, &i2, J::Bool(!on));
                },
            );
            let (s4, i4, n4) = (st.clone(), id.clone(), f.name.clone());
            w.effect(move |w| {
                let on = current_of(w, &s4, values, &i4)
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                w.semantics(
                    b,
                    Semantics {
                        role: Role::CheckBox,
                        name: Some(n4.as_str().into()),
                        checked: Some(on),
                        ..Default::default()
                    },
                );
            });
            clear_button(w, col, st, values, &id, J::Null);
        }
        Kind::Single | Kind::Multiple => choices(w, col, item, st, values, f),
    }
}

/// "Clear value" after a field that holds a value (RX39).
fn clear_button(
    w: &mut World,
    parent: NodeIdx,
    st: &Rc<ExtState>,
    values: Memo<Option<Values>>,
    id: &Arc<str>,
    empty: J,
) {
    let holder = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let (s, i) = (st.clone(), id.clone());
    w.effect(move |w| {
        if !holds(current_of(w, &s, values, &i).as_ref()) {
            return;
        }
        let (s2, i2, e) = (s.clone(), i.clone(), empty.clone());
        w.untrack(|w| {
            kit::button(w, holder, "Clear value", move |w| {
                set_draft(w, &s2, values, &i2, e.clone())
            });
        });
    });
}

/// A choice field: a button naming the chosen choices that opens a menu of them (RX35–RX38).
fn choices(
    w: &mut World,
    parent: NodeIdx,
    _item: ItemId,
    st: &Rc<ExtState>,
    values: Memo<Option<Values>>,
    f: Field,
) {
    let f = Rc::new(f);
    let open: Rc<Cell<Option<ItemId>>> = Rc::default();
    let (s, f2) = (st.clone(), f.clone());
    let value = w.memo(move |w| -> Arc<str> {
        choice_text(&f2, current_of(w, &s, values, &f2.id).as_ref()).into()
    });
    let name = f.name.clone();
    let (s, f3, o) = (st.clone(), f.clone(), open.clone());
    let button = Rc::new(Cell::new(lince_content::rows::NIL));
    let b2 = button.clone();
    let b = kit::text_button(
        w,
        parent,
        look::button_layout().w(Sizing::Fill(1.0)),
        look::text(look::BODY, look::INK),
        move |w| format!("{name}: {}", w.read(value)).into(),
        move |w| {
            if let Some(p) = o.take() {
                popup::close(w, p);
                return;
            }
            let (s2, f4, o2) = (s.clone(), f3.clone(), o.clone());
            let build: Builder = Rc::new(move |w: &mut World, item, root| {
                menu(w, item, root, &s2, values, &f4, &o2)
            });
            let o3 = o.clone();
            let b3 = b2.clone();
            let on_close: popup::OnClose = Rc::new(move |w: &mut World| {
                o3.set(None);
                let b = b3.get();
                if w.rows.is_live(b) {
                    dropdown::set_expanded(w, b, false);
                    w.set_focus(Some(b));
                }
            });
            let p = popup::open(
                w,
                b2.get(),
                PopupDef {
                    title: format!("{} choices", f3.name),
                    size: [320.0, 340.0],
                    side: PopupSide::Below,
                    layer: layer::MENU,
                },
                build,
                Some(on_close),
            );
            o.set(p);
            dropdown::set_expanded(w, b2.get(), p.is_some());
        },
    );
    button.set(b);
    w.set_visual(b, look::control_visual());
    dropdown::bind_combo_box(w, b, &f.name, value);
    let o4 = open.clone();
    w.on_cleanup(move |w| {
        if let Some(p) = o4.take() {
            popup::close(w, p);
        }
    });
}

/// A choice field's menu (RX36–RX37): a filter that narrows as it is typed, "Clear selection", and
/// the choices in one continuous list; archived ones only while chosen.
fn menu(
    w: &mut World,
    item: ItemId,
    root: NodeIdx,
    st: &Rc<ExtState>,
    values: Memo<Option<Values>>,
    f: &Rc<Field>,
    open: &Rc<Cell<Option<ItemId>>>,
) {
    let col = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(8.0)
            .gap(6.0)
            .clip(),
        kit::popup_visual(),
    );
    let filter = look::field(w, col, "Find choice", "", 160);
    let (s, f2) = (st.clone(), f.clone());
    kit::button(w, col, "Clear selection", move |w| {
        set_draft(
            w,
            &s,
            values,
            &f2.id,
            if f2.kind == Kind::Multiple {
                J::Array(Vec::new())
            } else {
                J::Null
            },
        )
    });
    let (s, f3) = (st.clone(), f.clone());
    let query = look::filter_text(w, filter);
    let shown: Memo<Rc<[usize]>> = w.memo(move |w| {
        let text = w.read(query);
        let now = chosen(current_of(w, &s, values, &f3.id).as_ref());
        f3.choices
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                (!c.archived || now.contains(&c.id))
                    && (text.is_empty() || c.name.to_lowercase().contains(&text))
            })
            .map(|(i, _)| i)
            .collect()
    });
    let none = w.bound_label(
        col,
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
    let row_h = dropdown::row_height(w, item);
    let (s, f4, o) = (st.clone(), f.clone(), open.clone());
    let rows: lince_content::list::RowBuilder =
        Rc::new(move |w: &mut World, list: NodeIdx, index| {
            let at = w.memo(move |w| {
                let i = w.get(index) as usize;
                w.read(shown).get(i).copied()
            });
            let (s2, f5) = (s.clone(), f4.clone());
            let label = move |w: &mut World| -> (Arc<str>, bool) {
                let Some(i) = w.read(at) else {
                    return ("".into(), false);
                };
                let c = &f5.choices[i];
                let on = chosen(current_of(w, &s2, values, &f5.id).as_ref()).contains(&c.id);
                let mark = if on { "✓" } else { "○" };
                let suffix = if c.archived { " (archived)" } else { "" };
                (format!("{mark} {}{suffix}", c.name).into(), on)
            };
            let (s3, f6, o2) = (s.clone(), f4.clone(), o.clone());
            dropdown::picker_row(w, list, row_h, label, move |w| {
                let Some(i) = w.untrack(|w| w.read(at)) else {
                    return;
                };
                let c = f6.choices[i].id.clone();
                let mut now = chosen(w.untrack(|w| current_of(w, &s3, values, &f6.id)).as_ref());
                if f6.kind == Kind::Single {
                    set_draft(w, &s3, values, &f6.id, J::String(c));
                    if let Some(p) = o2.take() {
                        popup::close(w, p);
                    }
                } else {
                    if let Some(k) = now.iter().position(|x| *x == c) {
                        now.remove(k);
                    } else {
                        now.push(c);
                    }
                    set_draft(
                        w,
                        &s3,
                        values,
                        &f6.id,
                        J::Array(now.into_iter().map(J::String).collect()),
                    );
                }
            })
        });
    let mut ll = LayoutStyle::column()
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fill(1.0));
    ll.max[1] = 240.0;
    let l = w.list(
        col,
        ll,
        Visual::NONE,
        ListDef {
            count: 0,
            row_h,
            estimate: None,
        },
        rows,
    );
    w.semantics(
        l,
        Semantics {
            role: Role::List,
            name: Some(format!("{} choices", f.name).into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let n = w.read(shown).len() as u32;
        w.untrack(|w| w.set_list_count(l, n));
    });
    let o3 = open.clone();
    popup::escape_closes(
        w,
        root,
        Rc::new(move |w: &mut World| {
            if let Some(p) = o3.take() {
                popup::close(w, p);
            }
        }),
    );
    w.set_focus(Some(filter));
}

/// Writes the pair's values: the draft over the Record's values (applying attaches the schema), or
/// the schema hidden with `remove` (RX46, RX49). Shown at once; a refusal brings the earlier values
/// back with its reason and keeps the draft (RX52).
fn apply(
    w: &mut World,
    st: &Rc<ExtState>,
    row: RecordId,
    vf: FieldId,
    schema: Memo<Option<Schema>>,
    values: Memo<Option<Values>>,
    remove: bool,
) {
    if w.peek(st.record).flatten().is_none() {
        w.set(
            st.message,
            Some(Arc::from("These fields are read only or unavailable")),
        );
        return;
    }
    let before = w.untrack(|w| w.read(values)).unwrap_or_default();
    let schema_revision = w.untrack(|w| w.read(schema)).map(|s| s.revision);
    let draft = w.peek(st.draft).unwrap_or_default();
    let mut fields = before.fields.clone();
    for (k, v) in &draft {
        fields.insert(k.clone(), v.clone());
    }
    let next = json!({ "attached": !remove, "revision": before.revision, "schema_revision": schema_revision, "writable": before.writable, "fields": fields, "remove": remove });
    write(
        w,
        st,
        row,
        vf,
        next,
        before,
        if remove {
            "Hidden values are kept. Manual assertions remain."
        } else {
            "Saved values and preset assertions"
        },
    );
}

/// "Undo last change": the values before it, the schema hidden again when it was not attached
/// (RX48).
fn undo(
    w: &mut World,
    st: &Rc<ExtState>,
    row: RecordId,
    vf: FieldId,
    schema: Memo<Option<Schema>>,
    values: Memo<Option<Values>>,
) {
    if w.peek(st.draft).is_some_and(|d| !d.is_empty()) {
        w.set(
            st.message,
            Some(Arc::from("Apply or discard your draft before undoing")),
        );
        return;
    }
    let Some((_, fields, was_attached)) = w.peek(st.undo).flatten() else {
        w.set(st.message, Some(Arc::from("Nothing to undo")));
        return;
    };
    let before = w.untrack(|w| w.read(values)).unwrap_or_default();
    let schema_revision = w.untrack(|w| w.read(schema)).map(|s| s.revision);
    let next = json!({ "attached": was_attached, "revision": before.revision, "schema_revision": schema_revision, "writable": before.writable, "fields": fields, "remove": !was_attached });
    w.set(st.undo, None);
    write(
        w,
        st,
        row,
        vf,
        next,
        before,
        "Saved values and preset assertions",
    );
}

fn write(
    w: &mut World,
    st: &Rc<ExtState>,
    row: RecordId,
    vf: FieldId,
    next: J,
    before: Values,
    done: &'static str,
) {
    let sent = w.peek(st.draft).unwrap_or_default();
    w.set(st.waiting, true);
    w.set(st.message, Some(Arc::from(kit::tr(kit::Tr::Saving))));
    let id = w.mutate(row, vf, Value::Text(Arc::from(next.to_string())));
    *st.retry.borrow_mut() = Some(Retry {
        row,
        field: vf,
        next,
        before: before.clone(),
        done,
    });
    w.set(st.can_retry, false);
    let s = st.clone();
    w.on_receipt(id, move |w, result| {
        w.set(s.waiting, false);
        w.set(s.can_retry, result.is_err());
        if result.is_ok() {
            *s.retry.borrow_mut() = None;
        }
        match result {
            Ok(()) => {
                if w.peek(s.draft).as_ref() == Some(&sent) {
                    w.set(s.draft, Map::new());
                }
                if let Some(id) = w.peek(s.chosen).flatten().or(s.column.then_some(0)) {
                    w.set(s.undo, Some((id, before.fields.clone(), before.attached)));
                }
                w.set(s.message, Some(Arc::from(done)));
            }
            Err(reason) => w.set(s.message, Some(reason)),
        }
    });
}
