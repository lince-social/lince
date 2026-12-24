//! The picker (RX66–RX68): a button that opens a list of Records or concepts found by name, and
//! hands the one picked to its host — the Extension Editor's "Browse Records", a preset's "Choose
//! assertion concept", "Choose object Record" and "Choose unit concept".
//!
//! Its results are a windowed query re-issued as the text changes (`RecordQuery::Pick`, RX66–RX67
//! changed: no "Search" button, no timeout; the results shown stay until the newer answer lands),
//! owned by the picker and ended when it closes. It is a popup of the shared controls: the filter
//! takes the keyboard; a press on a result, or Enter for the first one, picks it and closes the
//! picker; Escape, a press outside, or its button again close it, the keyboard back on its button.

use crate::kit;
use crate::queries::{PICKS, Pick, RecordQuery};
use lince_content::bus::{FieldId, RecordId, SubDemand};
use lince_content::list::ListDef;
use lince_content::reactive::RtExt;
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::{ItemId, PopupSide, layer};
use lince_content::world::{Builder, World};
use lince_controls::popup::{self, PopupDef};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// The picker's box.
pub const SIZE: [f32; 2] = [340.0, 360.0];
const ROW_H: f32 = 28.0;
/// The filter's longest text, in characters.
const FILTER_MAX: usize = 256;

pub const LOADING: &str = "Loading choices…";
pub const NO_MATCHES: &str = "No matches";
pub const CAPPED: &str = "Showing the first 100 results. Type to narrow the list.";

/// What hears a pick: the Record (or concept) picked, and the name it was listed under.
pub type OnPick = Rc<dyn Fn(&mut World, RecordId, Arc<str>)>;

struct State {
    what: Pick,
    title: Arc<str>,
    button: Cell<NodeIdx>,
    open: Cell<Option<ItemId>>,
    on_pick: OnPick,
}

impl State {
    fn close(&self, w: &mut World) {
        if let Some(p) = self.open.take() {
            popup::close(w, p);
        }
    }
}

/// A button `label` under `parent` that opens a picker of `what`; `on_pick` hears what was
/// picked. Returns the button.
pub fn button(w: &mut World, parent: NodeIdx, label: &str, what: Pick, on_pick: OnPick) -> NodeIdx {
    let st = Rc::new(State {
        what,
        title: Arc::from(label),
        button: Cell::new(parent),
        open: Cell::new(None),
        on_pick,
    });
    let s = st.clone();
    let b = kit::button(w, parent, label, move |w| {
        if s.open.get().is_some_and(popup::is_open) {
            s.close(w);
        } else {
            open(w, &s);
        }
    });
    st.button.set(b);
    let s = st.clone();
    w.on_cleanup(move |w| s.close(w));
    b
}

fn open(w: &mut World, st: &Rc<State>) {
    let s = st.clone();
    let build: Builder = Rc::new(move |w: &mut World, item, root| rows(w, item, root, &s));
    let s = st.clone();
    let on_close: popup::OnClose = Rc::new(move |w: &mut World| {
        s.open.set(None);
        let b = s.button.get();
        if w.rows.is_live(b) {
            w.set_focus(Some(b));
        }
    });
    let p = popup::open(
        w,
        st.button.get(),
        PopupDef {
            title: st.title.to_string(),
            size: SIZE,
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        build,
        Some(on_close),
    );
    st.open.set(p);
}

/// The name a result is listed under: a concept's name; a Record's title, else "@slug", else
/// "Untitled" (RX66: its name, title or id).
fn name_of(
    w: &mut World,
    what: Pick,
    record: RecordId,
    fields: (Option<FieldId>, Option<FieldId>, Option<FieldId>),
) -> Arc<str> {
    let (name, head, slug) = fields;
    let text = |w: &mut World, f: Option<FieldId>| {
        f.map(|f| w.cell(record, f).display())
            .filter(|t| !t.trim().is_empty())
    };
    match what {
        Pick::Concepts => text(w, name).unwrap_or_else(|| Arc::from("Unnamed concept")),
        Pick::Records => match text(w, head) {
            Some(t) => t,
            None => text(w, slug)
                .map(|s| Arc::from(format!("@{s}")))
                .unwrap_or_else(|| Arc::from("Untitled")),
        },
    }
}

/// The picker's rows (RX66–RX68).
fn rows(w: &mut World, item: ItemId, root: NodeIdx, st: &Rc<State>) {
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
    let filter = kit::input(w, col, "Find by name", FILTER_MAX);
    w.rows.handlers.entry(filter).or_default().tooltip =
        Some("Find by name; Enter picks the first result, Escape closes".into());
    let what = st.what;
    let sub = w.own_sub();
    w.keep_rows_on_reissue(sub);
    let cells = (
        w.schema.id("name"),
        w.schema.id("head"),
        w.schema.id("slug"),
    );
    let asked: Arc<[FieldId]> = match what {
        Pick::Concepts => cells.0.into_iter().collect(),
        Pick::Records => [cells.1, cells.2].into_iter().flatten().collect(),
    };
    let demand = SubDemand {
        live: true,
        window: 0..PICKS,
        fields: asked,
        keys_only: false,
    };
    w.effect(move |w| {
        let text = w
            .field_value(filter)
            .map(|(t, _)| t.trim().to_string())
            .unwrap_or_default();
        let q = RecordQuery::Pick {
            what,
            text: text.into(),
        }
        .to_query();
        let d = demand.clone();
        w.untrack(|w| w.open_query(item, sub, q, d));
    });
    let s = st.clone();
    let pick = Rc::new(move |w: &mut World, record: RecordId| {
        let name = w.untrack(|w| name_of(w, what, record, cells));
        s.close(w);
        (s.on_pick)(w, record, name);
    });
    let p2 = pick.clone();
    let list_rows: lince_content::list::RowBuilder =
        Rc::new(move |w: &mut World, list: NodeIdx, index| {
            let record = w.memo(move |w| {
                let i = w.get(index) as usize;
                w.sub_keys(sub)
                    .get(i)
                    .map(|k| w.sub_record(sub, *k).unwrap_or(*k))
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
                match w.read(record) {
                    Some(r) => name_of(w, what, r, cells),
                    None => Arc::from(""),
                }
            };
            let p3 = p2.clone();
            kit::text_button(
                w,
                row,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                kit::text(kit::BODY, kit::INK),
                label,
                move |w| {
                    if let Some(r) = w.untrack(|w| w.read(record)) {
                        p3(w, r);
                    }
                },
            );
            row
        });
    let mut ll = LayoutStyle::column()
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fill(1.0));
    ll.max[1] = 280.0;
    let list = w.list(
        col,
        ll,
        Visual::NONE,
        ListDef {
            count: 0,
            row_h: ROW_H,
            estimate: None,
        },
        list_rows,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("Results".into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let n = w.sub_keys(sub).len() as u32;
        w.untrack(|w| w.set_list_count(list, n));
    });
    let status = w.bound_label(
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(kit::STATUS, kit::MUTED),
        move |w| {
            let n = w.sub_keys(sub).len();
            match w.store.subs.get(&sub) {
                Some(s) if s.closed.is_some() => s.closed.clone().unwrap_or_else(|| Arc::from("")),
                Some(s) if s.rev == 0 => Arc::from(LOADING),
                None => Arc::from(LOADING),
                Some(_) if n == 0 => Arc::from(NO_MATCHES),
                Some(_) if n as u32 >= PICKS => Arc::from(CAPPED),
                _ => Arc::from(""),
            }
        },
    );
    w.semantics(
        status,
        Semantics {
            role: Role::Label,
            name: Some("Results status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    kit::on_submit(w, filter, move |w| {
        let first = w
            .sub_keys(sub)
            .first()
            .map(|k| w.sub_record(sub, *k).unwrap_or(*k));
        if let Some(r) = first {
            pick(w, r);
        }
    });
    let s = st.clone();
    popup::escape_closes(w, root, Rc::new(move |w: &mut World| s.close(w)));
    w.set_focus(Some(filter));
}
