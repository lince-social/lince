pub mod actions;
pub mod castle;
pub mod civil;
pub mod clock;
pub mod draw;
pub mod form;
pub mod frequency;
pub mod karma;
pub mod queries;
pub mod runs;

pub const FIELDS: [&str; 19] = [
    "estimate_min",
    "spent_seconds",
    "running_since",
    "work_logs",
    "schedule_category",
    "from_ms",
    "until_ms",
    "schedule_preview",
    "queue_offset_ms",
    "queue_duration_ms",
    "intended_at_ms",
    "origin_rule",
    "schedule_status",
    "rule_state",
    "karma_condition",
    "karma_threshold",
    "karma_consequence",
    "karma_links",
    "life_data",
];

use lince_content::bus::RecordId;
use lince_content::reactive::{RtExt, ScopeId};
use lince_content::rows::NodeIdx;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::schedule::UtcOnly;
pub use lince_controls::schedule::Zones;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    TimeCastle(castle::CastleDef),
    Karma(karma::KarmaDef),
    Frequency(frequency::FrequencyDef),
}

pub type RecordRow = Rc<dyn Fn(&mut World, NodeIdx, RecordId)>;

struct Shared {
    #[expect(
        dead_code,
        reason = "the components' kept state is made under it as they land"
    )]
    scope: ScopeId,
    clock: Rc<clock::Clock>,
    zones: Rc<RefCell<Rc<dyn Zones>>>,
    castles: Rc<castle::Store>,
    karmas: Rc<karma::Store>,
    frequencies: Rc<frequency::Store>,
}

#[derive(Clone)]
pub struct Life {
    shared: Rc<Shared>,
}

impl std::fmt::Debug for Life {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Life").finish_non_exhaustive()
    }
}

impl Life {
    pub fn install(w: &mut World) -> Life {
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let clock = w.within(scope, clock::Clock::new);
        let zones: Rc<RefCell<Rc<dyn Zones>>> = Rc::new(RefCell::new(Rc::new(UtcOnly)));
        let castles = Rc::new(castle::Store::default());
        let cues = w.within(scope, |w| castle::cues::Cues::new(w, clock.clone()));
        castles.set_cues(cues);
        Life {
            shared: Rc::new(Shared {
                scope,
                clock,
                zones,
                castles,
                karmas: Rc::new(karma::Store::default()),
                frequencies: Rc::new(frequency::Store::default()),
            }),
        }
    }

    pub fn clock(&self) -> Rc<clock::Clock> {
        self.shared.clock.clone()
    }

    pub fn set_zones(&self, zones: Rc<dyn Zones>) {
        *self.shared.zones.borrow_mut() = zones;
    }

    pub fn set_speech(&self, speech: castle::cues::Speech) {
        if let Some(cues) = self.shared.castles.cues() {
            cues.set_speech(speech);
        }
    }

    #[expect(
        clippy::type_complexity,
        reason = "a host's callback, spelled where it is installed"
    )]
    pub fn projection_preview(&self) -> Rc<dyn Fn(&mut World, NodeIdx, ItemId)> {
        castle::preview::listener()
    }

    pub fn builder(&self, kind: Kind) -> Builder {
        match kind {
            Kind::TimeCastle(def) => castle::castle(
                self.shared.castles.clone(),
                self.shared.clock.clone(),
                self.shared.zones.clone(),
                def,
            ),
            Kind::Karma(def) => {
                karma::karma(self.shared.karmas.clone(), self.shared.clock.clone(), def)
            }
            Kind::Frequency(def) => frequency::frequency(
                self.shared.frequencies.clone(),
                self.shared.clock.clone(),
                def,
            ),
        }
    }

    pub fn castle_settings(&self, w: &World, item: ItemId) -> Option<castle::CastleDef> {
        self.shared.castles.settings(w, item)
    }

    pub fn set_castle_source(&self, w: &mut World, item: ItemId, source: Arc<str>, name: Arc<str>) {
        self.shared.castles.set_source(w, item, source, name);
    }

    pub fn set_castle_schedule(
        &self,
        w: &mut World,
        item: ItemId,
        source: Arc<str>,
        order: Arc<str>,
        name: Arc<str>,
    ) {
        self.shared
            .castles
            .set_schedule(w, item, source, order, name);
    }

    pub fn castle_say(&self, w: &mut World, item: ItemId, text: &str) {
        self.shared.castles.say(w, item, text);
    }

    pub fn karma_settings(&self, w: &World, item: ItemId) -> Option<karma::KarmaDef> {
        self.shared.karmas.settings(w, item)
    }

    pub fn karma_open_paused_history(&self, w: &mut World, item: ItemId) -> bool {
        self.shared.karmas.open_paused_history(w, item)
    }

    pub fn frequency_settings(&self, w: &World, item: ItemId) -> Option<frequency::FrequencyDef> {
        self.shared.frequencies.settings(w, item)
    }

    pub fn close(&self, w: &mut World, item: ItemId) {
        self.shared.castles.forget(w, item);
        self.shared.karmas.forget(w, item);
        self.shared.frequencies.forget(w, item);
    }

    pub fn work_timer_row(&self) -> RecordRow {
        let clock = self.shared.clock.clone();
        Rc::new(move |w: &mut World, parent, record| {
            castle::timer::field(&clock, w, parent, record);
        })
    }

    pub fn work_logs_row(&self) -> RecordRow {
        let clock = self.shared.clock.clone();
        Rc::new(move |w: &mut World, parent, record| {
            castle::timer::logs(&clock, w, parent, record);
        })
    }
}
