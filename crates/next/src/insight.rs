//! The Insight tools (`lince-tools-insight`) in the program (P-69's seam, as `life`): installed
//! once in Content, their pages given to the edit panel through the shared keys
//! (`lince_tool_hosts`, EL-57) — the Information page, Inspection's toggles and the influence
//! report — and the Source view placed when a tool emits "open-source", saved with its address.
//!
//! Insight has no default elements and no store entry (SV1: references open a Source view); its
//! seeding only marks a workspace as seen.

use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_scene::{Content, Pid, SceneOp, Text, Value};
use lince_tools_insight::source::{self, SourceDef};
use lince_tools_insight::{Insight, Kind};

use crate::adapter::rows::Interner;
use crate::adding::NewItem;
use crate::saving::Settings;

/// The saved scene's kind of a Source view (`Content::Native`).
pub const SOURCE: &str = "insight.source";
/// The workspace setting that says Insight has seen it (it has no default elements).
pub const SEEDED: &str = "insight.seeded";

/// A Source view's settings (SV81): its address, and whether it opens it when first built — set
/// for a view placed by a reference and cleared at the first save, so a restored view waits for
/// "Open source" (SV83).
const ADDRESS: &str = "source.address";
const OPEN: &str = "source.open";

pub fn is_kind(kind: &str) -> bool {
    kind == SOURCE
}

pub fn is_default(_kind: &str) -> bool {
    false
}

/// Insight has no default elements: the marker alone.
pub fn seed_ops(workspace: Pid, _corner: Option<Pid>) -> Vec<SceneOp> {
    vec![SceneOp::Setting { pid: workspace, key: Text::from(SEEDED), value: Some(Value::Bool(true)) }]
}

pub fn starting_settings(_kind: &str) -> Settings {
    Vec::new()
}

/// What the program keeps of Insight in Content (`World::ext`).
pub struct Installed {
    pub insight: Insight,
}

impl std::fmt::Debug for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("insight::Installed").finish_non_exhaustive()
    }
}

/// Installs Insight in Content, gives the edit panel its pages and hears the events that open a
/// Source view or a Record a source names. `session`: the program runs as the desktop session, so
/// an installed update waits for the user to log out (IF16, IF20); `uids` is the adapter's map.
/// The field catalogue must name `lince_tools_insight::FIELDS` already (`fields::FIELDS` does).
pub fn install(w: &mut World, session: bool, uids: Arc<Mutex<Interner>>) -> Rc<Installed> {
    let insight = Insight::install(w);
    insight.set_park_session(w, session);
    let (information, inspection, influence) = (insight.clone(), insight.clone(), insight.clone());
    w.set_ext(Rc::new(lince_tool_hosts::InformationPage(Rc::new(move |w: &mut World, page: NodeIdx| information.information_page(w, page)))));
    w.set_ext(Rc::new(lince_tool_hosts::InspectionToggles(Rc::new(move |w: &mut World, row: NodeIdx, workspace: u8| inspection.inspection_toggles(w, row, workspace)))));
    w.set_ext(Rc::new(lince_tool_hosts::InfluenceReport(Rc::new(move |w: &mut World, section: NodeIdx, workspace: u8| influence.influence_report(w, section, workspace)))));
    let installed = Rc::new(Installed { insight });
    w.set_ext(installed.clone());
    let root = w.rt.root();
    let open_source = w.rt.event_name(source::OPEN_SOURCE);
    let open_uid = w.rt.event_name(source::OPEN_RECORD_UID);
    let open_record = w.rt.event_name(lince_tools_records::view::OPEN_RECORD);
    w.within(root, |w| {
        // Another source, in a view of its own that opens it (SV29, SV75).
        w.listen(open_source, |w, msg| {
            if let Some(address) = msg.payload.downcast_ref::<Arc<str>>() {
                add_source(w, address);
            }
        });
        // A Record of this Cell, by its uid (SV10, SV34): its id in this run, then the Record
        // tools' own event.
        w.listen(open_uid, move |w, msg| {
            if let Some(uid) = msg.payload.downcast_ref::<Arc<str>>() {
                let id = uids.lock().unwrap_or_else(PoisonError::into_inner).id(uid);
                w.emit(root, open_record, Rc::new(id));
            }
        });
    });
    installed
}

/// Adds a Source view for `address` at the centre of the view, as one user action.
fn add_source(w: &mut World, address: &Arc<str>) {
    if address.len() > source::MAX_SAVED_BYTES {
        return;
    }
    let placement = crate::adding::new_placement(Content::Native { kind: Text::from(SOURCE) }, [0.0, 0.0], source::SIZE, "Source");
    let settings = vec![(Text::from(ADDRESS), Value::Text(Text::from(&**address))), (Text::from(OPEN), Value::Bool(true))];
    crate::store::add(w, vec![NewItem { placement, area: None, settings }]);
}

/// A Source view's settings as the saved scene holds them: a view that was saved never opens by
/// itself again.
pub fn source_settings(d: &SourceDef) -> Settings {
    vec![(Text::from(ADDRESS), Value::Text(Text::from(&*d.address))), (Text::from(OPEN), Value::Bool(false))]
}

/// A Source view from its saved settings: an address over its limit comes back empty (SV81).
pub fn source_def(settings: &[(Text, Value)]) -> SourceDef {
    let find = |key: &str| settings.iter().find(|(k, _)| &**k == key).map(|(_, v)| v);
    let address = match find(ADDRESS) {
        Some(Value::Text(t)) if t.len() <= source::MAX_SAVED_BYTES && !t.contains('\0') => Arc::<str>::from(&**t),
        _ => Arc::from(""),
    };
    SourceDef { address, open: matches!(find(OPEN), Some(Value::Bool(true))) }
}

/// Declares item `item` of an Insight kind, the placement `pid` with `settings`: its builder from
/// its settings, its settings watched for saving; false for another kind (or before Insight is
/// installed).
pub fn declare(w: &mut World, item: ItemId, kind: &str, title: &str, settings: &[(Text, Value)], pid: Pid, _ws: u8) -> bool {
    if kind != SOURCE {
        return false;
    }
    let Some(i) = w.ext::<Installed>() else { return false };
    let insight = i.insight.clone();
    w.add_item(item, title, i.insight.builder(Kind::Source(source_def(settings))));
    crate::saving::watch(w, item, pid, settings, Rc::new(move |w: &mut World, item| insight.source_settings(w, item).map(|d| source_settings(&d)).unwrap_or_default()));
    true
}

/// Items removed: what Insight kept for them goes (SV85).
pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(i) = w.ext::<Installed>() else { return };
    for &item in items {
        i.insight.close(w, item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_views_settings_round_trip_and_a_saved_view_does_not_open() {
        let placed = vec![(Text::from(ADDRESS), Value::Text(Text::from("file:///trails/Lince.lingua#intro"))), (Text::from(OPEN), Value::Bool(true))];
        let def = source_def(&placed);
        assert!(def.open && &*def.address == "file:///trails/Lince.lingua#intro", "SV75");
        assert!(!source_def(&source_settings(&def)).open, "SV83");
        let long = "x".repeat(source::MAX_SAVED_BYTES + 1);
        assert!(source_def(&[(Text::from(ADDRESS), Value::Text(Text::from(long.as_str())))]).address.is_empty(), "SV81");
    }
}
