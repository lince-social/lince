//! The time and habit tools (`lince-tools-life`) in the program (P-69's seam, as `boards`):
//! installed once in Content with the time-zone database, the Time Castle added from the store and
//! saved with its settings and its stopwatch (TC94), the Record view's work timer hosted.
//!
//! Life has no default elements; its seeding only marks a workspace as seen.

use std::rc::Rc;
use std::sync::Arc;

use chrono::{LocalResult, NaiveDate, NaiveTime, TimeZone};
use lince_content::bus::SubId;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_tools_life::Zones;
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_tools_life::castle::geometry::{Cursor, Mode};
use lince_tools_life::castle::timer::{Interval, TimerDef};
use lince_tools_life::castle::{Cards, CastleDef, SoundDef, SoundMode};
use lince_tools_life::karma::{KarmaDef, sim};
use lince_tools_life::{Kind, Life};
use nucleus::schedule::Tz;

use crate::saving::Settings;

/// The saved scene's kind of a Time Castle (`Content::Native`).
pub const TIME_CASTLE: &str = "life.time-castle";
/// The saved scene's kind of a Karma Castle (K1).
pub const KARMA: &str = "life.karma";
/// The workspace setting that says Life has seen it (it has no default elements).
pub const SEEDED: &str = "life.seeded";

/// The Time Castle's settings (TC94).
pub mod key {
    pub const MODE: &str = "castle.mode";
    pub const CURSOR: &str = "castle.cursor";
    pub const APERTURE: &str = "castle.aperture-ms";
    pub const ZONE: &str = "castle.zone";
    pub const SOURCE: &str = "castle.source";
    pub const SOURCE_NAME: &str = "castle.source-name";
    pub const ORDER: &str = "castle.order";
    pub const CARDS: &str = "castle.cards";
    pub const PHYSICS: &str = "castle.physics";
    pub const PAST: &str = "castle.past-tasks";
    pub const SOUND: &str = "castle.sound";
    pub const VOLUME: &str = "castle.volume";
    pub const VOICE: &str = "castle.voice";
    pub const TIMER_REF: &str = "castle.timer.reference";
    /// The standalone intervals, as JSON (`[{"id","start","end"}]`, at most 65,536 bytes, TC99).
    pub const TIMER_LOGS: &str = "castle.timer.logs";
    /// A Karma Castle's filter (K26).
    pub const KARMA_FILTER: &str = "karma.filter";
    /// A Karma Castle's Simulation form (K135): its six texts, each saved only while it differs
    /// from a new castle's.
    pub const KARMA_SIM: [&str; 6] = ["karma.sim.span", "karma.sim.evaluations", "karma.sim.real-span", "karma.sim.records", "karma.sim.inputs", "karma.sim.saved-checks"];
    /// The checks and limits a Karma Castle copied from a Simulation Castle (K95), as JSON.
    pub const KARMA_SIM_COPIED: &str = "karma.sim.copied";
}

/// The longest standalone log kept (TC99).
const MAX_TIMER_BYTES: usize = 65_536;
/// The largest copied checks and limits kept (K136).
const MAX_COPIED_BYTES: usize = 1 << 20;

pub fn is_kind(kind: &str) -> bool {
    kind == TIME_CASTLE || kind == KARMA
}

pub fn is_default(_kind: &str) -> bool {
    false
}

/// Life has no default elements: the marker alone.
pub fn seed_ops(workspace: Pid, _corner: Option<Pid>) -> Vec<SceneOp> {
    vec![SceneOp::Setting { pid: workspace, key: Text::from(SEEDED), value: Some(Value::Bool(true)) }]
}

/// A new Time Castle starts with the defaults and the device's zone (TC97).
pub fn starting_settings(kind: &str) -> Settings {
    if kind != TIME_CASTLE {
        return Vec::new();
    }
    vec![(Text::from(key::ZONE), Value::Text(Text::from(device_zone().unwrap_or_else(|| "UTC".into()).as_str())))]
}

/// What the program keeps of Life in Content (`World::ext`).
pub struct Installed {
    pub life: Life,
}

impl std::fmt::Debug for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("life::Installed").finish_non_exhaustive()
    }
}

/// Installs Life in Content with the time-zone database. The field catalogue must name
/// `lince_tools_life::FIELDS` already (`fields::FIELDS` does).
pub fn install(w: &mut World) -> Rc<Installed> {
    let life = Life::install(w);
    life.set_zones(Rc::new(ZonesDb));
    // The Record views' work timer and work log (P-74): Life's rows under the shared keys.
    w.set_ext(Rc::new(lince_tool_hosts::WorkTimer(life.work_timer_row())));
    w.set_ext(Rc::new(lince_tool_hosts::WorkLogs(life.work_logs_row())));
    let installed = Rc::new(Installed { life });
    w.set_ext(installed.clone());
    installed
}

fn setting<'a>(settings: &'a [(Text, Value)], key: &str) -> Option<&'a Value> {
    settings.iter().find(|(k, _)| &**k == key).map(|(_, v)| v)
}

fn text<'a>(settings: &'a [(Text, Value)], key: &str) -> Option<&'a str> {
    match setting(settings, key) {
        Some(Value::Text(t)) => Some(t),
        _ => None,
    }
}

fn int(settings: &[(Text, Value)], key: &str) -> Option<i64> {
    match setting(settings, key) {
        Some(Value::Int(i)) => Some(*i),
        _ => None,
    }
}

fn flag(settings: &[(Text, Value)], key: &str, default: bool) -> bool {
    match setting(settings, key) {
        Some(Value::Bool(b)) => *b,
        _ => default,
    }
}

/// A Time Castle's definition from its saved settings; a setting that does not read comes back as a
/// new clock's (TC95–TC97).
pub fn castle_def(settings: &[(Text, Value)], sub: SubId, timer_sub: SubId) -> CastleDef {
    let zone = text(settings, key::ZONE).filter(|z| z.len() <= 64 && z.parse::<Tz>().is_ok()).map(str::to_string).or_else(device_zone).unwrap_or_else(|| "UTC".into());
    let mut d = CastleDef::new(sub, timer_sub, &zone);
    d.mode = if text(settings, key::MODE) == Some("straight") { Mode::Straight } else { Mode::Coiled };
    d.cursor = if text(settings, key::CURSOR) == Some("fixed") { Cursor::Fixed } else { Cursor::Moving };
    if let Some(a) = int(settings, key::APERTURE).filter(|a| (1_000..=lince_tools_life::castle::MAX_APERTURE_MS).contains(a)) {
        d.aperture_ms = a;
    }
    d.source = text(settings, key::SOURCE).map(Arc::from).unwrap_or_else(|| Arc::from(""));
    d.source_name = text(settings, key::SOURCE_NAME).map(Arc::from).unwrap_or_else(|| Arc::from(""));
    d.order = text(settings, key::ORDER).map(Arc::from).unwrap_or_else(|| Arc::from(""));
    d.cards = if text(settings, key::CARDS) == Some("hover") { Cards::Hover } else { Cards::Floating };
    d.physics = flag(settings, key::PHYSICS, true);
    d.past_tasks = flag(settings, key::PAST, true);
    let mode = match text(settings, key::SOUND) {
        Some("blip") => SoundMode::Blip,
        Some("speak") => SoundMode::Speak,
        _ => SoundMode::Off,
    };
    let volume = int(settings, key::VOLUME).filter(|v| (0..=100).contains(v)).unwrap_or(60) as u8;
    let voice = text(settings, key::VOICE).filter(|v| v.len() <= 1024).unwrap_or("");
    d.sound = SoundDef { mode, volume, voice: Arc::from(voice) };
    let logs = text(settings, key::TIMER_LOGS).map(lince_tools_life::castle::timer::parse_logs).unwrap_or_default();
    d.timer = TimerDef { reference: text(settings, key::TIMER_REF).map(Arc::from).unwrap_or_else(|| Arc::from("")), logs };
    d
}

/// The settings that save a Time Castle (TC94).
pub fn castle_settings(d: &CastleDef) -> Settings {
    let t = |k: &str, v: &str| (Text::from(k), Value::Text(Text::from(v)));
    let logs: Vec<serde_json::Value> = d.timer.logs.iter().map(|i: &Interval| serde_json::json!({ "id": &*i.id, "start": &*i.start, "end": i.end.as_deref() })).collect();
    let logs = serde_json::to_string(&logs).unwrap_or_default();
    let mut s = vec![
        t(key::MODE, if d.mode == Mode::Straight { "straight" } else { "coiled" }),
        t(key::CURSOR, if d.cursor == Cursor::Fixed { "fixed" } else { "moving" }),
        (Text::from(key::APERTURE), Value::Int(d.aperture_ms)),
        t(key::ZONE, &d.zone),
        t(key::SOURCE, &d.source),
        t(key::SOURCE_NAME, &d.source_name),
        t(key::ORDER, &d.order),
        t(key::CARDS, if d.cards == Cards::Hover { "hover" } else { "floating" }),
        (Text::from(key::PHYSICS), Value::Bool(d.physics)),
        (Text::from(key::PAST), Value::Bool(d.past_tasks)),
        t(key::SOUND, match d.sound.mode {
            SoundMode::Off => "off",
            SoundMode::Blip => "blip",
            SoundMode::Speak => "speak",
        }),
        (Text::from(key::VOLUME), Value::Int(i64::from(d.sound.volume))),
        t(key::VOICE, &d.sound.voice),
        t(key::TIMER_REF, &d.timer.reference),
    ];
    if logs.len() <= MAX_TIMER_BYTES {
        s.push(t(key::TIMER_LOGS, &logs));
    }
    s
}

/// A Karma Castle's settings as the saved scene holds them (K26, K135).
pub fn karma_settings(d: &KarmaDef) -> Settings {
    let mut s = vec![(Text::from(key::KARMA_FILTER), Value::Text(d.filter.clone()))];
    for (i, k) in key::KARMA_SIM.iter().enumerate() {
        if &*d.sim.texts[i] != sim::DEFAULTS[i] {
            s.push((Text::from(*k), Value::Text(d.sim.texts[i].clone())));
        }
    }
    if let Some(copied) = &d.sim.copied {
        s.push((Text::from(key::KARMA_SIM_COPIED), Value::Text(copied.clone())));
    }
    s
}

/// A Karma Castle from its saved settings: anything unreadable or over its limit is a new
/// castle's (K26: a filter over 256 characters comes back empty; K136).
pub fn karma_def(settings: &[(Text, Value)], sub: SubId) -> KarmaDef {
    let filter = text(settings, key::KARMA_FILTER).filter(|f| f.chars().count() <= lince_tools_life::karma::MAX_FILTER_CHARS).unwrap_or("");
    let mut form = sim::SimForm::default();
    for (i, k) in key::KARMA_SIM.iter().enumerate() {
        let max = if sim::CAPTIONS[i] == "Controlled inputs" { sim::MAX_INPUTS_CHARS } else { sim::MAX_LINE_CHARS };
        if let Some(t) = text(settings, k).filter(|t| t.chars().count() <= max) {
            form.texts[i] = Arc::from(t);
        }
    }
    form.copied = text(settings, key::KARMA_SIM_COPIED).filter(|c| c.len() <= MAX_COPIED_BYTES && serde_json::from_str::<serde_json::Value>(c).is_ok_and(|v| v.is_object())).map(Arc::from);
    KarmaDef { sub, filter: Arc::from(filter), sim: form }
}

/// Declares item `item` of a Life kind, the placement `pid` with `settings`: its builder from its
/// settings, its settings watched for saving; false for another kind (or before Life is installed).
pub fn declare(w: &mut World, item: ItemId, kind: &str, title: &str, settings: &[(Text, Value)], pid: Pid, _ws: u8) -> bool {
    let Some(l) = w.ext::<Installed>() else { return false };
    if kind == KARMA {
        // K26, K135: the filter and the Simulation form are saved.
        let def = karma_def(settings, w.own_sub());
        let life = l.life.clone();
        crate::saving::watch(w, item, pid, settings, Rc::new(move |w: &mut World, item| life.karma_settings(w, item).map(|d| karma_settings(&d)).unwrap_or_default()));
        w.add_item(item, title, l.life.builder(Kind::Karma(def)));
        return true;
    }
    if kind != TIME_CASTLE {
        return false;
    }
    let def = castle_def(settings, w.own_sub(), w.own_sub());
    let life = l.life.clone();
    crate::saving::watch(w, item, pid, settings, Rc::new(move |w: &mut World, item| life.castle_settings(w, item).map(|d| castle_settings(&d)).unwrap_or_default()));
    w.add_item(item, title, l.life.builder(Kind::TimeCastle(def)));
    true
}

/// Items removed: what Life kept for them goes (TC101).
pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(l) = w.ext::<Installed>() else { return };
    for &item in items {
        l.life.close(w, item);
    }
}

/// The device's IANA zone: `TZ`, else where `/etc/localtime` points inside a zoneinfo directory.
pub fn device_zone() -> Option<String> {
    let known = |z: &str| (!z.is_empty() && z.parse::<Tz>().is_ok()).then(|| z.to_string());
    if let Ok(tz) = std::env::var("TZ")
        && let Some(z) = known(tz.trim_start_matches(':'))
    {
        return Some(z);
    }
    let target = std::fs::read_link("/etc/localtime").ok()?;
    let s = target.to_string_lossy();
    let (_, zone) = s.split_once("zoneinfo/")?;
    known(zone)
}

/// The time-zone database the tools read civil time through (the backend's `chrono-tz`).
#[derive(Clone, Copy, Debug, Default)]
pub struct ZonesDb;

impl Zones for ZonesDb {
    fn local_zone(&self) -> Option<String> {
        device_zone()
    }

    fn today(&self, zone: &str) -> String {
        let tz: Tz = zone.parse().unwrap_or(Tz::UTC);
        chrono::Utc::now().with_timezone(&tz).format("%Y-%m-%d").to_string()
    }

    fn civil_instants(&self, date: &str, time: &str, zone: &str) -> Result<Vec<String>, String> {
        let tz: Tz = zone.parse().map_err(|_| "Unknown IANA timezone".to_string())?;
        let bad = || "Enter a valid date and HH:MM or HH:MM:SS time".to_string();
        let d = NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|_| bad())?;
        let t = NaiveTime::parse_from_str(time, "%H:%M:%S").or_else(|_| NaiveTime::parse_from_str(time, "%H:%M")).map_err(|_| bad())?;
        match tz.from_local_datetime(&d.and_time(t)) {
            LocalResult::Single(x) => Ok(vec![x.to_rfc3339()]),
            LocalResult::Ambiguous(a, b) => Ok(vec![a.to_rfc3339(), b.to_rfc3339()]),
            LocalResult::None => Err("This time does not exist in that timezone".into()),
        }
    }

    fn in_zone(&self, instant: &str, zone: &str) -> Option<(String, String)> {
        let tz: Tz = zone.parse().ok()?;
        let t = chrono::DateTime::parse_from_rfc3339(instant).ok()?.with_timezone(&tz);
        Some((t.format("%Y-%m-%d").to_string(), t.format("%H:%M:%S").to_string()))
    }

    fn known(&self, zone: &str) -> bool {
        zone.parse::<Tz>().is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_bad_ones_come_back_as_defaults() {
        let mut d = CastleDef::new(1, 2, "America/Sao_Paulo");
        d.mode = Mode::Straight;
        d.cursor = Cursor::Fixed;
        d.aperture_ms = 7_200_000;
        d.past_tasks = false;
        d.sound = SoundDef { mode: SoundMode::Speak, volume: 30, voice: Arc::from("pt") };
        d.timer = TimerDef { reference: Arc::from("review"), logs: vec![Interval { id: "work.log:1".into(), start: "2026-11-27T10:00:00Z".into(), end: None }] };
        let back = castle_def(&castle_settings(&d), 1, 2);
        assert_eq!(back, d);
        let bad = vec![(Text::from(key::APERTURE), Value::Int(0)), (Text::from(key::ZONE), Value::Text(Text::from("Mars/Olympus")))];
        let c = castle_def(&bad, 1, 2);
        assert_eq!(c.aperture_ms, 3_600_000, "TC95: an aperture out of range is the default");
        assert!(c.zone.parse::<Tz>().is_ok(), "an unknown zone is the device's or UTC");
    }

    #[test]
    fn a_karma_castles_filter_and_simulation_form_round_trip() {
        let mut d = KarmaDef { sub: 3, filter: Arc::from("pay"), sim: sim::SimForm::default() };
        assert_eq!(karma_settings(&d).len(), 1, "a new castle's form saves nothing: only the filter");
        d.sim.texts[0] = Arc::from("1m");
        d.sim.texts[4] = Arc::from(r#"[{"kind":"quantity","after_ms":0,"record":"instinct-note","value":"-2"}]"#);
        d.sim.copied = Some(Arc::from(r#"{"checks":[],"steps":20000}"#));
        let saved = karma_settings(&d);
        assert_eq!(saved.len(), 4);
        assert_eq!(karma_def(&saved, 3), d, "K135");
        // K26, K136: what is over its limit or unreadable comes back as a new castle's.
        let long = "x".repeat(sim::MAX_LINE_CHARS + 1);
        let bad = vec![
            (Text::from(key::KARMA_FILTER), Value::Text(Text::from("y".repeat(257).as_str()))),
            (Text::from(key::KARMA_SIM[1]), Value::Text(Text::from(long.as_str()))),
            (Text::from(key::KARMA_SIM[2]), Value::Int(5)),
            (Text::from(key::KARMA_SIM_COPIED), Value::Text(Text::from("[1, 2]"))),
        ];
        assert_eq!(karma_def(&bad, 3), KarmaDef { sub: 3, ..Default::default() });
    }

    #[test]
    fn the_zone_database_reads_civil_time() {
        let z = ZonesDb;
        assert_eq!(z.in_zone("2026-11-27T10:00:00Z", "America/Sao_Paulo"), Some(("2026-11-27".into(), "07:00:00".into())));
        assert!(z.known("Europe/Lisbon") && !z.known("Mars/Olympus"));
        // A time that occurs twice when the clocks go back (Lisbon, 25 October 2026, 01:30).
        assert_eq!(z.civil_instants("2026-10-25", "01:30", "Europe/Lisbon").map(|v| v.len()), Ok(2));
    }
}
