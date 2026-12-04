//! A Record's properties attached to any element or program window: the Program's part of the workspace components' "Record properties" page
//! (`lince_component_hosts::ItemRecords`, looked up by `lince_workspace::item::properties`).
//!
//! The Program keeps which Record is attached to what, by the Record's uid, and shows the
//! Record's values through the adapter's ordinary watched path: the Record components' query
//! `record {id}` (`RecordQuery::Record`), opened by the page's item with one subscription of
//! Content's own range, so the values follow the Record like any view's and the query pauses
//! with the page. A uid is interned when it is attached (`adapter::rows::Interner`), so the
//! adapter can name the Record; a uid that names no Record shows it unavailable.
//!
//! **An element's attachment is kept** as its placement's setting [`KEY`] (the old Sands kept
//! their Record properties with them): restored when the element is declared ([`declared`]),
//! saved as it changes, and named to the Stage as the element's Record, so the Areas the user
//! draws move it when their filter allows that Record (R44, stage DS-130), as the old Areas'
//! matching rules moved a Sand by its properties. A program window's attachment lives for the
//! run (it needs the window profile Record, `crates/interface/HANDOFF.md`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use lince_content::bus::{FieldId, SubDemand, SubId};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::{ItemId, Placed};
use lince_content::world::World;
use lince_controls::look::{self, INK, MUTED, SMALL};
use lince_records::queries::RecordQuery;
use lince_scene::{Content, Pid, SceneOp, Text, Value};
use lince_workspace::item::properties::MAX_UID;

use crate::adapter::rows::Interner;
use crate::adding::NewItem;

/// The fields shown, in order, each with what the page calls it.
pub const SHOWN: [(&str, &str); 9] = [
    ("head", "Title"),
    ("slug", "Slug"),
    ("kind", "Kind"),
    ("quantity", "Quantity"),
    ("start_date", "Start date"),
    ("due_date", "Due date"),
    ("estimate_min", "Estimate (minutes)"),
    ("spent_seconds", "Time spent (seconds)"),
    ("body", "Description"),
];
/// Refused: a uid is one word.
pub const NOT_A_UID: &str = "A Record UID has no spaces.";
pub const LOADING: &str = "Loading the Record…";
pub const MISSING: &str = "Record unavailable: no Record has this UID, or you may not see it.";

/// A placement's setting that holds the uid of the Record attached to its element.
pub const KEY: &str = "record-properties.uid";

/// What is attached: the Record's id in this run and its uid.
type Attached = HashMap<Placed, (u64, Arc<str>)>;

/// The attachments and each declared element's placement, a World extension.
struct Kept {
    attached: Signal<Attached>,
    uids: Arc<Mutex<Interner>>,
    pids: RefCell<HashMap<ItemId, Pid>>,
}

/// An attachment of `target` changed to `uid` (`None`: detached): an element's is saved with its
/// placement and named to the Stage as its Record.
fn attached_changed(w: &mut World, target: Placed, record: Option<(u64, &str)>) {
    let Placed::Item(item) = target else { return };
    w.item_record(item, record.map(|(id, _)| id));
    let pid = w
        .ext::<Kept>()
        .and_then(|k| k.pids.borrow().get(&item).copied());
    if let (Some(pid), Some(adder)) = (
        pid,
        w.ext::<crate::store::Placing>()
            .and_then(|p| p.adder.clone()),
    ) {
        adder.record(vec![SceneOp::Setting {
            pid,
            key: Text::from(KEY),
            value: record.map(|(_, uid)| Value::Text(Text::from(uid))),
        }]);
    }
}

/// An element was declared: the Record its placement keeps attached comes back with it.
pub fn declared(w: &mut World, item: ItemId, pid: Pid, settings: &[(Text, Value)]) {
    let Some(kept) = w.ext::<Kept>() else { return };
    kept.pids.borrow_mut().insert(item, pid);
    let uid = settings
        .iter()
        .find(|(k, _)| &**k == KEY)
        .and_then(|(_, v)| {
            if let Value::Text(t) = v {
                Some(t.trim())
            } else {
                None
            }
        });
    let Some(uid) =
        uid.filter(|u| !u.is_empty() && u.len() <= MAX_UID && !u.chars().any(char::is_whitespace))
    else {
        return;
    };
    let id = kept
        .uids
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .id(uid);
    let mut all = w.peek(kept.attached).unwrap_or_default();
    all.insert(Placed::Item(item), (id, Arc::from(uid)));
    w.set(kept.attached, all);
    w.item_record(item, Some(id));
}

/// Installs the attachments and the page's part in Content; `uids` is the adapter's map.
pub fn install(w: &mut World, uids: Arc<Mutex<Interner>>) {
    let root = w.rt.root();
    let attached: Signal<Attached> = w.within(root, |w| w.signal(Attached::new()));
    w.set_ext(Rc::new(Kept {
        attached,
        uids: uids.clone(),
        pids: RefCell::new(HashMap::new()),
    }));
    let sub: Rc<Cell<Option<SubId>>> = Rc::new(Cell::new(None));
    let attach_uids = uids.clone();
    w.set_ext(Rc::new(lince_component_hosts::ItemRecords {
        attached: Rc::new(move |w: &mut World, target: Placed| -> Option<Arc<str>> {
            w.with(attached, |a| a.get(&target).map(|(_, uid)| uid.clone()))
        }),
        attach: Rc::new(
            move |w: &mut World, target: Placed, uid: &str| -> Result<(), Arc<str>> {
                let uid = uid.trim();
                if uid.is_empty() || uid.chars().any(char::is_whitespace) {
                    return Err(Arc::from(NOT_A_UID));
                }
                let id = attach_uids
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .id(uid);
                let mut all = w.peek(attached).unwrap_or_default();
                all.insert(target, (id, Arc::from(uid)));
                w.set(attached, all);
                attached_changed(w, target, Some((id, uid)));
                Ok(())
            },
        ),
        detach: Rc::new(move |w: &mut World, target: Placed| {
            let mut all = w.peek(attached).unwrap_or_default();
            if all.remove(&target).is_some() {
                w.set(attached, all);
                attached_changed(w, target, None);
            }
        }),
        open: Rc::new(move |w: &mut World, target: Placed| {
            let Some((id, uid)) = w.peek(attached).and_then(|a| a.get(&target).cloned()) else {
                return w
                    .notices
                    .push(Arc::from("Attach a Record first to open it."));
            };
            let placement = crate::adding::new_placement(
                Content::Native {
                    kind: Text::from(crate::records::RECORD_VIEW),
                },
                [0.0, 0.0],
                lince_records::view::SIZE,
                "Record",
            );
            let settings = vec![
                (Text::from("record.id"), Value::Int(id as i64)),
                (Text::from("record.uid"), Value::Text(Text::from(&*uid))),
            ];
            crate::store::add(
                w,
                vec![NewItem {
                    placement,
                    area: None,
                    settings,
                }],
            );
        }),
        properties: Rc::new(move |w: &mut World, parent: NodeIdx, target: Placed| {
            let Some((record, _)) = w.peek(attached).and_then(|a| a.get(&target).cloned()) else {
                return;
            };
            properties(w, parent, record, &sub);
        }),
    }));
}

/// The values of Record `record` under `parent`, live: one row per field of [`SHOWN`] that holds
/// something, and the Record's state while it has not arrived or is not there.
fn properties(w: &mut World, parent: NodeIdx, record: u64, sub: &Cell<Option<SubId>>) {
    let item = w.rows.item[parent as usize];
    let sub = match sub.get() {
        Some(s) => s,
        None => {
            let s = w.own_sub();
            sub.set(Some(s));
            s
        }
    };
    let shown: Vec<(FieldId, &'static str)> = SHOWN
        .iter()
        .filter_map(|(field, name)| w.schema.id(field).map(|f| (f, *name)))
        .collect();
    let fields: Arc<[FieldId]> = shown.iter().map(|(f, _)| *f).collect();
    w.open_query(
        item,
        sub,
        RecordQuery::Record { record }.to_query(),
        SubDemand {
            live: true,
            window: 0..1,
            fields,
            keys_only: false,
        },
    );
    look::status(w, parent, "Attached Record state", move |w| {
        let keys = w.sub_keys(sub);
        match w.store.subs.get(&sub) {
            Some(s) if s.closed.is_some() => s.closed.clone().unwrap_or_else(|| Arc::from(MISSING)),
            Some(s) if s.rev > 0 && keys.is_empty() => Arc::from(MISSING),
            Some(s) if s.rev > 0 => Arc::from(""),
            _ => Arc::from(LOADING),
        }
    });
    for (field, name) in shown {
        let row = look::row(w, parent, 8.0);
        look::label(w, row, SMALL, MUTED, name);
        look::value_label(
            w,
            row,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            SMALL,
            INK,
            name,
            move |w| w.cell(record, field).display(),
        );
    }
}
