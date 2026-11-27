//! The Record tools (`lince-tools-records`) in the program, on the tool seam (P-69,
//! `store::TOOLS`): installed once in Content; a Record's full view placed at the centre of the
//! view when a tool asks for it ("open-record": Boards' assertion view and calendar, the Record
//! view's "Edit Record data…"; RV2–RV3 changed); the Extension Editor added from the store (RX2)
//! or for a Record ("edit-extensions", RX1 changed); their settings saved with their placements.
//! They have no default elements.
//!
//! **A Record is saved by its uid** (`record.uid`) beside its id (`record.id`). An id is the
//! backend's fixed row key of the uid (`adapter::rows::Interner`): the same in every run, but the
//! adapter can turn it back into the uid only once a result of this run named that Record. So a
//! view or an editor declared from the saved scene interns its saved uid first, and its query
//! finds its Record from the first answer.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use lince_content::reactive::RtExt;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_scene::{Content, Pid, SceneOp, Text, Value};
use lince_tools_records::ext::{self, ExtensionsDef};
use lince_tools_records::view::{self, ViewDef};
use lince_tools_records::{Kind, Records};

use crate::adapter::rows::Interner;
use crate::adding::NewItem;
use crate::saving::Settings;

/// The saved scene's kinds of the Record tools' items (`Content::Native`).
pub const RECORD_VIEW: &str = "records.record-view";
pub const EXTENSIONS: &str = "records.extensions";

/// The workspace setting that says its default elements were seeded (it has none).
pub const SEEDED: &str = "records.seeded";

/// The settings: the Record a view or an editor shows (its id, and its uid when known), "Delete
/// this Record" offered, the schema an editor chose (its id: the row key of its uid, compared
/// only with ids the adapter makes from uids, so it needs no uid of its own).
const RECORD: &str = "record.id";
const UID: &str = "record.uid";
const DELETE: &str = "record.delete";
const SCHEMA: &str = "extensions.schema";

/// The installed Record tools, in Content's World.
pub struct Installed {
    pub records: Records,
    /// The adapter's uid ↔ id map, shared with the program.
    uids: Arc<Mutex<Interner>>,
    /// The Record uid of each declared item, read when its settings are saved (no lock then).
    saved: RefCell<HashMap<ItemId, Text>>,
}

pub fn is_kind(kind: &str) -> bool {
    kind == RECORD_VIEW || kind == EXTENSIONS
}

pub fn is_default(_kind: &str) -> bool {
    false
}

pub fn seed_ops(_workspace: Pid, _corner: Option<Pid>) -> Vec<SceneOp> {
    Vec::new()
}

/// A new Extension Editor from the store starts with no Record (RX2).
pub fn starting_settings(_kind: &str) -> Settings {
    Vec::new()
}

fn int(settings: &[(Text, Value)], key: &str) -> Option<i64> {
    settings.iter().find(|(k, _)| &**k == key).and_then(|(_, v)| if let Value::Int(i) = v { Some(*i) } else { None })
}

fn text<'a>(settings: &'a [(Text, Value)], key: &str) -> Option<&'a Text> {
    settings.iter().find(|(k, _)| &**k == key).and_then(|(_, v)| if let Value::Text(t) = v { Some(t) } else { None }).filter(|t| !t.is_empty())
}

fn flag(settings: &[(Text, Value)], key: &str) -> bool {
    settings.iter().any(|(k, v)| &**k == key && matches!(v, Value::Bool(true)))
}

/// Installs the Record tools in Content and hears the events that open them; `uids` is the
/// adapter's map. The field catalogue must name `lince_tools_records::FIELDS` already
/// (`fields::FIELDS` does).
pub fn install(w: &mut World, uids: Arc<Mutex<Interner>>) -> Rc<Installed> {
    let records = Records::install(w);
    let installed = Rc::new(Installed { records, uids, saved: RefCell::default() });
    w.set_ext(installed.clone());
    let root = w.rt.root();
    let open = w.rt.event_name(view::OPEN_RECORD);
    let extensions = w.rt.event_name(view::EDIT_EXTENSIONS);
    w.within(root, |w| {
        w.listen(open, |w, msg| {
            if let Some(r) = msg.payload.downcast_ref::<u64>() {
                add(w, RECORD_VIEW, *r, view::SIZE, "Record");
            }
        });
        w.listen(extensions, |w, msg| {
            if let Some(r) = msg.payload.downcast_ref::<u64>() {
                add(w, EXTENSIONS, *r, ext::SIZE, "Extension Editor");
            }
        });
    });
    installed
}

/// Adds an item of `kind` for `record` at the centre of the view, as one user action.
fn add(w: &mut World, kind: &str, record: u64, size: [f32; 2], title: &str) {
    let uid = w.ext::<Installed>().and_then(|i| i.uids.lock().unwrap_or_else(PoisonError::into_inner).uid(record).cloned());
    let placement = crate::adding::new_placement(Content::Native { kind: Text::from(kind) }, [0.0, 0.0], size, title);
    let mut settings = vec![(Text::from(RECORD), Value::Int(record as i64))];
    if let Some(uid) = uid {
        settings.push((Text::from(UID), Value::Text(uid)));
    }
    crate::store::add(w, vec![NewItem { placement, area: None, settings }]);
}

/// The settings to save of a Record tool's item whose Record has uid `uid`.
fn settings_of(kind: &Kind, uid: Option<&Text>) -> Settings {
    let record = match kind {
        Kind::RecordView(d) => Some(d.record),
        Kind::Extensions(d) => d.record,
    };
    let mut s = Vec::new();
    if let Some(r) = record {
        s.push((Text::from(RECORD), Value::Int(r as i64)));
        if let Some(uid) = uid {
            s.push((Text::from(UID), Value::Text(uid.clone())));
        }
    }
    match kind {
        Kind::RecordView(d) if d.delete => s.push((Text::from(DELETE), Value::Bool(true))),
        Kind::Extensions(ExtensionsDef { schema: Some(id), .. }) => s.push((Text::from(SCHEMA), Value::Int(*id as i64))),
        _ => {}
    }
    s
}

/// The Record of saved `settings`, as this run's id: its uid interned when saved, else its id.
fn record_of(uids: &Mutex<Interner>, settings: &[(Text, Value)]) -> Option<(u64, Option<Text>)> {
    match text(settings, UID) {
        Some(uid) => Some((uids.lock().unwrap_or_else(PoisonError::into_inner).id(uid), Some(uid.clone()))),
        None => int(settings, RECORD).map(|r| (r as u64, None)),
    }
}

/// Declares item `item` of a Record tool's kind, the placement `pid` with `settings`: its builder
/// from its kind and settings, its settings watched for saving; false for another kind (or before
/// the tools are installed). A Record view without a Record is not declared.
pub fn declare(w: &mut World, item: ItemId, kind: &str, title: &str, settings: &[(Text, Value)], pid: Pid, _ws: u8) -> bool {
    let Some(i) = w.ext::<Installed>() else { return false };
    let record = record_of(&i.uids, settings);
    let kind = match kind {
        RECORD_VIEW => {
            let Some((record, _)) = record else { return false };
            Kind::RecordView(ViewDef { delete: flag(settings, DELETE), ..ViewDef::new(record, w.own_sub()) })
        }
        EXTENSIONS => Kind::Extensions(ExtensionsDef { record: record.as_ref().map(|(r, _)| *r), sub: w.own_sub(), schema: int(settings, SCHEMA).map(|s| s as u64) }),
        _ => return false,
    };
    if let Some((_, Some(uid))) = record {
        i.saved.borrow_mut().insert(item, uid);
    }
    // What it saves follows its view state once it is built (an editor's chosen schema), and is
    // what was declared until then.
    let (installed, declared) = (i.clone(), kind.clone());
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w: &mut World, item| {
            let kind = installed.records.settings(w, item).unwrap_or_else(|| declared.clone());
            settings_of(&kind, installed.saved.borrow().get(&item))
        }),
    );
    w.add_item(item, title, i.records.builder(kind));
    true
}

/// Items removed: what the Record tools kept for them goes.
pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(i) = w.ext::<Installed>() else { return };
    for item in items {
        i.records.forget(w, *item);
        i.saved.borrow_mut().remove(item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_comes_back_by_its_uid() {
        let uids = Mutex::new(Interner::default());
        let id = uids.lock().expect("interner").id("r_A");
        let view = Kind::RecordView(ViewDef { delete: true, ..ViewDef::new(id, 1) });
        let saved = settings_of(&view, Some(&Text::from("r_A")));
        assert_eq!(int(&saved, RECORD), Some(id as i64));
        assert_eq!(text(&saved, UID).map(|t| &**t), Some("r_A"));
        assert!(flag(&saved, DELETE));
        // A later run: the interner has not seen the uid yet; declaring interns it.
        let later = Mutex::new(Interner::default());
        assert_eq!(later.lock().expect("interner").uid(id), None);
        assert_eq!(record_of(&later, &saved), Some((id, Some(Text::from("r_A")))));
        assert_eq!(later.lock().expect("interner").uid(id).map(|u| &**u), Some("r_A"), "the adapter can now answer its query");
        // Without a uid (a Record nobody named yet) the id stays.
        assert_eq!(record_of(&later, &[(Text::from(RECORD), Value::Int(7))]), Some((7, None)));
        assert_eq!(record_of(&later, &[]), None);
    }

    #[test]
    fn an_editor_saves_its_record_and_chosen_schema() {
        let editor = Kind::Extensions(ExtensionsDef { record: Some(9), sub: 1, schema: Some(42) });
        let saved = settings_of(&editor, Some(&Text::from("r_B")));
        assert_eq!((int(&saved, RECORD), int(&saved, SCHEMA)), (Some(9), Some(42)));
        assert_eq!(text(&saved, UID).map(|t| &**t), Some("r_B"));
        let empty = Kind::Extensions(ExtensionsDef { record: None, sub: 1, schema: None });
        assert!(settings_of(&empty, None).is_empty(), "a new editor from the store saves nothing (RX2)");
        assert!(is_kind(RECORD_VIEW) && is_kind(EXTENSIONS) && !is_kind("boards.calendar"));
    }
}
