//! Components that explain the running program, on the content core: Information, Inspection and the
//! influence report — pages and sections of the edit panel, hosted through `lince-component-hosts` —
//! and the Source view, a component of its own. Each depends on `lince-content` (and the shared controls
//! of `lince-controls`) only (`05x`).
//!
//! How each component works follows the design: a component is rows, bindings, handlers and requests (`05ah` step 2). It never runs every frame, never
//! knows where it is on the canvas, never calls the backend and waits, and owns nothing that
//! outlives its scope.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`information`] | the Information page: the build, updates, sync activity |
//! | [`inspection`] | the five toggles and the inspected element's wiring |
//! | [`influence`] | "Rules affecting a Sand": the report and its controls |
//! | [`source`], [`outline`] | the Source view and its outline of documents |
//! | [`source_card`] | a Record's source card: its resource, related sources and Records, declared controls |
//! | [`sources`] | the Sync Castle's "Sources" section: previews, importing, reviewed Karma, folder actions |
//! | [`queries`], [`actions`], [`runs`] | the typed contract with the Program's adapter |
//!
//! The Program installs the components once ([`Insight::install`]) and gives the edit panel its pages
//! ([`Insight::information_page`], [`Insight::inspection_toggles`], [`Insight::influence_report`]).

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

/// Fields the components read beyond the Program's Record fields, by name: the Program's catalogue must
/// name them (`05x`: Content never hard-codes an id). Insight's range there is 500–539: what a row
/// of one of its queries is, and the JSON text of everything else it holds.
pub const FIELDS: [&str; 2] = ["insight_kind", "insight_data"];

use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use std::rc::Rc;

/// What a native item of the Insight components is.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The Source view (SV1–SV86).
    Source(source::SourceDef),
}

/// What the components share apart from any page's rows.
struct Shared {
    sources: Rc<source::Store>,
    /// An address a Source view handed to the next "Sources" section built (SV52).
    handed: Rc<sources::Handed>,
    information: Rc<information::State>,
    inspection: Rc<inspection::State>,
    influence: Rc<influence::State>,
}

/// The installed components and the state they keep apart from their rows.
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
    /// Installs the components into Content's state. The Program's field catalogue (`World::schema`)
    /// should name [`FIELDS`] before the first page is built.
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

    /// The program runs as a Park session: an installed update waits for the user to log out
    /// (IF16, IF20).
    pub fn set_park_session(&self, w: &mut World, on: bool) {
        self.shared.information.set_park(w, on);
    }

    /// The Program's rule settings (and an evaluation of its own, if it has one) for the influence
    /// report. Given before the first report is built; later, use [`Insight::give_rules`].
    pub fn set_rules(&self, rules: Rc<dyn influence::Rules>) {
        self.shared.influence.set_rules(rules);
    }

    /// As [`Insight::set_rules`], and a report already built shows its rule controls at once.
    pub fn give_rules(&self, w: &mut World, rules: Rc<dyn influence::Rules>) {
        self.shared.influence.give_rules(w, rules);
    }

    /// The edit panel's Information page (`lince_component_hosts::InformationPage`).
    pub fn information_page(&self, w: &mut World, page: NodeIdx) {
        information::page(w, &self.shared.information, page);
    }

    /// The "Sync activity" section alone (IF26), for the Sync Castle.
    pub fn sync_activity(&self, w: &mut World, parent: NodeIdx) {
        information::sync_activity(w, &self.shared.information, parent);
    }

    /// The Sync Castle's "Sources" section (SV5, SV37–SV55): previews, importing, the reviewed
    /// Karma and the folder actions. The Program builds it where the Castle hosts "Sync activity"
    /// (`lince_component_hosts::SyncActivity`), before that section.
    pub fn sources_section(&self, w: &mut World, parent: NodeIdx) {
        sources::section(w, &self.shared.handed, parent);
    }

    /// "Import through Sync" (SV52): the next "Sources" section built opens `address`. The
    /// Program calls it when it hears [`sources::IMPORT_THROUGH_SYNC`], then adds a Sync Castle.
    pub fn hand_source(&self, address: std::sync::Arc<str>) {
        self.shared.handed.give(address);
    }

    /// Inspection's toggles on the General page (`lince_component_hosts::InspectionToggles`).
    pub fn inspection_toggles(&self, w: &mut World, row: NodeIdx, workspace: u8) {
        inspection::toggles(w, &self.shared.inspection, row, workspace);
    }

    /// The influence report on the General page (`lince_component_hosts::InfluenceReport`).
    pub fn influence_report(&self, w: &mut World, section: NodeIdx, workspace: u8) {
        influence::report(w, &self.shared.influence, section, workspace);
    }

    /// The source card of `record` (`lince_component_hosts::RecordSourceCard`), under `parent`.
    pub fn record_source_card(
        &self,
        w: &mut World,
        parent: NodeIdx,
        record: lince_content::bus::RecordId,
    ) {
        source_card::card(w, parent, record);
    }

    /// The builder of an item of `kind`.
    pub fn builder(&self, kind: Kind) -> Builder {
        match kind {
            Kind::Source(def) => source::source(self.shared.sources.clone(), def),
        }
    }

    /// A Source view's settings to save with the workspace (SV81).
    pub fn source_settings(&self, w: &World, item: ItemId) -> Option<source::SourceDef> {
        self.shared.sources.settings(w, item)
    }

    /// An item was closed: its kept state goes (SV85). The Program then removes the item.
    pub fn close(&self, w: &mut World, item: ItemId) {
        self.shared.sources.forget(w, item);
    }
}
