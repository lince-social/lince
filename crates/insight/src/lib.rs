pub mod actions;
pub mod influence;
pub mod information;
pub mod inspection;
pub mod outline;
pub mod preview;
pub mod queries;
mod rows;
pub mod runs;
mod selection;
pub mod source;
pub mod source_card;
pub mod sources;

pub const FIELDS: [&str; 2] = ["insight_kind", "insight_data"];

use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Source(source::SourceDef),
}

struct Shared {
    sources: Rc<source::Store>,
    handed: Rc<sources::Handed>,
    information: Rc<information::State>,
    inspection: Rc<inspection::State>,
    influence: Rc<influence::State>,
}

#[derive(Clone)]
pub struct Insight {
    shared: Rc<Shared>,
}

impl std::fmt::Debug for Insight {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Insight").finish_non_exhaustive()
    }
}

impl Insight {
    pub fn install(w: &mut World) -> Insight {
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let (selection, information) = w.within(scope, |w| {
            (
                selection::Selection::install(w),
                Rc::new(information::State::new(w)),
            )
        });
        let inspection = Rc::new(inspection::State::new(scope, selection.clone()));
        let influence = Rc::new(influence::State::new(w, scope, selection));
        Insight {
            shared: Rc::new(Shared {
                sources: Rc::default(),
                handed: Rc::default(),
                information,
                inspection,
                influence,
            }),
        }
    }

    pub fn set_park_session(&self, w: &mut World, on: bool) {
        self.shared.information.set_park(w, on);
    }

    pub fn set_rules(&self, rules: Rc<dyn influence::Rules>) {
        self.shared.influence.set_rules(rules);
    }

    pub fn give_rules(&self, w: &mut World, rules: Rc<dyn influence::Rules>) {
        self.shared.influence.give_rules(w, rules);
    }

    pub fn information_page(&self, w: &mut World, page: NodeIdx) {
        information::page(w, &self.shared.information, page);
    }

    pub fn sync_activity(&self, w: &mut World, parent: NodeIdx, view: information::SyncView) {
        information::sync_activity(w, &self.shared.information, parent, view);
    }

    pub fn sources_section(&self, w: &mut World, parent: NodeIdx) {
        sources::section(w, &self.shared.handed, parent);
    }

    pub fn hand_source(&self, address: std::sync::Arc<str>) {
        self.shared.handed.give(address);
    }

    pub fn inspection_toggles(&self, w: &mut World, row: NodeIdx, workspace: u8) {
        inspection::toggles(w, &self.shared.inspection, row, workspace);
    }

    pub fn influence_report(&self, w: &mut World, section: NodeIdx, workspace: u8) {
        influence::report(w, &self.shared.influence, section, workspace);
    }

    pub fn record_source_card(
        &self,
        w: &mut World,
        parent: NodeIdx,
        record: lince_content::bus::RecordId,
    ) {
        source_card::card(w, parent, record);
    }

    pub fn builder(&self, kind: Kind) -> Builder {
        match kind {
            Kind::Source(def) => source::source(self.shared.sources.clone(), def),
        }
    }

    pub fn source_settings(&self, w: &World, item: ItemId) -> Option<source::SourceDef> {
        self.shared.sources.settings(w, item)
    }

    pub fn close(&self, w: &mut World, item: ItemId) {
        self.shared.sources.forget(w, item);
    }
}
