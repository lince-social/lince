//! The Time Castle (`05ab`; parity TC): a clock face for the work ahead — coiled (a dial) or
//! straight (a timeline) — with bands of scheduled work, the hand, the digital time, an upcoming
//! list with countdowns, and its controls (the clock's settings, the agenda, the stopwatch, sound).
//!
//! **How time passes** (`05ab` §3, TC13–TC16): the Stage turns the moving cursor or the fixed
//! cursor's dial from its monotonic clock. The shared second ([`crate::clock::Clock`]) drives the
//! digits and countdowns. It also checks when a schedule boundary or major tick changes what the
//! dial draws, and when partly clipped bands are due to be redrawn on the seam.
//!
//! **Its data** (TC17–TC31): one live Schedule query over a window that slides every five minutes
//! (`LifeQuery::Schedule`); while a new window loads, the entries shown stay (TC29 changed).
//! Completing an entry (Space) writes its Record's quantity 0 and hides it at once; a refusal brings
//! it back with its reason (TC54 changed).

pub mod bands;
pub mod cards;
pub mod cues;
pub mod entries;
pub mod face;
pub mod geometry;
pub mod panel;
pub mod preview;
pub mod timer;

use crate::civil::{self, DAY, MINUTE, SECOND};
use crate::clock::Clock;
use crate::queries::LifeQuery;
use entries::{Category, Entry, Origin};
use face::Look;
use geometry::{Cursor, Geometry, Mode};
use lince_content::bus::{FieldId, RecordId, RowKey, SubDemand, SubId, Value};
use lince_content::reactive::{EventName, Host, Memo, RtExt, ScopeId, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, Dir, LayoutStyle, Sizing, Visual};
use lince_content::text::keys::keysym;
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, Ease, Spin, World};
use lince_controls::look::{self, INK, MUTED};
use lince_controls::schedule::Zones;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

/// The event a selection emits in the clock's scope (TC58), with the selected Record (`RecordId`).
pub const RECORD_SELECTED: &str = "Record selected";
/// "Try another date" on an agenda entry (TC78, changed): its Record (`RecordId`).
pub const OPEN_WHAT_IF: &str = "open-what-if";
/// "Open originating rule" (TC62, changed): the rule's uid (`Arc<str>`).
pub const OPEN_RULE: &str = "open-rule";
/// "Theme and tokens" (TC68, changed): the clock's item (`ItemId`).
pub const CUSTOMISE_ITEM: &str = "customise-item";
/// "Schedule source" (TC88, changed): the clock's item (`ItemId`); the Program opens the source
/// editor and answers with [`crate::Life::set_castle_source`].
pub const EDIT_SCHEDULE_SOURCE: &str = "edit-schedule-source";
/// The operation the tutorial may ask for or forbid when Space completes an entry (TC54).
pub const OP_COMPLETE: &str = "complete a scheduled entry";

/// How far the window slides at a time (TC18, TC29).
pub const SLIDE_MS: i64 = 5 * MINUTE;
/// The longest aperture: 366 days less 10 minutes (TC71).
pub const MAX_APERTURE_MS: i64 = 366 * DAY - 10 * MINUTE;
/// A new clock's size (TC1).
pub const SIZE: [f32; 2] = [420.0, 420.0];

/// How the bands' cards show (TC39, TC44): floating beside the face ([`cards`]), or one at a time
/// under the pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cards {
    #[default]
    Floating,
    Hover,
}

/// The sound at each start (TC81).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SoundMode {
    #[default]
    Off,
    Blip,
    Speak,
}

/// The sound settings (TC81, TC94): saved; the cues they ask for are [`cues`]' (TC82–TC87).
#[derive(Clone, Debug, PartialEq)]
pub struct SoundDef {
    pub mode: SoundMode,
    /// 0–100, in steps of 10 (default 60).
    pub volume: u8,
    /// A voice id; empty: the system voice.
    pub voice: Arc<str>,
}

impl Default for SoundDef {
    fn default() -> SoundDef {
        SoundDef {
            mode: SoundMode::Off,
            volume: 60,
            voice: Arc::from(""),
        }
    }
}

/// The open tab of the controls (TC66).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Clock,
    Agenda,
    Stopwatch,
    Sound,
}

/// A Time Castle's settings, saved with the workspace (TC94): plain data the Program keeps and gives
/// back. The horizon is the aperture (TC71).
#[derive(Clone, Debug, PartialEq)]
pub struct CastleDef {
    /// The schedule's subscription.
    pub sub: SubId,
    /// The stopwatch Record's subscription (WT10).
    pub timer_sub: SubId,
    pub mode: Mode,
    pub cursor: Cursor,
    pub aperture_ms: i64,
    /// An IANA zone; a new clock gets the device's from the Program, "UTC" otherwise (TC97).
    pub zone: Arc<str>,
    /// The schedule source's filters (a Protein's `where`, JSON); empty: every Record (TC17).
    pub source: Arc<str>,
    /// The source's name for the "Now" line (TC73); empty: "Local schedule".
    pub source_name: Arc<str>,
    /// The work order's assertion keys; empty: "#task desc" (TC19).
    pub order: Arc<str>,
    pub cards: Cards,
    pub physics: bool,
    pub past_tasks: bool,
    pub sound: SoundDef,
    pub timer: timer::TimerDef,
}

impl CastleDef {
    /// A new clock's settings (TC97): one hour, coiled, the cursor moving, cards floating, physics
    /// on, past tasks on, sound off, every Record of the local Cell.
    pub fn new(sub: SubId, timer_sub: SubId, zone: &str) -> CastleDef {
        CastleDef {
            sub,
            timer_sub,
            mode: Mode::Coiled,
            cursor: Cursor::Moving,
            aperture_ms: civil::HOUR,
            zone: Arc::from(if zone.is_empty() { "UTC" } else { zone }),
            source: Arc::from(""),
            source_name: Arc::from(""),
            order: Arc::from(""),
            cards: Cards::Floating,
            physics: true,
            past_tasks: true,
            sound: SoundDef::default(),
            timer: timer::TimerDef::default(),
        }
    }
}

/// What a clock keeps apart from its rows (`05ah` step 2): its settings as signals and its view
/// state; it survives the item being released and rebuilt.
pub(crate) struct Kept {
    pub sub: SubId,
    pub mode: Signal<Mode>,
    pub cursor: Signal<Cursor>,
    pub aperture: Signal<i64>,
    pub zone: Signal<Arc<str>>,
    pub source: Signal<Arc<str>>,
    pub source_name: Signal<Arc<str>>,
    pub order: Signal<Arc<str>>,
    pub cards: Signal<Cards>,
    pub physics: Signal<bool>,
    pub past: Signal<bool>,
    pub sound: Signal<SoundDef>,
    pub controls: Signal<bool>,
    /// The straight face's peek was closed (TC63); a new selection shows it again.
    pub peek_closed: Signal<bool>,
    pub tab: Signal<Tab>,
    /// The selected entry, by row key (TC57–TC59), and its Record (the selection follows the
    /// Record when a projection turns into it).
    pub selected: Signal<Option<(RowKey, RecordId)>>,
    /// The upcoming list's active row (TC52–TC53).
    pub active: Signal<u32>,
    /// A message for the status line; empty: the schedule's state.
    pub status: Signal<Arc<str>>,
    /// Records completed here and not yet confirmed: hidden at once (TC54 changed).
    pub done: Signal<Rc<Vec<RecordId>>>,
    /// The Clock tab's two fields' text while the controls are closed (TC66).
    pub aperture_text: RefCell<Arc<str>>,
    pub zone_text: RefCell<Arc<str>>,
    /// The bands drawn, by entry key, with the points a press is measured against (TC57): the
    /// dial, seam and cursor, each in its own space.
    pub hits: RefCell<[Hits; 3]>,
    /// The turn the Stage gives a fixed cursor's dial, with the instant the dial is drawn for
    /// (`None`: the dial stands still).
    pub turn: Cell<Option<(i64, Spin)>>,
    /// The clockwise turn of the moving cursor and the bands that travel with it.
    cursor_turn: Cell<Option<(i64, Spin)>>,
    /// The floating cards placed and what each says (TC39–TC46).
    pub floating: cards::Kept,
    pub timer: Rc<timer::Kept>,
}

/// The bands drawn in a layer: each entry's key and the points a press is measured against.
pub(crate) type Hits = Vec<(RowKey, Vec<[f32; 2]>)>;

/// The clocks' kept state, by item, outside every item's scope.
#[derive(Default)]
pub struct Store {
    kept: PerItem<Kept>,
    /// The cue service every clock hands its cues to (TC82–TC87), once the components are installed.
    cues: std::cell::OnceCell<Rc<cues::Cues>>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("castle::Store")
            .field("items", &self.kept.items())
            .finish()
    }
}

impl Store {
    pub(crate) fn kept(&self, w: &mut World, item: ItemId, def: &CastleDef) -> Rc<Kept> {
        self.kept.get_or_make(w, item, |w| Kept {
            sub: def.sub,
            mode: w.signal(def.mode),
            cursor: w.signal(def.cursor),
            aperture: w.signal(def.aperture_ms.clamp(SECOND, MAX_APERTURE_MS)),
            zone: w.signal(def.zone.clone()),
            source: w.signal(def.source.clone()),
            source_name: w.signal(def.source_name.clone()),
            order: w.signal(def.order.clone()),
            cards: w.signal(def.cards),
            physics: w.signal(def.physics),
            past: w.signal(def.past_tasks),
            sound: w.signal(def.sound.clone()),
            controls: w.signal(false),
            peek_closed: w.signal(false),
            tab: w.signal(Tab::Clock),
            selected: w.signal(None),
            active: w.signal(0u32),
            status: w.signal(Arc::<str>::from("Loading schedule")),
            done: w.signal(Rc::new(Vec::new())),
            aperture_text: RefCell::new(Arc::from(minutes_text(def.aperture_ms))),
            zone_text: RefCell::new(def.zone.clone()),
            hits: RefCell::new(Default::default()),
            turn: Cell::new(None),
            cursor_turn: Cell::new(None),
            floating: cards::Kept::new(w),
            timer: timer::Kept::new(w, def.timer_sub, &def.timer),
        })
    }

    /// The cue service the clocks built from now on hand their cues to; the first one stays.
    pub fn set_cues(&self, cues: Rc<cues::Cues>) {
        let _ = self.cues.set(cues);
    }

    /// The cue service, if one was given.
    pub fn cues(&self) -> Option<Rc<cues::Cues>> {
        self.cues.get().cloned()
    }

    /// The settings to save with the workspace (TC94).
    pub fn settings(&self, w: &World, item: ItemId) -> Option<CastleDef> {
        let k = self.kept.get(w, item)?;
        let p = |w: &World| {
            Some((
                w.peek(k.mode)?,
                w.peek(k.cursor)?,
                w.peek(k.aperture)?,
                w.peek(k.zone)?,
                w.peek(k.source)?,
                w.peek(k.source_name)?,
                w.peek(k.order)?,
            ))
        };
        let (mode, cursor, aperture_ms, zone, source, source_name, order) = p(w)?;
        Some(CastleDef {
            sub: k.sub,
            timer_sub: k.timer.sub,
            mode,
            cursor,
            aperture_ms,
            zone,
            source,
            source_name,
            order,
            cards: w.peek(k.cards)?,
            physics: w.peek(k.physics)?,
            past_tasks: w.peek(k.past)?,
            sound: w.peek(k.sound)?,
            timer: k.timer.settings(w),
        })
    }

    /// A new schedule source from the Program's editor (TC90): its filters and name.
    pub fn set_source(&self, w: &mut World, item: ItemId, source: Arc<str>, name: Arc<str>) {
        if let Some(k) = self.kept.get(w, item) {
            w.set(k.source, source);
            w.set(k.source_name, name);
            w.set(k.selected, None);
            w.set(k.status, Arc::from("Schedule source saved"));
        }
    }

    /// A new schedule source with its work order (TC88–TC90): the editor's filters, its
    /// assertion sorts ("#task desc, …"; empty: "#task" descending) and the source's name.
    pub fn set_schedule(
        &self,
        w: &mut World,
        item: ItemId,
        source: Arc<str>,
        order: Arc<str>,
        name: Arc<str>,
    ) {
        if let Some(k) = self.kept.get(w, item) {
            w.set(k.order, order);
        }
        self.set_source(w, item, source, name);
    }

    /// A message on the clock's status line (the source editor's refusal, TC90).
    pub fn say(&self, w: &mut World, item: ItemId, text: &str) {
        if let Some(k) = self.kept.get(w, item) {
            w.set(k.status, Arc::from(text));
        }
    }

    /// The clock was closed: its cards and its kept state go with it (TC46, TC101).
    pub fn forget(&self, w: &mut World, item: ItemId) {
        if let Some(k) = self.kept.get(w, item) {
            k.floating.clear(w, item);
            k.floating.unhover(w);
        }
        if let Some(cues) = self.cues() {
            cues.cancel(w, item);
        }
        self.kept.forget(w, item);
    }
}

/// "60" for an hour (the aperture field, TC70–TC71).
pub fn minutes_text(ms: i64) -> String {
    if ms % MINUTE == 0 {
        (ms / MINUTE).to_string()
    } else {
        format!("{}", ms as f64 / MINUTE as f64)
    }
}

/// The field ids the castle reads, by name (`05x`).
#[derive(Clone, Copy)]
struct Fields {
    head: Option<FieldId>,
    quantity: Option<FieldId>,
    origin: Option<FieldId>,
    record: Option<FieldId>,
    category: Option<FieldId>,
    from: Option<FieldId>,
    until: Option<FieldId>,
    preview: Option<FieldId>,
    queue_offset: Option<FieldId>,
    queue_duration: Option<FieldId>,
    estimate: Option<FieldId>,
    start_date: Option<FieldId>,
    due_date: Option<FieldId>,
    intended: Option<FieldId>,
    rule: Option<FieldId>,
    status: Option<FieldId>,
}

impl Fields {
    fn of(w: &World) -> Fields {
        let s = |n: &str| w.schema.id(n);
        Fields {
            head: s("head"),
            quantity: s("quantity"),
            origin: s("origin"),
            record: s("source_record"),
            category: s("schedule_category"),
            from: s("from_ms"),
            until: s("until_ms"),
            preview: s("schedule_preview"),
            queue_offset: s("queue_offset_ms"),
            queue_duration: s("queue_duration_ms"),
            estimate: s("estimate_min"),
            start_date: s("start_date"),
            due_date: s("due_date"),
            intended: s("intended_at_ms"),
            rule: s("origin_rule"),
            status: s("schedule_status"),
        }
    }

    fn all(&self) -> Vec<FieldId> {
        [
            self.head,
            self.quantity,
            self.origin,
            self.record,
            self.category,
            self.from,
            self.until,
            self.preview,
            self.queue_offset,
            self.queue_duration,
            self.estimate,
            self.start_date,
            self.due_date,
            self.intended,
            self.rule,
            self.status,
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

fn cell(w: &mut World, r: RecordId, f: Option<FieldId>) -> Value {
    f.map_or(Value::None, |f| w.cell(r, f))
}

fn int(v: &Value) -> Option<i64> {
    match v {
        Value::Int(i) => Some(*i),
        Value::Float(x) if x.is_finite() => Some(*x as i64),
        _ => None,
    }
}

fn text(v: &Value) -> Arc<str> {
    match v {
        Value::None => Arc::from(""),
        v => v.display(),
    }
}

/// The schedule's entries from the query's rows (TC17–TC27), without the Records completed here.
fn read_entries(w: &mut World, sub: SubId, f: Fields, done: &[RecordId]) -> Vec<Entry> {
    let keys = w.sub_keys(sub);
    let recs = w
        .store
        .subs
        .get(&sub)
        .map(|s| s.records.clone())
        .unwrap_or_default();
    let mut v = Vec::with_capacity(keys.len());
    for (i, key) in keys.into_iter().enumerate() {
        let r = recs.get(&key).copied().unwrap_or(key);
        let origin = text(&cell(w, r, f.origin));
        if &*origin == "status" {
            continue;
        }
        let record = match cell(w, r, f.record) {
            Value::Ids(ids) if !ids.is_empty() => ids[0],
            _ => r,
        };
        if done.contains(&record) {
            continue;
        }
        let from_ms = int(&cell(w, r, f.from)).unwrap_or(0);
        let until_ms = int(&cell(w, r, f.until));
        let queue = int(&cell(w, r, f.queue_offset))
            .map(|o| (o, int(&cell(w, r, f.queue_duration)).unwrap_or(0)));
        let date = |w: &mut World, f: Option<FieldId>| match cell(w, r, f) {
            Value::Date(d) => Some(d),
            _ => None,
        };
        let rule = text(&cell(w, r, f.rule));
        v.push(Entry {
            key,
            record,
            title: entries::first_line(&text(&cell(w, r, f.head))),
            category: Category::parse(&text(&cell(w, r, f.category))),
            origin: Origin::parse(&origin),
            preview: matches!(cell(w, r, f.preview), Value::Bool(true)),
            from_ms,
            until_ms,
            queue,
            quantity: text(&cell(w, r, f.quantity)),
            estimate_min: int(&cell(w, r, f.estimate)),
            dates: (date(w, f.start_date), date(w, f.due_date)),
            intended_ms: int(&cell(w, r, f.intended)),
            rule: (!rule.is_empty()).then_some(rule),
            order: i as u32,
        });
    }
    v
}

/// The future simulation's state (TC91), from the status row.
fn simulation_text(code: &str) -> Option<&'static str> {
    Some(match code {
        "ready" => "Future simulation ready",
        "updating" => "Updating future simulation",
        "incomplete:budget" => {
            "Future simulation reached its limit; shorten the window or narrow the source"
        }
        "incomplete:unavailable-runtime" => {
            "Future simulation unavailable; showing scheduled Records"
        }
        "incomplete:external-effects" => {
            "Future simulation stops at work that needs external services"
        }
        "incomplete:rule-failure" => "Future simulation stops at a rule error",
        "incomplete:past-window" => "Only current and future work can be projected",
        "incomplete:unsupported-filter" => "This source filter cannot be projected",
        "incomplete:unsupported-unit" => "Future simulation cannot project this unit change",
        _ => return None,
    })
}

/// The future simulation's state as the schedule's status row says it ("ready", "updating", …),
/// tracked.
fn simulation_code(w: &mut World, sub: SubId) -> Option<Arc<str>> {
    let f = w.schema.id("schedule_status")?;
    let keys = w.sub_keys(sub);
    let recs = w
        .store
        .subs
        .get(&sub)
        .map(|s| s.records.clone())
        .unwrap_or_default();
    keys.into_iter().find_map(
        |key| match w.cell(recs.get(&key).copied().unwrap_or(key), f) {
            Value::Text(code) if !code.is_empty() => Some(code),
            _ => None,
        },
    )
}

/// The offset of `zone` from UTC at `at`, from the Program's zone database (`None`: unknown zone).
pub fn offset_ms(zones: &dyn Zones, zone: &str, at: i64) -> Option<i64> {
    let at = at - at.rem_euclid(SECOND);
    let (h, m, s) = civil::hms(at, 0);
    let (y, mo, d) = civil::civil_from_days(at.div_euclid(DAY));
    let iso = format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z");
    let (date, time) = zones.in_zone(&iso, zone)?;
    let (ly, lm, ld) = lince_controls::schedule::parse_date(&date)?;
    let mut parts = time.split(['.', ':']).map(|p| p.parse::<i64>().ok());
    let (th, tm, ts) = (parts.next()??, parts.next()??, parts.next()??);
    let local =
        civil::days_from_civil(ly, lm, ld) * DAY + th * civil::HOUR + tm * MINUTE + ts * SECOND;
    Some(local - at)
}

/// What one build of a clock shares between its parts.
pub(crate) struct Ctx {
    pub k: Rc<Kept>,
    pub item: ItemId,
    pub scope: ScopeId,
    pub clock: Rc<Clock>,
    pub zones: Rc<dyn Zones>,
    pub entries: Memo<Rc<Vec<Entry>>>,
    /// The zone's offset now, ms (`None`: an unknown zone).
    pub offset: Memo<Option<i64>>,
    pub selected_event: EventName,
    pub what_if: EventName,
    pub open_rule: EventName,
    pub customise: EventName,
    pub edit_source: EventName,
    pub quantity: Option<FieldId>,
    /// The cue service (TC82–TC87); none in a store that was given none.
    pub cues: Option<Rc<cues::Cues>>,
    /// The frame: the clock's focusable node.
    pub frame: Option<NodeIdx>,
}

impl Ctx {
    fn say(&self, w: &mut World, msg: &str) {
        w.set(self.k.status, Arc::from(msg));
    }

    /// Selects an entry (TC57–TC58): "Record selected" with its Record, in the clock's scope. A
    /// projection preview has no Record yet: "Projection selected" goes instead, with what a
    /// listening Area's preview panel says (TC62, [`preview`]).
    pub fn select(&self, w: &mut World, e: &Entry) {
        w.set(self.k.selected, Some((e.key, e.record)));
        w.set(self.k.peek_closed, false);
        if e.preview {
            let offset = w.read(self.offset).unwrap_or(0);
            let name = w.rt.event_name(preview::PROJECTION_SELECTED);
            w.emit(self.scope, name, Rc::new(preview::payload(e, offset)));
            return;
        }
        w.emit(self.scope, self.selected_event, Rc::new(e.record));
    }

    /// Completes an entry (TC54, changed): its Record's quantity 0, hidden at once; a refusal brings
    /// it back with its reason.
    pub fn complete(&self, w: &mut World, e: &Entry) {
        if e.preview {
            return self.say(w, "Projection previews are read only");
        }
        if !w.operation_allowed(OP_COMPLETE) {
            return self.say(w, "The tutorial does not allow completing this now");
        }
        let Some(q) = self.quantity else {
            return self.say(w, "Cell storage is unavailable");
        };
        let id = w.mutate(e.record, q, Value::Int(0));
        let mut done = w
            .peek(self.k.done)
            .map(|d| (*d).clone())
            .unwrap_or_default();
        done.push(e.record);
        w.set(self.k.done, Rc::new(done));
        self.say(w, "Saving quantity");
        w.report_operation(self.item, OP_COMPLETE);
        let (k, record) = (self.k.clone(), e.record);
        w.on_receipt(id, move |w, result| {
            if !w.rt_ref().signal_alive(k.done.id) {
                return;
            }
            match result {
                Ok(()) => {
                    w.set(k.status, Arc::from("Saved"));
                    let k2 = k.clone();
                    w.after(5 * 1_000_000_000, move |w| {
                        if w.rt_ref().signal_alive(k2.done.id) {
                            let mut d = w.peek(k2.done).map(|d| (*d).clone()).unwrap_or_default();
                            d.retain(|r| *r != record);
                            w.set(k2.done, Rc::new(d));
                        }
                    });
                }
                Err(reason) => {
                    let mut d = w.peek(k.done).map(|d| (*d).clone()).unwrap_or_default();
                    d.retain(|r| *r != record);
                    w.set(k.done, Rc::new(d));
                    w.set(k.status, reason);
                }
            }
        });
    }
}

/// The builder of a Time Castle item.
pub fn castle(
    store: Rc<Store>,
    clock: Rc<Clock>,
    zones: Rc<RefCell<Rc<dyn Zones>>>,
    def: CastleDef,
) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let k = store.kept(w, item, &def);
        let f = Fields::of(w);
        let sub = k.sub;
        let scope = w.current_scope();
        let zones_now: Rc<dyn Zones> = zones.borrow().clone();
        let c0 = clock.clone();
        let base = w.memo(move |w| {
            let now = c0.second(w) * SECOND;
            now - now.rem_euclid(SLIDE_MS)
        });
        w.keep_rows_on_reissue(sub);
        let k1 = k.clone();
        let fields: Arc<[FieldId]> = f.all().into();
        w.effect(move |w| {
            let (aperture, past, zone, order, source) = (
                w.get(k1.aperture),
                w.get(k1.past),
                w.get(k1.zone),
                w.get(k1.order),
                w.get(k1.source),
            );
            let base = w.read(base);
            let history = if past { aperture.min(366 * DAY) } else { 0 };
            let from = (base - history).div_euclid(SLIDE_MS) * SLIDE_MS;
            let q = LifeQuery::Schedule {
                from_ms: from,
                until_ms: base + aperture + 2 * SLIDE_MS,
                zone,
                order,
                source,
            }
            .to_query();
            let demand = SubDemand {
                live: true,
                window: 0..u32::MAX,
                fields: fields.clone(),
                keys_only: false,
            };
            w.untrack(|w| w.open_query(item, sub, q, demand));
        });
        let k2 = k.clone();
        let entries = w.memo(move |w| {
            let done = w.get(k2.done);
            let _ = w.sub_keys(sub);
            Rc::new(read_entries(w, sub, f, &done))
        });
        let k3 = k.clone();
        let z0 = zones_now.clone();
        let offset = w.memo(move |w| {
            let zone = w.get(k3.zone);
            let at = w.read(base);
            offset_ms(&*z0, &zone, at)
        });
        let cx = Rc::new(Ctx {
            k: k.clone(),
            item,
            scope,
            clock: clock.clone(),
            zones: zones_now,
            entries,
            offset,
            selected_event: w.rt.event_name(RECORD_SELECTED),
            what_if: w.rt.event_name(OPEN_WHAT_IF),
            open_rule: w.rt.event_name(OPEN_RULE),
            customise: w.rt.event_name(CUSTOMISE_ITEM),
            edit_source: w.rt.event_name(EDIT_SCHEDULE_SOURCE),
            quantity: f.quantity,
            cues: store.cues(),
            frame: None,
        });
        if let Some(cues) = cx.cues.clone() {
            let cx2 = cx.clone();
            w.effect(move |w| {
                let sound = w.get(cx2.k.sound);
                if sound.mode == SoundMode::Off {
                    w.untrack(|w| cues.cancel(w, item));
                    return;
                }
                let es = w.read(cx2.entries);
                let list = cues::of_entries(&es, &sound);
                w.untrack(|w| cues.refresh(w, item, list));
            });
        }
        let cx1 = cx.clone();
        w.effect(move |w| {
            let es = w.read(cx1.entries);
            let Some((key, record)) = w.untrack(|w| w.peek(cx1.k.selected)).flatten() else {
                return;
            };
            if es.iter().any(|e| e.key == key) {
                return;
            }
            if let Some(e) = es.iter().find(|e| e.record == record && !e.preview) {
                let e = e.clone();
                w.untrack(|w| cx1.select(w, &e));
            }
        });
        build_face(w, root, cx);
    })
}

/// The moments the layers are drawn for (see the module's doc).
struct Moments {
    /// The face's size, mode, cursor and aperture.
    shape: Memo<(Mode, Cursor, [u32; 2], i64)>,
    dial: Memo<i64>,
    seam: Memo<i64>,
}

fn geometry(shape: (Mode, Cursor, [u32; 2], i64), now: i64, offset: i64) -> Geometry {
    let (mode, cursor, size, aperture_ms) = shape;
    Geometry {
        mode,
        size: [size[0] as f32, size[1] as f32],
        now_ms: now,
        aperture_ms,
        phase: geometry::phase(cursor, now, offset, aperture_ms),
    }
}

/// The instants at which entries start, finish, become past points or come within the aperture.
fn boundaries(es: &[Entry], aperture: i64) -> Vec<i64> {
    let mut b = Vec::with_capacity(es.len() * 5);
    for e in es
        .iter()
        .filter(|e| e.queue.is_none() && e.category == Category::Timed)
    {
        b.push(e.from_ms);
        b.push(e.from_ms.saturating_sub(aperture).saturating_add(1));
        b.push(e.until_ms.unwrap_or(e.from_ms).saturating_add(1));
        if let Some(u) = e.until_ms {
            b.push(u);
            b.push(u.saturating_sub(aperture).saturating_add(1));
        }
    }
    b.sort_unstable();
    b.dedup();
    b
}

/// How far apart two moments of a turn are, ns, whole turns of `period_ms` aside.
fn apart(a: u64, b: u64, period_ms: i64) -> u64 {
    let period = (period_ms.max(1) as u64).saturating_mul(1_000_000);
    let d = a.abs_diff(b) % period;
    d.min(period - d)
}

/// The pre-rewrite clock's travel budget for pacing its hand, in device pixels.
const CLOCK_STEP_PX: f32 = 0.025;

fn unturn(p: [f32; 2], time: i64, turn: Option<(i64, Spin)>) -> [f32; 2] {
    let Some((drawn, turn)) = turn else { return p };
    let (sin, cos) = (-turn.rate * (time - drawn) as f64 / 1000.0).sin_cos();
    let dx = f64::from(p[0] - turn.pivot[0]);
    let dy = f64::from(p[1] - turn.pivot[1]);
    [
        turn.pivot[0] + (cos * dx - sin * dy) as f32,
        turn.pivot[1] + (sin * dx + cos * dy) as f32,
    ]
}

fn moments(w: &mut World, cx: &Rc<Ctx>) -> Moments {
    let (item, k) = (cx.item, cx.k.clone());
    let shape = w.memo(move |w| {
        let s = w.item_size(item);
        (
            w.get(k.mode),
            w.get(k.cursor),
            [s[0].max(1.0).round() as u32, s[1].max(1.0).round() as u32],
            w.get(k.aperture),
        )
    });
    let c = cx.clone();
    let bounds = w.memo(move |w| {
        let es = w.read(c.entries);
        let a = w.get(c.k.aperture);
        Rc::new(boundaries(&es, a))
    });
    let c = cx.clone();
    let dial = w.memo(move |w| {
        let now = c.clock.second(w) * SECOND;
        let sh = w.read(shape);
        let offset = w.read(c.offset).unwrap_or(0);
        let every = geometry(sh, now, offset).face_every_ms();
        let turned = if every == i64::MAX {
            i64::MIN
        } else {
            now - now.rem_euclid(every)
        };
        let step = (sh.3 / 12).max(1);
        let tick = now - (now + offset).rem_euclid(step);
        let b = w.read(bounds);
        let passed = b
            .partition_point(|&t| t <= now)
            .checked_sub(1)
            .map_or(i64::MIN, |i| b[i]);
        turned.max(tick).max(passed)
    });
    let c = cx.clone();
    let seam = w.memo(move |w| {
        let now = c.clock.second(w) * SECOND;
        let sh = w.read(shape);
        let offset = w.read(c.offset).unwrap_or(0);
        let every = geometry(sh, now, offset).seam_every_ms();
        let moved = if every == i64::MAX {
            i64::MIN
        } else {
            now - now.rem_euclid(every)
        };
        moved.max(w.read(dial))
    });
    Moments { shape, dial, seam }
}

fn build_face(w: &mut World, root: NodeIdx, cx: Rc<Ctx>) {
    let frame = w.node(
        root,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default()
        }
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    w.semantics(
        frame,
        Semantics {
            role: Role::Group,
            name: Some("Time Castle".into()),
            ..Default::default()
        },
    );
    let cx = Rc::new(Ctx {
        frame: Some(frame),
        ..clone_ctx(&cx)
    });
    let m = moments(w, &cx);
    let disc = w.node(frame, NodeKind::Box, LayoutStyle::default(), Visual::NONE);
    let c = cx.clone();
    w.effect(move |w| {
        let (mode, _, size, _) = w.read(m.shape);
        let g = Geometry {
            mode,
            size: [size[0] as f32, size[1] as f32],
            now_ms: 0,
            aperture_ms: 1,
            phase: 0.0,
        };
        let (r, ctr) = (g.radius(), g.centre());
        let on = mode == Mode::Coiled;
        let l = LayoutStyle {
            free_pos: [ctr[0] - r, ctr[1] - r],
            ..LayoutStyle::default()
        }
        .fixed(
            if on { 2.0 * r } else { 0.0 },
            if on { 2.0 * r } else { 0.0 },
        );
        w.set_layout(disc, l);
        w.set_visual(
            disc,
            if on {
                Visual {
                    fill: face::FACE,
                    radius: r,
                    ..Visual::NONE
                }
            } else {
                Visual::NONE
            },
        );
        let mut strokes = Vec::new();
        if on {
            let lk = Look::themed(w, c.item);
            face::circles(
                &Geometry {
                    aperture_ms: w.get(c.k.aperture),
                    ..g
                },
                &lk,
                &mut strokes,
            );
        }
        w.set_strokes(disc, Rc::from(strokes));
    });
    let full = LayoutStyle::default()
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fill(1.0));
    let dial = w.owner_node(
        frame,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..full
        },
        Visual::NONE,
    );
    let labels = w.owner_node(
        frame,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..full
        },
        Visual::NONE,
    );
    let seam = w.owner_node(
        frame,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..full
        },
        Visual::NONE,
    );
    let cursor = w.owner_node(
        frame,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..full
        },
        Visual::NONE,
    );
    let band_nodes = Rc::new(RefCell::new(bands::Bands::default()));
    let band_host = w.current_scope();
    let redraw = w.signal(0u32);
    let c = cx.clone();
    let dial_bands = band_nodes.clone();
    w.effect(move |w| {
        let now = w.read(m.dial);
        let sh = w.read(m.shape);
        let offset = w.read(c.offset).unwrap_or(0);
        let es = w.read(c.entries);
        let past = w.get(c.k.past);
        let sel = w.get(c.k.selected).map(|s| s.0);
        let hover = w.get(c.k.cards) == Cards::Hover;
        let _ = w.get(redraw);
        let g = geometry(sh, now, offset);
        let cursor_geometry = Geometry { phase: 0.0, ..g };
        let lk = Look::themed(w, c.item);
        let mut strokes = Vec::with_capacity(512);
        face::dial(&g, sh.1, offset, &lk, &mut strokes);
        let all = entries::bands(&es, now, now + sh.3, past);
        let coiled = sh.0 == Mode::Coiled;
        let mut hits = Vec::new();
        let mut cursor_hits = Vec::new();
        let mut reach = g.radius();
        let mut cursor_reach = g.radius();
        let mut shown = Vec::new();
        let mut cursor_bands = Vec::new();
        for b in &all {
            let e = &es[b.entry];
            let follows = coiled && cards::follows_cursor(e, b, now, sh.3);
            if coiled && !follows && !face::rests(e, now, sh.3) {
                continue;
            }
            let colour = face::band_colour(&lk, e.order, sel == Some(e.key), b.past);
            let (mut own, mut pts) = (Vec::new(), Vec::new());
            let draw_at = if follows { &cursor_geometry } else { &g };
            face::band(draw_at, &lk, b, colour, &mut own, &mut pts);
            let band = bands::Shown {
                key: e.key,
                lane: b.lane,
                from_ms: e.from_ms,
                timed: e.queue.is_none() && !b.past,
                strokes: own,
            };
            let edge = g.radius() + face::lane_offset(&lk, b.lane) + lk.band;
            if follows {
                cursor_bands.push(band);
                cursor_reach = cursor_reach.max(edge);
                cursor_hits.push((e.key, pts));
            } else {
                shown.push(band);
                reach = reach.max(edge);
                hits.push((e.key, pts));
            }
        }
        for (layer, hits) in [(bands::DIAL, hits), (bands::CURSOR, cursor_hits)] {
            c.k.floating
                .set_regions(w, usize::from(layer), &hits, hover);
            c.k.hits.borrow_mut()[usize::from(layer)] = hits;
        }
        w.set_strokes(dial, Rc::from(strokes));
        let window: HashSet<RowKey> = all.iter().map(|b| es[b.entry].key).collect();
        let motion = w.get(c.k.physics).then_some(bands::Motion {
            g: &g,
            look: &lk,
            epoch: w.now_ns,
        });
        w.untrack(|w| {
            bands::sync(
                w,
                &dial_bands,
                bands::DIAL,
                dial,
                band_host,
                shown,
                &window,
                motion,
            );
            bands::sync(
                w,
                &dial_bands,
                bands::CURSOR,
                cursor,
                band_host,
                cursor_bands,
                &window,
                motion.map(|m| bands::Motion {
                    g: &cursor_geometry,
                    ..m
                }),
            );
        });
        let open = w.get(c.k.controls);
        w.set_strokes(
            cursor,
            if coiled && !open {
                Rc::from([face::hand(&cursor_geometry, offset, &lk)])
            } else {
                Rc::from([])
            },
        );
        let epoch = c.clock.mono_at(w, now, sh.3);
        let cursor_epoch = now - (now + offset).rem_euclid(sh.3);
        let cursor_turn = (coiled
            && sh.1 == Cursor::Moving
            && (!open || cursor_reach > g.radius()))
        .then_some(Spin {
            pivot: g.centre(),
            rate: -g.turn(),
            epoch: c.clock.mono_at(w, cursor_epoch, sh.3),
            radius: cursor_reach,
            step_px: CLOCK_STEP_PX,
            upright: false,
        });
        w.spin(cursor, cursor_turn);
        c.k.cursor_turn.set(cursor_turn.map(|t| (cursor_epoch, t)));
        let turn = (coiled && sh.1 == Cursor::Fixed).then(|| Spin {
            pivot: g.centre(),
            rate: g.turn(),
            epoch,
            radius: reach,
            step_px: CLOCK_STEP_PX,
            upright: false,
        });
        w.spin(dial, turn);
        c.k.turn.set(turn.map(|t| (now, t)));
        let said = face::describe(&es, &all, now, offset, sh.3);
        w.semantics(
            dial,
            Semantics {
                role: Role::Image,
                name: Some(said.into()),
                ..Default::default()
            },
        );
        w.untrack(|w| {
            for (p, t) in face::tick_labels(&g, sh.1, offset) {
                let at = [p[0] - 40.0, p[1] - 8.0];
                let l = LayoutStyle {
                    free_pos: at,
                    ..LayoutStyle::row()
                }
                .fixed(80.0, 16.0)
                .align(Align::Centre, Align::Centre);
                let b = match turn {
                    Some(turn) => {
                        let b = w.owner_node(labels, NodeKind::Box, l, Visual::NONE);
                        w.spin(
                            b,
                            Some(Spin {
                                pivot: [turn.pivot[0] - at[0], turn.pivot[1] - at[1]],
                                upright: true,
                                ..turn
                            }),
                        );
                        b
                    }
                    None => w.node(labels, NodeKind::Box, l, Visual::NONE),
                };
                w.label(
                    b,
                    LayoutStyle::default(),
                    look::text(10.0, face::SECONDARY),
                    &t,
                );
            }
        });
    });
    let c = cx.clone();
    w.effect(move |w| {
        let now = w.read(m.seam);
        let at = w.read(m.dial);
        let sh = w.read(m.shape);
        let offset = w.read(c.offset).unwrap_or(0);
        let es = w.read(c.entries);
        let past = w.get(c.k.past);
        let sel = w.get(c.k.selected).map(|s| s.0);
        let hover = w.get(c.k.cards) == Cards::Hover;
        let mut hits = Vec::new();
        let mut shown = Vec::new();
        let mut window: HashSet<RowKey> = HashSet::new();
        let (physics, epoch) = (w.get(c.k.physics), w.now_ns);
        if sh.0 == Mode::Coiled {
            let g = geometry(sh, now, offset);
            let lk = Look::themed(w, c.item);
            let all = entries::bands(&es, now, now + sh.3, past);
            for b in &all {
                let e = &es[b.entry];
                if face::rests(e, at, sh.3) || cards::follows_cursor(e, b, at, sh.3) {
                    continue;
                }
                let colour = face::band_colour(&lk, e.order, sel == Some(e.key), b.past);
                let (mut own, mut pts) = (Vec::new(), Vec::new());
                face::band(&g, &lk, b, colour, &mut own, &mut pts);
                shown.push(bands::Shown {
                    key: e.key,
                    lane: b.lane,
                    from_ms: e.from_ms,
                    timed: e.queue.is_none() && !b.past,
                    strokes: own,
                });
                hits.push((e.key, pts));
            }
            window.extend(all.iter().map(|b| es[b.entry].key));
            w.untrack(|w| {
                bands::sync(
                    w,
                    &band_nodes,
                    bands::SEAM,
                    seam,
                    band_host,
                    std::mem::take(&mut shown),
                    &window,
                    physics.then_some(bands::Motion {
                        g: &g,
                        look: &lk,
                        epoch,
                    }),
                )
            });
            if let Some((drawn, turn)) = c.k.turn.get().or_else(|| c.k.cursor_turn.get())
                && apart(c.clock.mono_at(w, drawn, sh.3), turn.epoch, sh.3)
                    > (g.seam_every_ms() as u64 / 2).saturating_mul(1_000_000)
            {
                let n = w.untrack(|w| w.peek(redraw)).unwrap_or(0);
                w.set(redraw, n.wrapping_add(1));
            }
        } else {
            w.untrack(|w| {
                bands::sync(
                    w,
                    &band_nodes,
                    bands::SEAM,
                    seam,
                    band_host,
                    shown,
                    &window,
                    None,
                )
            });
        }
        c.k.floating.set_regions(w, 1, &hits, hover);
        c.k.hits.borrow_mut()[1] = hits;
    });
    cards::floating(w, &cx, &m, dial, cursor);
    cards::hovering(w, &cx, [dial, seam, cursor]);
    let c = cx.clone();
    w.rows.handlers.entry(frame).or_default().press =
        Some(Rc::new(move |w: &mut World, _n, p, _clicks, _mods| {
            let now = c.clock.now_ms();
            let hits = c.k.hits.borrow();
            let best = [
                face::nearest(&hits[0], unturn(p, now, c.k.turn.get())),
                face::nearest(&hits[1], p),
                face::nearest(&hits[2], unturn(p, now, c.k.cursor_turn.get())),
            ]
            .into_iter()
            .flatten()
            .min_by(|a, b| a.1.total_cmp(&b.1));
            drop(hits);
            if let Some((key, _)) = best {
                let es = w.untrack(|w| w.read(c.entries));
                if let Some(e) = es.iter().find(|e| e.key == key).cloned() {
                    c.select(w, &e);
                }
            }
            if let Some(f) = c.frame {
                w.set_focus(Some(f));
            }
        }));
    keys(w, root, frame, &cx);
    centre(w, frame, &cx, &m);
    let peek_host = w.owner_node(
        frame,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..full
        },
        Visual::NONE,
    );
    let c = cx.clone();
    w.effect(move |w| {
        let (mode, _, size, _) = w.read(m.shape);
        let shown = mode == Mode::Straight
            && !w.get(c.k.controls)
            && !w.get(c.k.peek_closed)
            && w.get(c.k.selected).is_some();
        if shown {
            w.untrack(|w| peek(w, peek_host, &c, [size[0] as f32, size[1] as f32], m.dial));
        }
    });
    let host = w.owner_node(
        frame,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..full
        },
        Visual::NONE,
    );
    let c = cx.clone();
    w.effect(move |w| {
        if w.get(c.k.controls) {
            w.untrack(|w| panel::panel(w, host, &c));
        }
    });
}

/// A title as a list shows it (TC63, TC77): 56 characters, then "…".
pub(crate) fn headline(title: &str) -> String {
    if title.chars().count() > 56 {
        title.chars().take(56).chain(std::iter::once('…')).collect()
    } else {
        title.to_string()
    }
}

/// The straight face's peek (TC63): "Selected event", "Close" — which hides it and keeps the
/// selection — and the selected entry as a button, "{headline}\n{time label}", that selects it
/// again. 18 % from the left, 40 % from the top, 64 % wide.
fn peek(w: &mut World, host: NodeIdx, cx: &Rc<Ctx>, size: [f32; 2], drawn: Memo<i64>) {
    let panel = w.node(
        host,
        NodeKind::Box,
        LayoutStyle {
            free_pos: [size[0] * 0.18, size[1] * 0.40],
            max: [f32::INFINITY, size[1] * 0.45],
            ..LayoutStyle::column()
        }
        .w(Sizing::Fixed(size[0] * 0.64))
        .pad(8.0)
        .gap(6.0),
        look::floating_visual(),
    );
    look::block_input(w, panel);
    w.semantics(
        panel,
        Semantics {
            role: Role::Group,
            name: Some("Selected event".into()),
            ..Default::default()
        },
    );
    let head = look::row(w, panel, 8.0);
    w.label(
        head,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(look::SMALL, MUTED),
        "Selected event",
    );
    let k = cx.k.clone();
    look::button(w, head, look::tr(look::Tr::Close), move |w| {
        w.set(k.peek_closed, true)
    });
    let c = cx.clone();
    let entry = w.memo(move |w| {
        let key = w.get(c.k.selected)?.0;
        w.read(c.entries).iter().find(|e| e.key == key).cloned()
    });
    let c = cx.clone();
    let text = w.memo(move |w| {
        let Some(e) = w.read(entry) else {
            return Arc::<str>::from("");
        };
        let (now, offset, a) = (
            w.read(drawn),
            w.read(c.offset).unwrap_or(0),
            w.get(c.k.aperture),
        );
        Arc::from(format!(
            "{}\n{}",
            headline(&e.title),
            entries::time_label(&e, now, offset, a)
        ))
    });
    let b = w.node(
        panel,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).pad(6.0),
        look::control_visual(),
    );
    w.bound_label(
        b,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(look::SMALL, INK),
        move |w| w.read(text),
    );
    let c = cx.clone();
    look::make_button(w, b, None, move |w| {
        if let Some(e) = w.untrack(|w| w.read(entry)) {
            c.select(w, &e);
        }
    });
    w.effect(move |w| {
        let name: Arc<str> = w.read(text).replace('\n', " ").into();
        w.semantics(
            b,
            Semantics {
                role: Role::Button,
                name: Some(name),
                ..Default::default()
            },
        );
    });
}

fn clone_ctx(c: &Ctx) -> Ctx {
    Ctx {
        k: c.k.clone(),
        item: c.item,
        scope: c.scope,
        clock: c.clock.clone(),
        zones: c.zones.clone(),
        entries: c.entries,
        offset: c.offset,
        selected_event: c.selected_event,
        what_if: c.what_if,
        open_rule: c.open_rule,
        customise: c.customise,
        edit_source: c.edit_source,
        quantity: c.quantity,
        cues: c.cues.clone(),
        frame: c.frame,
    }
}

/// The upcoming list's rows: the entries running or starting within the aperture, at the moment
/// the dial was drawn for (membership changes only at a boundary).
fn upcoming_memo(w: &mut World, cx: &Rc<Ctx>, m: &Moments) -> Memo<Rc<Vec<Entry>>> {
    let c = cx.clone();
    let dial = m.dial;
    w.memo(move |w| {
        let at = w.read(dial);
        let es = w.read(c.entries);
        let (a, past) = (w.get(c.k.aperture), w.get(c.k.past));
        Rc::new(
            entries::upcoming(&es, at, at + a, past)
                .into_iter()
                .map(|(i, _)| es[i].clone())
                .collect(),
        )
    })
}

/// Inside the ring (TC7–TC9): the digital time, the upcoming list, the memento mori and the controls
/// button; a timeline has only the controls button (TC10, TC65).
fn centre(w: &mut World, frame: NodeIdx, cx: &Rc<Ctx>, m: &Moments) {
    let upcoming = upcoming_memo(w, cx, m);
    let shape = m.shape;
    let stack = LayoutStyle::column().align(Align::Centre, Align::Centre);
    let col = w.owner_node(frame, NodeKind::Box, stack, Visual::NONE);
    // Keep the order even when a reactive effect rebuilds one part of the face.
    let time_slot = w.node(col, NodeKind::Box, stack, Visual::NONE);
    let list_slot = w.node(col, NodeKind::Box, stack, Visual::NONE);
    let control_slot = w.node(col, NodeKind::Box, stack, Visual::NONE);
    const GAP: f32 = 16.0;
    const TIME_HEIGHT: f32 = 32.0;
    const MOTTO_HEIGHT: f32 = 58.0;
    const DOTS_HEIGHT: f32 = 17.0;
    const ROW_HEIGHT: f32 = 50.0;
    let any = w.memo(move |w| !w.read(upcoming).is_empty());
    let c = cx.clone();
    let room = w.memo(move |w| {
        let (mode, _, size, aperture_ms) = w.read(shape);
        let g = geometry((mode, Cursor::Moving, size, aperture_ms), 0, 0);
        let inner = (g.radius() - face::ring(&g, 0)).max(0.0);
        let height = inner * 1.4;
        let has_rows = mode == Mode::Coiled && !w.get(c.k.controls) && w.read(any);
        let motto = mode == Mode::Coiled
            && height
                >= TIME_HEIGHT + GAP + MOTTO_HEIGHT + if has_rows { GAP + ROW_HEIGHT } else { 0.0 };
        let controls = if motto { MOTTO_HEIGHT } else { DOTS_HEIGHT };
        let list_room = height - TIME_HEIGHT - 2.0 * GAP - controls;
        let list_height = if has_rows && list_room >= ROW_HEIGHT {
            list_room
        } else {
            0.0
        };
        (mode, height.max(80.0), height, list_height, motto)
    });
    w.effect(move |w| {
        let (mode, _, size, _) = w.read(shape);
        let (_, width, height, _, _) = w.read(room);
        let (wd, h, y) = if mode == Mode::Coiled {
            (width, height, 0.5)
        } else {
            (160.0, 40.0, 0.72)
        };
        w.set_layout(
            col,
            LayoutStyle {
                free_pos: [
                    size[0] as f32 * 0.5 - wd * 0.5,
                    size[1] as f32 * y - h * 0.5,
                ],
                ..stack
            }
            .fixed(wd, h),
        );
    });
    let c = cx.clone();
    let digits = w.memo(move |w| {
        let s = c.clock.second(w) * SECOND;
        let a = w.get(c.k.aperture);
        match w.read(c.offset) {
            Some(o) if a <= 60 * SECOND => Arc::<str>::from(civil::hh_mm_ss(s, o)),
            Some(o) => Arc::from(civil::hh_mm(s, o)),
            None => Arc::from("--:--"),
        }
    });
    let mode = w.memo(move |w| w.read(shape).0);
    w.effect(move |w| {
        if w.read(mode) != Mode::Coiled {
            return;
        }
        w.untrack(|w| {
            let l = w.bound_label(
                time_slot,
                LayoutStyle::default(),
                look::text(26.0, INK),
                move |w| w.read(digits),
            );
            w.semantics(
                l,
                Semantics {
                    role: Role::Label,
                    name: Some("time".into()),
                    ..Default::default()
                },
            );
        });
    });
    let c = cx.clone();
    let list_room = w.memo(move |w| {
        let (_, width, _, height, _) = w.read(room);
        (width, height)
    });
    w.effect(move |w| {
        let (width, height) = w.read(list_room);
        let mut layout = stack;
        if height > 0.0 {
            layout.padding[1] = GAP;
        }
        w.set_layout(list_slot, layout);
        if height > 0.0 {
            w.untrack(|w| upcoming_list(w, list_slot, &c, upcoming, width, height));
        }
    });
    let sub = cx.k.sub;
    let ready = w.memo(move |w| simulation_code(w, sub).is_some_and(|code| &*code == "ready"));
    let motto = w.memo(move |w| w.read(room).4);
    let c = cx.clone();
    w.effect(move |w| {
        let mode = w.read(mode);
        let motto = w.read(motto);
        let mut layout = stack;
        if mode == Mode::Coiled {
            layout.padding[1] = GAP;
        }
        w.set_layout(control_slot, layout);
        w.untrack(|w| controls_button(w, control_slot, &c, mode, motto, ready));
    });
}

fn upcoming_list(
    w: &mut World,
    col: NodeIdx,
    cx: &Rc<Ctx>,
    upcoming: Memo<Rc<Vec<Entry>>>,
    width: f32,
    room: f32,
) {
    let c = cx.clone();
    let build: lince_content::list::RowBuilder =
        Rc::new(move |w: &mut World, list: NodeIdx, index| {
            let c = c.clone();
            let row = w.owner_node(
                list,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(44.0))
                    .align(Align::Centre, Align::Centre)
                    .pad(2.0),
                Visual::NONE,
            );
            let c1 = c.clone();
            let entry = w.memo(move |w| {
                let i = w.get(index) as usize;
                w.read(upcoming).get(i).cloned()
            });
            let c2 = c1.clone();
            let title = w.bound_label(
                row,
                LayoutStyle::default(),
                look::text(look::SMALL, INK),
                move |w| {
                    w.read(entry)
                        .map_or_else(|| Arc::from(""), |e| e.title.clone())
                },
            );
            w.semantics(
                title,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
            let when = w.bound_label(
                row,
                LayoutStyle::default(),
                look::text(11.0, MUTED),
                move |w| {
                    let Some(e) = w.read(entry) else {
                        return Arc::from("");
                    };
                    let now = c2.clock.second(w) * SECOND;
                    let offset = w.read(c2.offset).unwrap_or(0);
                    let a = w.get(c2.k.aperture);
                    let (from, until) = e.time_at(now);
                    let left = if from <= now {
                        until.unwrap_or(now) - now
                    } else {
                        from - now
                    };
                    format!(
                        "{} · {}",
                        entries::time_label(&e, now, offset, a),
                        civil::countdown(left)
                    )
                    .into()
                },
            );
            w.semantics(
                when,
                Semantics {
                    role: Role::Label,
                    ..Default::default()
                },
            );
            let c3 = c1.clone();
            w.effect(move |w| {
                let active = w.get(c3.k.active) == w.get(index);
                let focused = w.focus_tracked().is_some_and(|f| Some(f) == c3.frame);
                w.set_visual(
                    row,
                    if active && focused {
                        Visual {
                            border: 2.0,
                            border_colour: face::EVENTS,
                            ..Visual::NONE
                        }
                    } else {
                        Visual::NONE
                    },
                );
            });
            let c4 = c1.clone();
            w.on_click(
                row,
                lince_content::rows::Action::Fn(Rc::new(move |w: &mut World, _| {
                    let i = w.peek(index).unwrap_or(0);
                    w.set(c4.k.active, i);
                    if let Some(f) = c4.frame {
                        w.set_focus(Some(f));
                    }
                })),
            );
            w.semantics(
                row,
                Semantics {
                    role: Role::ListItem,
                    ..Default::default()
                },
            );
            row
        });
    let list = w.list(
        col,
        LayoutStyle::column()
            .w(Sizing::Fixed(width))
            .h(Sizing::Fixed(room)),
        Visual::NONE,
        lince_content::list::ListDef {
            count: 0,
            row_h: 50.0,
            estimate: None,
        },
        build,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("upcoming".into()),
            ..Default::default()
        },
    );
    let c = cx.clone();
    w.effect(move |w| {
        let n = w.read(upcoming).len() as u32;
        w.set_list_count(list, n);
        w.set_layout(
            list,
            LayoutStyle::column()
                .w(Sizing::Fixed(width))
                .h(Sizing::Fixed((n as f32 * 50.0).clamp(50.0, room))),
        );
        let a = w.untrack(|w| w.peek(c.k.active)).unwrap_or(0);
        if n > 0 && a >= n {
            w.set(c.k.active, n - 1);
        }
    });
}

fn controls_button(
    w: &mut World,
    col: NodeIdx,
    cx: &Rc<Ctx>,
    mode: Mode,
    motto: bool,
    ready: Memo<bool>,
) {
    let k = cx.k.clone();
    let open = move |w: &mut World| {
        let v = w.peek(k.controls).unwrap_or(false);
        w.set(k.controls, !v);
    };
    let present = face::PRESENT;
    let tint = move |w: &mut World| if w.read(ready) { INK } else { present };
    let dots = move |w: &mut World, b: NodeIdx| {
        let l = w.label(b, LayoutStyle::default(), look::text(look::BODY, present), "···");
        w.effect(move |w| {
            let style = look::text(look::BODY, tint(w));
            let id = w.styles.intern_text(style);
            w.set_text_style(l, id);
        });
    };
    if mode == Mode::Coiled {
        let b = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::column()
                .align(Align::Centre, Align::Centre)
                .gap(2.0),
            Visual::NONE,
        );
        if motto {
            let skull = w.owner_node(
                b,
                NodeKind::Box,
                LayoutStyle::default().fixed(28.0, 28.0),
                Visual::NONE,
            );
            w.effect(move |w| {
                let colour = tint(w);
                w.set_strokes(skull, Rc::from(skull_strokes(colour)));
            });
            motto_arc(w, b);
        } else {
            dots(w, b);
        }
        look::make_button(w, b, Some("Memento mori. Clock controls".into()), open);
        look::tip(w, b, "Clock controls", false);
    } else {
        let b = w.node(
            col,
            NodeKind::Box,
            LayoutStyle::row()
                .fixed(32.0, 32.0)
                .align(Align::Centre, Align::Centre),
            Visual {
                fill: look::SURFACE,
                border: 1.0,
                border_colour: look::BORDER,
                radius: 16.0,
                shadow: None,
            },
        );
        dots(w, b);
        look::make_button(w, b, Some("Clock controls".into()), open);
        look::tip(w, b, "Clock controls", false);
    }
}

/// "memento mori" around the skull, as the old face wrote it (an SVG text on a path): 11 px, 2 px
/// between letters, along the lower half of a circle centred on the skull whose half is exactly
/// as long as the text, each letter's baseline on the circle and its top towards the skull. Each
/// letter is an owner node of its own, resting turned about its baseline's middle: an ease from
/// and to the same turn, which the Stage writes once (nothing runs afterwards).
fn motto_arc(w: &mut World, parent: NodeIdx) {
    const TEXT: &str = "memento mori";
    const SPACING: f32 = 2.0;
    let (bw, bh) = (14.0f32, 14.0f32);
    let baseline = (bh - 11.0 * look::LINE_HEIGHT) * 0.5 + 11.0 * MOTTO_ASCENT;
    let style = look::text(11.0, MUTED);
    let arc = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default()
        },
        Visual::NONE,
    );
    let letter_box = |at: [f32; 2]| {
        LayoutStyle {
            free_pos: at,
            ..LayoutStyle::row()
        }
        .fixed(bw, bh)
        .align(Align::Centre, Align::Centre)
    };
    let whole = w.label(arc, LayoutStyle::default(), style, TEXT);
    let whole_w = lince_content::layout::nat_w(w, whole);
    w.set_layout(whole, LayoutStyle::default().fixed(0.0, 0.0));
    w.set_text(whole, Arc::from(""));
    let mut letters: Vec<(Option<NodeIdx>, f32)> = TEXT
        .chars()
        .map(|ch| {
            if ch == ' ' {
                return (None, 0.0);
            }
            let b = w.owner_node(arc, NodeKind::Box, letter_box([0.0, 0.0]), Visual::NONE);
            let l = w.label(b, LayoutStyle::default(), style, &ch.to_string());
            (Some(b), lince_content::layout::nat_w(w, l))
        })
        .collect();
    let space = (whole_w - letters.iter().map(|(_, a)| a).sum::<f32>()).max(0.0);
    for l in letters.iter_mut().filter(|l| l.0.is_none()) {
        l.1 = space;
    }
    let length: f32 =
        letters.iter().map(|(_, a)| a).sum::<f32>() + SPACING * (letters.len() as f32 - 1.0);
    let r = length / std::f32::consts::PI;
    let (wd, ht) = (2.0 * r + 2.0 * bw, (r - 16.0).max(0.0) + bh);
    let centre = [wd * 0.5, -16.0];
    w.set_layout(
        arc,
        LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default()
        }
        .fixed(wd, ht),
    );
    let pivot = [bw * 0.5, baseline];
    let now = w.now_ns;
    let mut s = 0.0;
    for (b, adv) in letters {
        let phi = (s + adv * 0.5) / r;
        s += adv + SPACING;
        let Some(b) = b else {
            continue;
        };
        let at = [centre[0] - r * phi.cos(), centre[1] + r * phi.sin()];
        w.set_layout(b, letter_box([at[0] - pivot[0], at[1] - pivot[1]]));
        let (sn, c) = (std::f32::consts::FRAC_PI_2 - phi).sin_cos();
        let turn = [
            c,
            sn,
            -sn,
            c,
            pivot[0] - (c * pivot[0] - sn * pivot[1]),
            pivot[1] - (sn * pivot[0] + c * pivot[1]),
        ];
        w.ease(
            b,
            Some(Ease {
                from: turn,
                to: turn,
                opacity: [1.0, 1.0],
                omega: 12.0,
                epoch: now,
                reach: 0.0,
            }),
        );
    }
    w.semantics(
        arc,
        Semantics {
            role: Role::Label,
            name: Some(TEXT.into()),
            ..Default::default()
        },
    );
}

/// The face's ascent as a share of its size (Lato: 1974 of 2000 units), where a letter's baseline
/// lies on its line.
const MOTTO_ASCENT: f32 = 0.987;

/// A 28 px skull outline (TC7): a round head, two eyes and the jaw's teeth.
fn skull_strokes(colour: u32) -> Vec<lince_content::world::Stroke> {
    const K: f32 = 0.875;
    let width = 1.3 * K;
    let at = |p: [f32; 2]| [p[0] * K, p[1] * K];
    let mut out = Vec::new();
    let cubic = |a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2], pts: &mut Vec<[f32; 2]>| {
        for i in 1..=12 {
            let t = i as f32 / 12.0;
            let u = 1.0 - t;
            let f = |k: usize| {
                u * u * u * a[k]
                    + 3.0 * u * u * t * b[k]
                    + 3.0 * u * t * t * c[k]
                    + t * t * t * d[k]
            };
            pts.push(at([f(0), f(1)]));
        }
    };
    let mut head = vec![at([16.0, 2.0])];
    cubic([16.0, 2.0], [7.0, 2.0], [3.0, 7.0], [3.0, 13.0], &mut head);
    cubic(
        [3.0, 13.0],
        [3.0, 18.0],
        [6.0, 21.0],
        [9.0, 22.0],
        &mut head,
    );
    head.extend([at([9.0, 29.0]), at([23.0, 29.0]), at([23.0, 22.0])]);
    cubic(
        [23.0, 22.0],
        [26.0, 21.0],
        [29.0, 18.0],
        [29.0, 13.0],
        &mut head,
    );
    cubic(
        [29.0, 13.0],
        [29.0, 7.0],
        [25.0, 2.0],
        [16.0, 2.0],
        &mut head,
    );
    crate::draw::polyline(&head, width, colour, &mut out);
    for cx in [10.0f32, 22.0] {
        let eye: Vec<[f32; 2]> = (0..=24)
            .map(|i| {
                let a = std::f32::consts::TAU * i as f32 / 24.0;
                at([cx + 3.0 * a.cos(), 13.0 + 3.0 * a.sin()])
            })
            .collect();
        crate::draw::polyline(&eye, width, colour, &mut out);
    }
    crate::draw::polyline(
        &[
            at([16.0, 17.0]),
            at([13.0, 21.0]),
            at([19.0, 21.0]),
            at([16.0, 17.0]),
        ],
        width,
        colour,
        &mut out,
    );
    crate::draw::polyline(
        &[at([9.0, 24.0]), at([23.0, 24.0])],
        width,
        colour,
        &mut out,
    );
    for x in [12.0, 16.0, 20.0] {
        crate::draw::polyline(&[at([x, 24.0]), at([x, 29.0])], width, colour, &mut out);
    }
    out
}

/// Keys on the focused clock (TC53–TC56): J or Down, K or Up move the active row; Space completes
/// it; Escape closes the controls, else clears the selection (changed: this clock only).
fn keys(w: &mut World, root: NodeIdx, frame: NodeIdx, cx: &Rc<Ctx>) {
    w.rows.handlers.entry(frame).or_default().focusable = true;
    let c = cx.clone();
    w.rows.handlers.entry(root).or_default().key =
        Some(Rc::new(move |w: &mut World, _n, ks, repeat| {
            let open = w.peek(c.k.controls).unwrap_or(false);
            match ks {
                keysym::ESCAPE => {
                    if open {
                        w.set(c.k.controls, false);
                    } else {
                        w.set(c.k.selected, None);
                    }
                    true
                }
                _ if open => false,
                0x6a | keysym::DOWN | 0x6b | keysym::UP => {
                    let now = c.clock.now_ms();
                    let es = w.untrack(|w| w.read(c.entries));
                    let (a, past) = (
                        w.peek(c.k.aperture).unwrap_or(civil::HOUR),
                        w.peek(c.k.past).unwrap_or(true),
                    );
                    let n = entries::upcoming(&es, now, now + a, past).len() as u32;
                    let cur = w.peek(c.k.active).unwrap_or(0);
                    let next = if matches!(ks, 0x6a | keysym::DOWN) {
                        (cur + 1).min(n.saturating_sub(1))
                    } else {
                        cur.saturating_sub(1)
                    };
                    w.set(c.k.active, next);
                    true
                }
                keysym::SPACE if !repeat => {
                    let now = c.clock.now_ms();
                    let es = w.untrack(|w| w.read(c.entries));
                    let (a, past) = (
                        w.peek(c.k.aperture).unwrap_or(civil::HOUR),
                        w.peek(c.k.past).unwrap_or(true),
                    );
                    let up = entries::upcoming(&es, now, now + a, past);
                    let i = w.peek(c.k.active).unwrap_or(0) as usize;
                    if let Some(&(e, _)) = up.get(i).or_else(|| up.first()) {
                        let e = es[e].clone();
                        c.complete(w, &e);
                    }
                    true
                }
                keysym::SPACE => true,
                _ => false,
            }
        }));
    let c = cx.clone();
    let st = w.owner_node(
        frame,
        NodeKind::Box,
        LayoutStyle::default().fixed(0.0, 0.0),
        Visual::NONE,
    );
    let l = w.bound_label(st, LayoutStyle::default(), look::text(1.0, 0), move |w| {
        status_text(w, &c)
    });
    w.semantics(
        l,
        Semantics {
            role: Role::Label,
            name: Some("status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
}

/// The status line (TC74, TC91–TC92): a message, else the schedule's state.
pub(crate) fn status_text(w: &mut World, c: &Ctx) -> Arc<str> {
    let sub = c.k.sub;
    let _ = w.sub_keys(sub);
    let msg = w.get(c.k.status);
    let closed = w.store.subs.get(&sub).and_then(|s| s.closed.clone());
    if let Some(reason) = closed {
        return format!("Schedule unavailable: {reason}").into();
    }
    if w.read(c.offset).is_none() {
        return Arc::from("Invalid timezone");
    }
    let loaded = w.store.subs.get(&sub).is_some_and(|s| s.rev > 0);
    if !msg.is_empty() && !(loaded && &*msg == "Loading schedule") {
        return msg;
    }
    if !loaded {
        return Arc::from("Loading schedule");
    }
    match simulation_code(w, sub).and_then(|code| simulation_text(&code)) {
        Some(t) => Arc::from(t),
        None => Arc::from("Live"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aperture_text_is_whole_minutes_when_it_can_be() {
        assert_eq!(minutes_text(civil::HOUR), "60");
        assert_eq!(minutes_text(90 * SECOND), "1.5");
    }

    #[test]
    fn boundaries_include_the_arrival_and_the_transition_to_past() {
        let e = Entry {
            key: 1,
            record: 1,
            title: "a".into(),
            category: Category::Timed,
            origin: Origin::Manual,
            preview: false,
            from_ms: 100,
            until_ms: Some(200),
            queue: None,
            quantity: "".into(),
            estimate_min: None,
            dates: (None, None),
            intended_ms: None,
            rule: None,
            order: 0,
        };
        assert_eq!(boundaries(&[e], 50), vec![51, 100, 151, 200, 201]);
    }
}
