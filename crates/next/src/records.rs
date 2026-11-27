// NOT DECLARED YET: no `mod records;` line names this file, so it is in no build. The Records
// workstream wrote it at the end of its round 1 (27 November); the next Records agent declares it
// with the five shared lines in `crates/tools-records/HANDOFF.md` ("The Program wiring"), after
// Life's wiring is committed, checking lince-next with the rustc wrapper first. It has never been
// compiled.

//! The Record tools (`lince-tools-records`) in the program, on the tool seam (P-69,
//! `store::TOOLS`): installed once in Content; a Record's full view placed at the centre of the
//! view when a tool asks for it ("open-record": Boards' assertion view and calendar, the Record
//! view's "Edit Record data…"; RV2–RV3 changed); the Extension Editor added from the store (RX2)
//! or for a Record ("edit-extensions", RX1 changed); their settings saved with their placements.
//! They have no default elements.

use std::rc::Rc;

use lince_content::reactive::RtExt;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_scene::{Content, Pid, SceneOp, Text, Value};
use lince_tools_records::ext::{self, ExtensionsDef};
use lince_tools_records::view::{self, ViewDef};
use lince_tools_records::{Kind, Records};

use crate::adding::NewItem;
use crate::saving::Settings;

/// The saved scene's kinds of the Record tools' items (`Content::Native`).
pub const RECORD_VIEW: &str = "records.record-view";
pub const EXTENSIONS: &str = "records.extensions";

/// The workspace setting that says its default elements were seeded (it has none).
pub const SEEDED: &str = "records.seeded";

/// The settings: the Record a view or an editor shows (its id: the backend's fixed row key of its
/// uid, the same in every run), "Delete this Record" offered, the schema an editor chose.
const RECORD: &str = "record.id";
const DELETE: &str = "record.delete";
const SCHEMA: &str = "extensions.schema";

/// The installed Record tools, in Content's World.
pub struct Installed {
    pub records: Records,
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

fn flag(settings: &[(Text, Value)], key: &str) -> bool {
    settings.iter().any(|(k, v)| &**k == key && matches!(v, Value::Bool(true)))
}

/// Installs the Record tools in Content and hears the events that open them. The field catalogue
/// must name `lince_tools_records::FIELDS` already (`fields::FIELDS` does).
pub fn install(w: &mut World) -> Rc<Installed> {
    let records = Records::install(w);
    let installed = Rc::new(Installed { records });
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
    let placement = crate::adding::new_placement(Content::Native { kind: Text::from(kind) }, [0.0, 0.0], size, title);
    let settings = vec![(Text::from(RECORD), Value::Int(record as i64))];
    crate::store::add(w, vec![NewItem { placement, area: None, settings }]);
}

/// The settings to save of a Record tool's item.
fn settings_of(kind: &Kind) -> Settings {
    match kind {
        Kind::RecordView(d) => {
            let mut s = vec![(Text::from(RECORD), Value::Int(d.record as i64))];
            if d.delete {
                s.push((Text::from(DELETE), Value::Bool(true)));
            }
            s
        }
        Kind::Extensions(d) => {
            let mut s = Vec::new();
            if let Some(r) = d.record {
                s.push((Text::from(RECORD), Value::Int(r as i64)));
            }
            if let Some(id) = d.schema {
                s.push((Text::from(SCHEMA), Value::Int(id as i64)));
            }
            s
        }
    }
}

/// Declares item `item` of a Record tool's kind, the placement `pid` with `settings`: its builder
/// from its kind and settings, its settings watched for saving; false for another kind (or before
/// the tools are installed). A Record view without a Record is not declared.
pub fn declare(w: &mut World, item: ItemId, kind: &str, title: &str, settings: &[(Text, Value)], pid: Pid, _ws: u8) -> bool {
    let Some(i) = w.ext::<Installed>() else { return false };
    let kind = match kind {
        RECORD_VIEW => {
            let Some(record) = int(settings, RECORD) else { return false };
            Kind::RecordView(ViewDef { delete: flag(settings, DELETE), ..ViewDef::new(record as u64, w.own_sub()) })
        }
        EXTENSIONS => Kind::Extensions(ExtensionsDef { record: int(settings, RECORD).map(|r| r as u64), sub: w.own_sub(), schema: int(settings, SCHEMA).map(|s| s as u64) }),
        _ => return false,
    };
    // What it saves follows its view state once it is built (an editor's chosen schema), and is
    // what was declared until then.
    let (records, declared) = (i.records.clone(), kind.clone());
    crate::saving::watch(w, item, pid, settings, Rc::new(move |w: &mut World, item| settings_of(&records.settings(w, item).unwrap_or_else(|| declared.clone()))));
    w.add_item(item, title, i.records.builder(kind));
    true
}

/// Items removed: what the Record tools kept for them goes.
pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(i) = w.ext::<Installed>() else { return };
    for item in items {
        i.records.forget(w, *item);
    }
}
