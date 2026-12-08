//! The time and habit components on the content core (`05q` package E, order 6): the Time Castle with
//! the work timer and time limits, the Karma Castle, frequency, trust and instinct. Each component
//! depends on `lince-content` (and the shared controls of `lince-controls`) only (`05x`).
//!
//! How each component works follows the design: a component is rows, bindings, handlers and requests (`05ah` step 2). It never runs every frame, never
//! knows where it is on the canvas, never keeps its own copy of a Record, never calls the backend
//! and waits, and owns nothing that outlives its scope. Time passes through one shared second
//! ([`clock::Clock`]) that ticks only while a readout on screen reads it (`05ab` §3).
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`clock`] | the shared second, armed only while read |
//! | [`civil`] | civil time without a zone database; the countdown text |
//! | [`draw`] | curves as strokes, joints closed at any zoom |
//! | [`castle`] | the Time Castle: its face, schedule, countdowns, sound cues, work timer and time limits |
//! | [`karma`] | the Karma Castle: its rule table and its panels |
//! | [`frequency`] | the Frequency Castle: the shared frequencies and their form |
//! | [`form`] | what panels share: kept form texts, questions asked of the Cell, live lists |
//! | [`queries`], [`actions`], [`runs`] | the typed contract with the Program's adapter |
//!
//! The Program installs the components once ([`Life::install`]).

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

/// Fields the components read beyond the Program's Record fields, by name: the Program's catalogue must
/// name them (`05x`: Content never hard-codes an id). Life's range there is 80–139, in this order:
/// the work fields (shared with the Record view), the Time Castle's Schedule rows, the Karma
/// rules, and `life_data`: the JSON text of a live list's row (`queries::LifeQuery::Rows`).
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
/// The time-zone database the Program gives the components (`Life::set_zones`), as the schedule editor's.
pub use lince_controls::schedule::Zones;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// What a native item of the Life components is.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The Time Castle (TC1–TC106), with its stopwatch (WT).
    TimeCastle(castle::CastleDef),
    /// The Karma Castle (K1–K144).
    Karma(karma::KarmaDef),
    /// The Frequency Castle (F1–F62).
    Frequency(frequency::FrequencyDef),
}

/// A row a host builds for a Record (the Record view's work timer and work log).
pub type RecordRow = Rc<dyn Fn(&mut World, NodeIdx, RecordId)>;

/// What the components share apart from any item's rows.
struct Shared {
    /// Owns the state that outlives items (the clock's second).
    #[expect(
        dead_code,
        reason = "the components' kept state is made under it as they land"
    )]
    scope: ScopeId,
    clock: Rc<clock::Clock>,
    /// The Program's time-zone database (`UtcOnly` until it gives one).
    zones: Rc<RefCell<Rc<dyn Zones>>>,
    castles: Rc<castle::Store>,
    karmas: Rc<karma::Store>,
    frequencies: Rc<frequency::Store>,
}

/// The installed components and the state they keep apart from their rows.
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
    /// Installs the components into Content's state. The Program's field catalogue (`World::schema`)
    /// should name [`FIELDS`] before the first component is built.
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

    /// The shared second (a test replaces its wall clock with [`clock::Clock::set_source`]).
    pub fn clock(&self) -> Rc<clock::Clock> {
        self.shared.clock.clone()
    }

    /// The Program's time-zone database (the backend's `nucleus::schedule`), for clocks built from
    /// now on; without one only UTC is known.
    pub fn set_zones(&self, zones: Rc<dyn Zones>) {
        *self.shared.zones.borrow_mut() = zones;
    }

    /// The Program's speech for the Time Castle's spoken titles (TC82, TC86): without one, a
    /// spoken cue reports "Title speech is unavailable".
    pub fn set_speech(&self, speech: castle::cues::Speech) {
        if let Some(cues) = self.shared.castles.cues() {
            cues.set_speech(speech);
        }
    }

    /// The projection preview a listening Area hosts (TC62): `(world, anchor, area)`, for the
    /// Program to install under `lince_component_hosts::ProjectionPreview`.
    #[expect(
        clippy::type_complexity,
        reason = "a host's callback, spelled where it is installed"
    )]
    pub fn projection_preview(&self) -> Rc<dyn Fn(&mut World, NodeIdx, ItemId)> {
        castle::preview::listener()
    }

    /// The builder of an item of `kind`.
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

    /// A Time Castle's settings to save with the workspace (TC94).
    pub fn castle_settings(&self, w: &World, item: ItemId) -> Option<castle::CastleDef> {
        self.shared.castles.settings(w, item)
    }

    /// The schedule source the Program's editor saved for a Time Castle (TC90), after its
    /// `castle::EDIT_SCHEDULE_SOURCE` event: the Protein's filters and its name.
    pub fn set_castle_source(&self, w: &mut World, item: ItemId, source: Arc<str>, name: Arc<str>) {
        self.shared.castles.set_source(w, item, source, name);
    }

    /// The schedule source and the work order the clock's query editor ran (TC88–TC90), after its
    /// `castle::EDIT_SCHEDULE_SOURCE` event: a Protein's filters as JSON text (empty: every
    /// Record), its assertion sorts ("#task desc, …") and the source's name.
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

    /// A message on a Time Castle's status line (why its source editor's query was not taken).
    pub fn castle_say(&self, w: &mut World, item: ItemId, text: &str) {
        self.shared.castles.say(w, item, text);
    }

    /// A Karma Castle's settings to save with the workspace (K26).
    pub fn karma_settings(&self, w: &World, item: ItemId) -> Option<karma::KarmaDef> {
        self.shared.karmas.settings(w, item)
    }

    /// Opens a Karma Castle's history of the rule last paused in it (a lesson's "pause a rule"
    /// step, K68); false when none was paused there.
    pub fn karma_open_paused_history(&self, w: &mut World, item: ItemId) -> bool {
        self.shared.karmas.open_paused_history(w, item)
    }

    /// A Frequency Castle's settings to save with the workspace (F56).
    pub fn frequency_settings(&self, w: &World, item: ItemId) -> Option<frequency::FrequencyDef> {
        self.shared.frequencies.settings(w, item)
    }

    /// An item was closed: its kept state goes (TC101). The Program then removes the item.
    pub fn close(&self, w: &mut World, item: ItemId) {
        self.shared.castles.forget(w, item);
        self.shared.karmas.forget(w, item);
        self.shared.frequencies.forget(w, item);
    }

    /// The Record view's "Work timer" row (WT3), for the Record components' host slot.
    pub fn work_timer_row(&self) -> RecordRow {
        let clock = self.shared.clock.clone();
        Rc::new(move |w: &mut World, parent, record| {
            castle::timer::field(&clock, w, parent, record);
        })
    }

    /// The Record view's work-log list (WT16–WT21), for the Record components' host slot.
    pub fn work_logs_row(&self) -> RecordRow {
        let clock = self.shared.clock.clone();
        Rc::new(move |w: &mut World, parent, record| {
            castle::timer::logs(&clock, w, parent, record);
        })
    }
}
