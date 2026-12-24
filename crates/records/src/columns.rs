//! Extension columns (RX3, RX4, RX70–RX72): a field of a Record extension schema shown under
//! every card of an Area, for the card's Record.
//!
//! - **The Area's columns** are bindings, the backend's `schema:<schema uid>:<field id>`, kept in
//!   Content's `columns::Columns` (one signal per Area), which the Area's cards read: at most
//!   [`MAX`], none twice. "Add extension column…" ([`add_button`], the third of the Area's own
//!   buttons) opens a panel listing every schema's fields that are not archived (RX27); a choice
//!   adds the column and closes the panel (RX3). The panel also lists the Area's columns, each
//!   with its removal. Every change is said with [`COLUMNS_CHANGED`], which the Program saves with
//!   the Area and gives back with [`restore`].
//! - **A column** ([`column`], `lince_component_hosts::ExtensionColumn`) is the Extension Editor's form
//!   narrowed to one field (`ext::form`): the field's control, the preset preview and the apply
//!   buttons, or "Read only" (RX70). Its data is the card's own query of its Record's schemas
//!   (`RecordQuery::Extensions`), one per card whatever its columns, paused with the card; it is
//!   never part of the Area's query (RX72). Its draft and its undo step live apart from the
//!   card's rows, per card and binding, and go with the card.

use crate::ext::{self, Cells, ExtState};
use crate::kit;
use crate::queries::RecordQuery;
use lince_content::bus::{RecordId, SubId};
use lince_content::columns::Columns;
use lince_content::list::ListDef;
use lince_content::reactive::{Memo, RtExt, ScopeId};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::{ItemId, PopupSide, layer};
use lince_content::world::{Builder, World};
use lince_controls::popup::{self, PopupDef};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The Area's button, and its panel's title (RX3).
pub const ADD: &str = "Add extension column…";
pub const TITLE: &str = "Add extension column";
/// An Area has at most this many added columns (RX72).
pub const MAX: usize = 32;
pub const TOO_MANY: &str = "A template can have at most 32 columns";
pub const AREA_CLOSED: &str = "Area closed";
/// What a column says in place of its control (RX71).
pub const UNAVAILABLE: &str = "Schema unavailable or not attached. Open Extensions to attach it.";
pub const FIELD_UNAVAILABLE: &str = "Field unavailable";
/// The panel's size.
pub const SIZE: [f32; 2] = [420.0, 420.0];
const ROW_H: f32 = 28.0;

/// The event that says an Area's columns changed, emitted from the root scope: its payload is a
/// [`ColumnsChanged`]. The Program saves them with the Area.
pub const COLUMNS_CHANGED: &str = "extension-columns";

/// What [`COLUMNS_CHANGED`] carries: the Area's item and its columns as [`to_json`] writes them.
#[derive(Clone, Debug, PartialEq)]
pub struct ColumnsChanged {
    pub owner: ItemId,
    pub columns: Arc<str>,
}

/// The binding of field `field` of the schema whose Record is `schema` (the backend's
/// `nucleus::record_extension::column`).
pub fn binding(schema: &str, field: &str) -> String {
    format!("schema:{schema}:{field}")
}

/// The schema's identity and the field's id of a binding; none for text that is not one.
pub fn parts(binding: &str) -> Option<(&str, &str)> {
    let (schema, field) = binding.strip_prefix("schema:")?.split_once(':')?;
    let plain = |s: &str| {
        !s.is_empty()
            && s.len() <= 128
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    (plain(schema) && plain(field)).then_some((schema, field))
}

/// An Area's columns as saved: a JSON list of bindings.
pub fn to_json(columns: &[Arc<str>]) -> String {
    serde_json::Value::Array(
        columns
            .iter()
            .map(|c| serde_json::Value::String(c.to_string()))
            .collect(),
    )
    .to_string()
}

/// The columns of saved text: its bindings in order, at most [`MAX`], none twice; anything else
/// in it is left out.
pub fn from_json(saved: &str) -> Vec<Arc<str>> {
    let mut out: Vec<Arc<str>> = Vec::new();
    let Ok(serde_json::Value::Array(list)) = serde_json::from_str(saved) else {
        return out;
    };
    for b in list.iter().filter_map(serde_json::Value::as_str) {
        if out.len() < MAX && parts(b).is_some() && !out.iter().any(|c| &**c == b) {
            out.push(Arc::from(b));
        }
    }
    out
}

/// Gives the declared Area `area` its saved columns.
pub fn restore(w: &mut World, area: ItemId, saved: &str) {
    Columns::set(w, area, from_json(saved));
}

/// Sets the Area's columns and says so.
fn set(w: &mut World, area: ItemId, columns: Vec<Arc<str>>) {
    let saved: Arc<str> = to_json(&columns).into();
    Columns::set(w, area, columns);
    let (name, scope) = (w.rt.event_name(COLUMNS_CHANGED), w.rt.root());
    w.emit(
        scope,
        name,
        Rc::new(ColumnsChanged {
            owner: area,
            columns: saved,
        }),
    );
}

/// Adds `binding` to the Area's columns: one already there changes nothing (RX72).
fn add(w: &mut World, area: ItemId, binding: &str) -> Result<(), &'static str> {
    if !w.items.contains_key(&area) {
        return Err(AREA_CLOSED);
    }
    let signal = Columns::of(w, area);
    let mut columns: Vec<Arc<str>> = w.peek(signal).map(|c| c.to_vec()).unwrap_or_default();
    if columns.iter().any(|c| &**c == binding) {
        return Ok(());
    }
    if columns.len() >= MAX {
        return Err(TOO_MANY);
    }
    columns.push(Arc::from(binding));
    set(w, area, columns);
    Ok(())
}

/// Removes `binding` from the Area's columns.
fn remove(w: &mut World, area: ItemId, binding: &str) {
    let signal = Columns::of(w, area);
    let mut columns: Vec<Arc<str>> = w.peek(signal).map(|c| c.to_vec()).unwrap_or_default();
    let before = columns.len();
    columns.retain(|c| &**c != binding);
    if columns.len() != before {
        set(w, area, columns);
    }
}

/// What a card's columns keep apart from its rows: the subscription of its Record's schema rows,
/// and one editor state per binding.
struct Card {
    scope: ScopeId,
    record: RecordId,
    sub: SubId,
    states: RefCell<FxHashMap<Arc<str>, Rc<ExtState>>>,
}

/// The columns' state, per card.
#[derive(Default)]
pub struct ColumnStore {
    cards: RefCell<FxHashMap<ItemId, Rc<Card>>>,
}

impl ColumnStore {
    /// The subscription of `card`'s schema rows and the state of its column `binding`, made the
    /// first time under the card's kept scope: they go when the card does.
    fn state(
        self: &Rc<Self>,
        w: &mut World,
        card: ItemId,
        record: RecordId,
        binding: &str,
        field: &str,
    ) -> (SubId, Rc<ExtState>) {
        let found = self
            .cards
            .borrow()
            .get(&card)
            .filter(|c| c.record == record && w.rt.scope_alive(c.scope))
            .cloned();
        let c = match found {
            Some(c) => c,
            None => {
                if let Some(old) = self.cards.borrow_mut().remove(&card)
                    && w.rt.scope_alive(old.scope)
                {
                    w.unsubscribe(old.sub);
                    w.dispose(old.scope);
                }
                let parent = w.kept_scope(card);
                let scope = w.new_scope_in(parent);
                let c = Rc::new(Card {
                    scope,
                    record,
                    sub: w.own_sub(),
                    states: RefCell::default(),
                });
                self.cards.borrow_mut().insert(card, c.clone());
                let store = Rc::downgrade(self);
                w.within(scope, |w| {
                    w.on_cleanup(move |_| {
                        if let Some(store) = store.upgrade() {
                            let mut cards = store.cards.borrow_mut();
                            if cards.get(&card).is_some_and(|c| c.scope == scope) {
                                cards.remove(&card);
                            }
                        }
                    });
                });
                c
            }
        };
        if let Some(st) = c.states.borrow().get(binding) {
            return (c.sub, st.clone());
        }
        let st = Rc::new(w.within(c.scope, |w| ExtState::column(w, record, field)));
        c.states.borrow_mut().insert(Arc::from(binding), st.clone());
        (c.sub, st)
    }
}

/// What a column shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    Loading,
    /// The schema is gone, may not be read, or is not attached to the Record (RX71).
    Unavailable,
    /// The pair's row.
    Row(RecordId),
}

/// Builds the column `binding` of the card `card` for `record` under `cell` (RX70–RX72).
pub fn column(
    w: &mut World,
    cell: NodeIdx,
    card: ItemId,
    record: RecordId,
    binding: &str,
    store: &Rc<ColumnStore>,
) {
    let col = w.node(
        cell,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).pad(6.0).gap(4.0),
        Visual::NONE,
    );
    let Some((schema, field)) = parts(binding) else {
        kit::label(w, col, kit::SMALL, kit::DANGER, FIELD_UNAVAILABLE);
        return;
    };
    let (sub, st) = store.state(w, card, record, binding, field);
    let cells = Cells::of(w);
    w.open_query(
        card,
        sub,
        RecordQuery::Extensions {
            record: Some(record),
        }
        .to_query(),
        cells.demand(),
    );
    let schema: Arc<str> = Arc::from(schema);
    let shown: Memo<Shown> = w.memo(move |w| {
        let keys = w.sub_keys(sub);
        let answered = w
            .store
            .subs
            .get(&sub)
            .is_some_and(|s| s.rev > 0 || s.closed.is_some());
        let rows: Vec<RecordId> = keys
            .iter()
            .map(|k| w.sub_record(sub, *k).unwrap_or(*k))
            .collect();
        let row = rows.into_iter().find(|r| {
            cells
                .schema
                .and_then(|f| ext::schema_of(&w.cell(*r, f)))
                .is_some_and(|s| s.uid == *schema)
        });
        match row {
            Some(r)
                if cells
                    .values
                    .and_then(|f| ext::values_of(&w.cell(r, f)))
                    .is_some_and(|v| v.attached) =>
            {
                Shown::Row(r)
            }
            Some(_) => Shown::Unavailable,
            None if answered => Shown::Unavailable,
            None => Shown::Loading,
        }
    });
    let body = kit::column(w, col, 4.0);
    let s = st.clone();
    w.effect(move |w| {
        let shown = w.read(shown);
        w.untrack(|w| match shown {
            Shown::Row(row) => ext::form(w, card, body, row, cells, &s),
            Shown::Unavailable => {
                let n = w.label(
                    body,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    kit::text(kit::SMALL, kit::MUTED),
                    UNAVAILABLE,
                );
                w.semantics(
                    n,
                    Semantics {
                        role: Role::Label,
                        name: Some(UNAVAILABLE.into()),
                        ..Default::default()
                    },
                );
            }
            Shown::Loading => {
                kit::label(w, body, kit::SMALL, kit::MUTED, kit::tr(kit::Tr::Loading));
            }
        });
    });
    let message = st.message();
    kit::status(w, col, move |w| w.get(message).unwrap_or_default());
}

/// A field a column can show, as the panel lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    binding: Arc<str>,
    /// "<schema> · <field> · <type>".
    label: Arc<str>,
}

struct Adder {
    area: ItemId,
    button: Cell<NodeIdx>,
    open: Cell<Option<ItemId>>,
}

impl Adder {
    fn close(&self, w: &mut World) {
        if let Some(p) = self.open.take() {
            popup::close(w, p);
        }
    }
}

/// "Add extension column…" under `parent`, for the Area whose item is `area` (RX3): it opens the
/// panel, or closes the one it opened.
pub fn add_button(w: &mut World, parent: NodeIdx, area: ItemId) -> NodeIdx {
    let st = Rc::new(Adder {
        area,
        button: Cell::new(parent),
        open: Cell::new(None),
    });
    let s = st.clone();
    let b = kit::button(w, parent, ADD, move |w| {
        if s.open.get().is_some_and(popup::is_open) {
            s.close(w);
            return;
        }
        let s2 = s.clone();
        let build: Builder = Rc::new(move |w: &mut World, item, root| panel(w, item, root, &s2));
        let s3 = s.clone();
        let on_close: popup::OnClose = Rc::new(move |w: &mut World| {
            s3.open.set(None);
            let b = s3.button.get();
            if w.rows.is_live(b) {
                w.set_focus(Some(b));
            }
        });
        let p = popup::open(
            w,
            s.button.get(),
            PopupDef {
                title: TITLE.to_string(),
                size: SIZE,
                side: PopupSide::Below,
                layer: layer::MENU,
            },
            build,
            Some(on_close),
        );
        s.open.set(p);
    });
    st.button.set(b);
    let s = st.clone();
    w.on_cleanup(move |w| s.close(w));
    b
}

/// The panel "Add extension column" (RX3, RX27): the Area's columns with their removal, a filter,
/// and every field that is not archived of every schema, one continuous list.
fn panel(w: &mut World, item: ItemId, root: NodeIdx, st: &Rc<Adder>) {
    let area = st.area;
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
    kit::title(w, col, TITLE);
    let cells = Cells::of(w);
    let sub = w.own_sub();
    w.open_query(
        item,
        sub,
        RecordQuery::Extensions { record: None }.to_query(),
        cells.demand(),
    );
    let all: Memo<Vec<Entry>> = w.memo(move |w| {
        let keys = w.sub_keys(sub);
        let rows: Vec<RecordId> = keys
            .iter()
            .map(|k| w.sub_record(sub, *k).unwrap_or(*k))
            .collect();
        let mut out = Vec::new();
        for r in rows {
            let Some(schema) = cells
                .schema
                .and_then(|f| ext::schema_of(&w.cell(r, f)))
                .filter(|s| !s.uid.is_empty())
            else {
                continue;
            };
            let name = cells
                .name
                .map(|f| w.cell(r, f).display())
                .unwrap_or_default();
            for f in schema.fields.iter().filter(|f| !f.archived) {
                out.push(Entry {
                    binding: Arc::from(binding(&schema.uid, &f.id)),
                    label: Arc::from(format!("{name} · {} · {}", f.name, f.kind.label())),
                });
            }
        }
        out
    });
    let message = w.signal(None::<Arc<str>>);
    let columns = Columns::of(w, area);
    let current = kit::column(w, col, 2.0);
    w.effect(move |w| {
        let now = w.get(columns);
        let known = w.read(all);
        if now.is_empty() {
            return;
        }
        w.untrack(|w| {
            kit::label(w, current, kit::STATUS, kit::MUTED, "Columns of this Area");
            for b in now.iter() {
                let label = known
                    .iter()
                    .find(|e| e.binding == *b)
                    .map_or_else(|| b.clone(), |e| e.label.clone());
                let row = kit::row(w, current, 8.0);
                w.label(
                    row,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    kit::text(kit::SMALL, kit::INK),
                    &label,
                );
                let b = b.clone();
                kit::named_button(
                    w,
                    row,
                    kit::tr(kit::Tr::Remove),
                    &format!("Remove column {label}"),
                    move |w| remove(w, area, &b),
                );
            }
        });
    });
    let filter = kit::input(w, col, "Find field", 256);
    let matching: Memo<Vec<Entry>> = w.memo(move |w| {
        let text = w
            .field_value(filter)
            .map(|(t, _)| t.trim().to_lowercase())
            .unwrap_or_default();
        let all = w.read(all);
        if text.is_empty() {
            all
        } else {
            all.into_iter()
                .filter(|e| e.label.to_lowercase().contains(&text))
                .collect()
        }
    });
    let s = st.clone();
    let rows: lince_content::list::RowBuilder =
        Rc::new(move |w: &mut World, list: NodeIdx, index| {
            let entry = w.memo(move |w| {
                let i = w.get(index) as usize;
                w.read(matching).get(i).cloned()
            });
            let row = w.owner_node(
                list,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(ROW_H))
                    .pad(4.0),
                Visual::NONE,
            );
            let label = move |w: &mut World| -> Arc<str> {
                let Some(e) = w.read(entry) else {
                    return Arc::from("");
                };
                if w.get(columns).iter().any(|c| *c == e.binding) {
                    Arc::from(format!("✓ {}", e.label))
                } else {
                    e.label
                }
            };
            let s2 = s.clone();
            kit::text_button(
                w,
                row,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                kit::text(kit::BODY, kit::INK),
                label,
                move |w| {
                    let Some(e) = w.untrack(|w| w.read(entry)) else {
                        return;
                    };
                    match add(w, area, &e.binding) {
                        Ok(()) => s2.close(w),
                        Err(why) => w.set(message, Some(Arc::from(why))),
                    }
                },
            );
            row
        });
    let mut ll = LayoutStyle::column()
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fill(1.0));
    ll.max[1] = 300.0;
    let list = w.list(
        col,
        ll,
        Visual::NONE,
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
            name: Some("Fields".into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let n = w.read(matching).len() as u32;
        w.untrack(|w| w.set_list_count(list, n));
    });
    let status = w.bound_label(
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(kit::STATUS, kit::MUTED),
        move |w| {
            let said = w.get(message);
            let none = w.read(matching).is_empty();
            let _ = w.sub_keys(sub);
            if let Some(m) = said {
                return m;
            }
            match w.store.subs.get(&sub) {
                Some(s) if s.closed.is_some() => s.closed.clone().unwrap_or_default(),
                Some(s) if s.rev == 0 => Arc::from("Loading schemas and fields…"),
                None => Arc::from("Loading schemas and fields…"),
                Some(_) if none => Arc::from(
                    "No fields match. Create a schema in the Extension Editor to define fields.",
                ),
                _ => Arc::from(""),
            }
        },
    );
    w.semantics(
        status,
        Semantics {
            role: Role::Label,
            name: Some("Fields status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    let s = st.clone();
    popup::escape_closes(w, root, Rc::new(move |w: &mut World| s.close(w)));
    w.set_focus(Some(filter));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_binding_names_a_schema_and_a_field() {
        let b = binding("r_01JABCDEFGHJKMNPQRSTVWXYZ0", "f_aisle");
        assert_eq!(b, "schema:r_01JABCDEFGHJKMNPQRSTVWXYZ0:f_aisle");
        assert_eq!(parts(&b), Some(("r_01JABCDEFGHJKMNPQRSTVWXYZ0", "f_aisle")));
        for bad in [
            "",
            "schema:",
            "schema:r_S",
            "schema::f",
            "schema:r_S:",
            "field:r_S:f",
            "schema:r S:f",
            "schema:r_S:f:g",
        ] {
            assert_eq!(parts(bad), None, "{bad}");
        }
    }

    #[test]
    fn saved_columns_come_back_in_order_without_repeats_or_strangers() {
        let columns: Vec<Arc<str>> = vec!["schema:r_S:f_a".into(), "schema:r_T:f_b".into()];
        let saved = to_json(&columns);
        assert_eq!(saved, r#"["schema:r_S:f_a","schema:r_T:f_b"]"#);
        assert_eq!(from_json(&saved), columns);
        assert_eq!(
            from_json(r#"["schema:r_S:f_a","schema:r_S:f_a","head",7,"schema:r_T:f_b"]"#),
            columns,
            "none twice, bindings only"
        );
        assert!(from_json("not json").is_empty() && from_json(r#"{"a":1}"#).is_empty());
        let many: Vec<Arc<str>> = (0..40)
            .map(|i| Arc::from(binding("r_S", &format!("f_{i}"))))
            .collect();
        assert_eq!(from_json(&to_json(&many)).len(), MAX, "RX72: at most 32");
    }
}
