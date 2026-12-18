//! The designer's timelines for boot, sensing, communication, motion, idle and shutdown (Ailuros
//! 12, **Account for every supply and return**, the timeline checkbox).
//!
//! **A timeline is stated, not assumed** ([`Timeline`], kept in `bench/power.json`). Each
//! [`Phase`] has a kind, a duration, how many times it repeats in one cycle, the loads that are
//! active and idle in it, and the parts that **start together** at its first instant. A load a
//! phase names neither active nor idle is off in it, and the report says so. Boot and shutdown run
//! once per run; the other phases repeat, in their order, until the pack is spent.
//!
//! **Every phase is solved on the project's own network** ([`super::account::account_with`]):
//! the record is taken with each load drawing what its state in the phase says — its stated
//! demand, its idle draw or, at the start instant, its startup peak — and solved through every
//! converter, connector and conductor to each load. Parts that start together draw their peaks
//! at once; a converter that starts draws its own startup peak at its input beside what its loads
//! add. So the peak current is the source's current at the worst instant, and the minimum rail is
//! the lowest voltage across a load that draws.
//!
//! **Declared ranges** ([`LoadRange`], [`CapacityRange`]) and **a degraded pack** ([`Pack`]):
//! each load's draws scale between a low and a high factor; the pack's usable energy lies between
//! two values; a degraded pack keeps a fraction of its capacity, holds a lower open-circuit
//! voltage and has more internal resistance. The report runs every corner — loads low, nominal and
//! high, each with a fresh and a degraded pack — and the runtime at each end of the capacity
//! range ([`Report`]).
//!
//! **Energy per task** is the energy at the source's terminals of one occurrence of each phase:
//! the open-circuit power less the pack's internal loss, with every converter's and conductor's
//! loss in it. **The runtime** is boot and shutdown once, then the repeating phases at their mean
//! power until the usable energy left after boot and shutdown is spent.
//!
//! **What dominates** ([`Report::dominant`]): each declared assumption — every load range, the
//! capacity range and the degraded pack — is moved to its two ends alone, everything else at its
//! nominal, and ranked by how far it moves the runtime, then the minimum rail, then the peak.
//!
//! **An unknown stays unknown.** A load idle in a phase with no stated idle draw, a part starting
//! with no stated startup peak, a live converter with no idle draw, a figure outside its
//! temperature table: each is named, and every total that needs it waits for it rather than
//! taking it as zero.

use serde::{Deserialize, Serialize};

use super::account::{self, Account};
use super::board::BoardInput;
use super::record::{Figure, PowerRecord, SourceKind, refuse, source_text};
use crate::bench::{Contacts, LayoutDoc};
use crate::{Error, ProjectId};

/// The most phases one timeline may state.
const MAX_PHASES: usize = 64;
/// The longest phase name.
const MAX_NAME: usize = 80;

/// What a phase of operation is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PhaseKind {
    Boot,
    Sensing,
    Communication,
    Motion,
    Idle,
    Shutdown,
}

impl PhaseKind {
    /// Every kind, in the order a run meets them.
    pub const ALL: [PhaseKind; 6] = [
        PhaseKind::Boot,
        PhaseKind::Sensing,
        PhaseKind::Communication,
        PhaseKind::Motion,
        PhaseKind::Idle,
        PhaseKind::Shutdown,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PhaseKind::Boot => "boot",
            PhaseKind::Sensing => "sensing",
            PhaseKind::Communication => "communication",
            PhaseKind::Motion => "motion",
            PhaseKind::Idle => "idle",
            PhaseKind::Shutdown => "shutdown",
        }
    }

    /// The kind `text` names, by its label.
    pub fn parse(text: &str) -> Result<PhaseKind, Error> {
        let text = text.trim().to_lowercase();
        PhaseKind::ALL
            .into_iter()
            .find(|k| k.label() == text)
            .ok_or_else(|| {
                refuse(format!(
                    "{text:?} is no phase kind: write boot, sensing, communication, motion, idle \
                     or shutdown"
                ))
            })
    }

    /// Boot and shutdown run once per run; the others repeat.
    pub fn once(self) -> bool {
        matches!(self, PhaseKind::Boot | PhaseKind::Shutdown)
    }
}

/// One phase of the timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phase {
    /// Its own name, once in the timeline.
    pub name: String,
    pub kind: PhaseKind,
    /// How long one occurrence lasts, seconds.
    pub seconds: f64,
    /// How many times it runs in one cycle of the repeating phases; boot and shutdown run once.
    pub repeats: u32,
    /// The loads drawing their stated demand, by part.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active: Vec<String>,
    /// The loads drawing their idle draw, by part.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub idle: Vec<String>,
    /// The loads and converters that start together at the phase's first instant, each drawing
    /// its startup peak there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub starts: Vec<String>,
    /// Where the durations and states came from.
    pub source: String,
    pub revision: u32,
}

impl Phase {
    /// The state `part` is in during the phase: `"active"`, `"idle"` or `"off"`.
    pub fn state_of(&self, part: &str) -> &'static str {
        if self.active.iter().any(|p| p == part) {
            "active"
        } else if self.idle.iter().any(|p| p == part) {
            "idle"
        } else {
            "off"
        }
    }

    fn draws(&self, part: &str) -> bool {
        self.state_of(part) != "off"
    }
}

/// A load's declared range: every one of its draws, active, idle and startup, times a factor
/// from `low` to `high`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoadRange {
    pub part: String,
    pub low: f64,
    pub high: f64,
    pub source: String,
    pub revision: u32,
}

/// The pack's declared usable energy, from `low_wh` to `high_wh`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapacityRange {
    pub low_wh: f64,
    pub high_wh: f64,
    pub source: String,
    pub revision: u32,
}

/// The pack fresh and degraded: its internal resistance new, and what a worn or cold pack keeps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    /// A fresh pack's internal resistance, ohms.
    pub fresh_ohms: f64,
    /// The fraction of its usable energy a degraded pack still delivers, above zero, at most one.
    pub capacity_factor: f64,
    /// A degraded pack's open-circuit voltage, volts.
    pub volts: f64,
    /// A degraded pack's internal resistance, ohms.
    pub ohms: f64,
    pub source: String,
    pub revision: u32,
}

/// The designer's timeline, kept in `bench/power.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timeline {
    /// In the order they run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phases: Vec<Phase>,
    /// In part order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ranges: Vec<LoadRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity: Option<CapacityRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack: Option<Pack>,
}

fn named(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty() && text.chars().count() <= MAX_NAME && !text.chars().any(char::is_control)
}

impl Timeline {
    pub fn is_empty(&self) -> bool {
        self.phases.is_empty()
            && self.ranges.is_empty()
            && self.capacity.is_none()
            && self.pack.is_none()
    }

    /// The range declared for `part`.
    pub fn range_of(&self, part: &str) -> Option<&LoadRange> {
        self.ranges.iter().find(|r| r.part == part)
    }

    /// Every phase names stated loads and converters, each in one state; every value is finite
    /// and of its sign, and cites its source.
    pub(super) fn validate(&self, record: &PowerRecord) -> Result<(), Error> {
        if self.phases.len() > MAX_PHASES || self.ranges.len() > MAX_PHASES {
            return Err(refuse(format!(
                "a timeline states at most {MAX_PHASES} phases and load ranges"
            )));
        }
        let mut names = std::collections::BTreeSet::new();
        for p in &self.phases {
            if !named(&p.name) || !names.insert(p.name.trim()) {
                return Err(refuse(format!(
                    "phase {:?} is stated twice or has no name of at most {MAX_NAME} characters",
                    p.name
                )));
            }
            if !(p.seconds.is_finite() && p.seconds > 0.0) {
                return Err(refuse(format!(
                    "phase {}: {} s is not a duration",
                    p.name, p.seconds
                )));
            }
            if p.repeats == 0 || (p.kind.once() && p.repeats != 1) {
                return Err(refuse(format!(
                    "phase {}: a phase runs at least once per cycle, and boot and shutdown run \
                     once per run",
                    p.name
                )));
            }
            for part in p.active.iter().chain(&p.idle) {
                if record.load_of(part).is_none() {
                    return Err(refuse(format!(
                        "phase {}: {part} is no stated load; state its pins and demand first",
                        p.name
                    )));
                }
            }
            if let Some(both) = p.active.iter().find(|a| p.idle.contains(*a)) {
                return Err(refuse(format!(
                    "phase {}: {both} is active and idle at once",
                    p.name
                )));
            }
            for (list, what) in [(&p.active, "active"), (&p.idle, "idle"), (&p.starts, "starting")]
            {
                let mut seen = std::collections::BTreeSet::new();
                if let Some(twice) = list.iter().find(|part| !seen.insert(part.as_str())) {
                    return Err(refuse(format!(
                        "phase {}: {twice} is named twice as {what}",
                        p.name
                    )));
                }
            }
            for part in &p.starts {
                let load = record.load_of(part).is_some();
                if load && !p.draws(part) {
                    return Err(refuse(format!(
                        "phase {}: {part} starts but is neither active nor idle after it",
                        p.name
                    )));
                }
                if !load && record.converter(part).is_none() {
                    return Err(refuse(format!(
                        "phase {}: {part} is no stated load or converter to start",
                        p.name
                    )));
                }
            }
            source_text(&p.source)?;
        }
        let mut parts = std::collections::BTreeSet::new();
        for r in &self.ranges {
            if record.load_of(&r.part).is_none() || !parts.insert(r.part.as_str()) {
                return Err(refuse(format!(
                    "the range of {} is stated twice or names no stated load",
                    r.part
                )));
            }
            if !(r.low.is_finite() && r.high.is_finite() && r.low >= 0.0 && r.low <= 1.0)
                || r.high < 1.0
            {
                return Err(refuse(format!(
                    "the range of {}: ×{} to ×{} is not a range around its stated draws (×1)",
                    r.part, r.low, r.high
                )));
            }
            source_text(&r.source)?;
        }
        if let Some(c) = &self.capacity {
            if !(c.low_wh.is_finite() && c.high_wh.is_finite() && c.low_wh > 0.0)
                || c.high_wh < c.low_wh
            {
                return Err(refuse(format!(
                    "{} Wh to {} Wh is not a range of usable energy",
                    c.low_wh, c.high_wh
                )));
            }
            source_text(&c.source)?;
        }
        if let Some(p) = &self.pack {
            let ohms = |v: f64| v.is_finite() && v >= 0.0;
            if !ohms(p.fresh_ohms)
                || !ohms(p.ohms)
                || p.ohms < p.fresh_ohms
                || !(p.capacity_factor > 0.0 && p.capacity_factor <= 1.0)
                || !(p.volts.is_finite() && p.volts > 0.0)
            {
                return Err(refuse(
                    "a degraded pack keeps above 0 % and at most 100 % of its capacity, holds a \
                     positive voltage and has at least a fresh pack's internal resistance"
                        .to_owned(),
                ));
            }
            source_text(&p.source)?;
        }
        Ok(())
    }
}

/// A list of parts typed as `U1, U3` or `U1 U3`.
pub fn parts_of(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect()
}

fn battery_only(record: &PowerRecord, what: &str) -> Result<(), Error> {
    match record.supply.as_ref().map(|s| s.kind) {
        Some(SourceKind::Battery) => Ok(()),
        _ => Err(refuse(format!(
            "{what} belongs to a removable battery: state the battery first"
        ))),
    }
}

impl PowerRecord {
    /// The phase called `name`.
    pub fn phase(&self, name: &str) -> Option<&Phase> {
        self.timeline.phases.iter().find(|p| p.name == name)
    }

    /// States `phase`, a new revision of the one with its name, kept in its place; a new phase
    /// runs last.
    pub fn state_phase(&mut self, phase: Phase) -> Result<&Phase, Error> {
        let name = phase.name.trim().to_owned();
        let at = self.timeline.phases.iter().position(|p| p.name == name);
        let revision = at.map_or(1, |i| self.timeline.phases[i].revision.saturating_add(1));
        let row = Phase {
            name: name.clone(),
            source: source_text(&phase.source)?,
            revision,
            ..phase
        };
        let mut next = self.clone();
        match at {
            Some(i) => next.timeline.phases[i] = row,
            None => next.timeline.phases.push(row),
        }
        next.validate()?;
        *self = next;
        self.phase(&name)
            .ok_or_else(|| refuse(format!("phase {name} was not kept")))
    }

    /// Removes the phase called `name`; refused when there is none.
    pub fn remove_phase(&mut self, name: &str) -> Result<Phase, Error> {
        let at = self
            .timeline
            .phases
            .iter()
            .position(|p| p.name == name.trim())
            .ok_or_else(|| refuse(format!("the timeline has no phase {:?}", name.trim())))?;
        Ok(self.timeline.phases.remove(at))
    }

    /// Declares `part`'s range, a new revision of it.
    pub fn state_load_range(
        &mut self,
        part: &str,
        low: f64,
        high: f64,
        source: &str,
    ) -> Result<&LoadRange, Error> {
        let part = part.trim().to_owned();
        let revision = self
            .timeline
            .range_of(&part)
            .map_or(1, |r| r.revision.saturating_add(1));
        let mut next = self.clone();
        next.timeline.ranges.retain(|r| r.part != part);
        next.timeline.ranges.push(LoadRange {
            part: part.clone(),
            low,
            high,
            source: source_text(source)?,
            revision,
        });
        next.timeline.ranges.sort_by(|a, b| a.part.cmp(&b.part));
        next.validate()?;
        *self = next;
        self.timeline
            .range_of(&part)
            .ok_or_else(|| refuse(format!("the range of {part} was not kept")))
    }

    /// Declares the battery's usable energy range, a new revision of it.
    pub fn state_capacity_range(
        &mut self,
        low_wh: f64,
        high_wh: f64,
        source: &str,
    ) -> Result<&CapacityRange, Error> {
        battery_only(self, "a capacity range")?;
        let revision = self
            .timeline
            .capacity
            .as_ref()
            .map_or(1, |c| c.revision.saturating_add(1));
        let mut next = self.clone();
        next.timeline.capacity = Some(CapacityRange {
            low_wh,
            high_wh,
            source: source_text(source)?,
            revision,
        });
        next.validate()?;
        *self = next;
        self.timeline
            .capacity
            .as_ref()
            .ok_or_else(|| refuse("the capacity range was not kept".to_owned()))
    }

    /// States the battery fresh and degraded, a new revision of it.
    pub fn state_degraded_pack(
        &mut self,
        fresh_ohms: f64,
        capacity_factor: f64,
        volts: f64,
        ohms: f64,
        source: &str,
    ) -> Result<&Pack, Error> {
        battery_only(self, "a degraded pack")?;
        let revision = self
            .timeline
            .pack
            .as_ref()
            .map_or(1, |p| p.revision.saturating_add(1));
        let mut next = self.clone();
        next.timeline.pack = Some(Pack {
            fresh_ohms,
            capacity_factor,
            volts,
            ohms,
            source: source_text(source)?,
            revision,
        });
        next.validate()?;
        *self = next;
        self.timeline
            .pack
            .as_ref()
            .ok_or_else(|| refuse("the degraded pack was not kept".to_owned()))
    }
}

/// Where the declared load ranges are taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    Low,
    Nominal,
    High,
}

impl Corner {
    pub fn label(self) -> &'static str {
        match self {
            Corner::Low => "low loads",
            Corner::Nominal => "nominal loads",
            Corner::High => "high loads",
        }
    }
}

/// The network at one instant of a phase.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// What the source delivers, amperes.
    pub source_amps: f64,
    /// The power at the source's terminals, watts: its open-circuit power less its internal loss.
    pub terminal_w: f64,
    /// The lowest voltage across a load that draws: the part and volts.
    pub lowest: Option<(String, f64)>,
    /// The least margin to a stated least rail voltage, among the loads that draw.
    pub margin: Option<(String, f64)>,
    /// Every stated limit breached, in words.
    pub breaches: Vec<String>,
}

/// One phase solved.
#[derive(Clone, Debug, PartialEq)]
pub struct PhaseRun {
    pub name: String,
    pub kind: PhaseKind,
    pub seconds: f64,
    pub repeats: u32,
    /// While the phase lasts.
    pub steady: Reading,
    /// At its first instant, with its parts starting together; `None` when none start.
    pub start: Option<Reading>,
    /// The energy of one occurrence at the source's terminals, joules.
    pub energy_j: f64,
}

/// The whole timeline solved at one corner.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub phases: Vec<PhaseRun>,
    /// The greatest source current, amperes, and where: `start of boot`, `motion`.
    pub peak_a: f64,
    pub peak_at: String,
    /// The lowest rail, volts, and where: `U1 at the start of boot`. `None` when nothing draws.
    pub lowest: Option<(f64, String)>,
    /// The least margin to a stated least rail, and where.
    pub margin: Option<(f64, String)>,
    /// Boot and shutdown: their energy, joules, and duration, seconds.
    pub once_j: f64,
    pub once_s: f64,
    /// One cycle of the repeating phases: its energy and duration.
    pub cycle_j: f64,
    pub cycle_s: f64,
    /// Every breach, with its phase.
    pub breaches: Vec<String>,
}

impl Run {
    /// How long a pack with `usable_j` joules runs: boot and shutdown once, the repeating phases
    /// at their mean power in between, seconds.
    pub fn runtime(&self, usable_j: f64) -> Result<f64, String> {
        if usable_j < self.once_j {
            return Err(format!(
                "{usable_j:.1} J does not cover boot and shutdown, {:.1} J",
                self.once_j
            ));
        }
        if self.cycle_s <= 0.0 {
            return Err(
                "no sensing, communication, motion or idle phase is stated: the runtime repeats \
                 them"
                    .to_owned(),
            );
        }
        if self.cycle_j <= 0.0 {
            return Err(
                "the repeating phases draw nothing: the timeline does not bound the runtime"
                    .to_owned(),
            );
        }
        Ok(self.once_s + (usable_j - self.once_j) * self.cycle_s / self.cycle_j)
    }

    /// The energy of one occurrence of `phase`, joules.
    pub fn energy_of(&self, phase: &str) -> Option<f64> {
        self.phases
            .iter()
            .find(|p| p.name == phase)
            .map(|p| p.energy_j)
    }
}

/// How a corner came out.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Run(Run),
    /// The figures its totals wait for.
    Waits(Vec<String>),
    /// The network does not carry it, and why.
    Fails(String),
}

/// One corner of the declared ranges.
#[derive(Clone, Debug, PartialEq)]
pub struct Scenario {
    pub loads: Corner,
    pub degraded: bool,
    pub outcome: Outcome,
}

impl Scenario {
    pub fn label(&self) -> String {
        format!(
            "{}, {} pack",
            self.loads.label(),
            if self.degraded { "degraded" } else { "fresh" }
        )
    }

    pub fn run(&self) -> Option<&Run> {
        match &self.outcome {
            Outcome::Run(run) => Some(run),
            _ => None,
        }
    }
}

/// How far one assumption, moved alone between its two ends, moves the result.
#[derive(Clone, Debug, PartialEq)]
pub struct Swing {
    /// The assumption with its range and source.
    pub what: String,
    /// The change in runtime, seconds; `None` when a runtime is unknown at either end.
    pub runtime_s: Option<f64>,
    /// The change in the minimum rail, volts.
    pub lowest_v: Option<f64>,
    /// The change in the peak current, amperes.
    pub peak_a: Option<f64>,
}

/// The timeline over its declared ranges.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub ambient_c: Option<f64>,
    pub source_kind: SourceKind,
    /// Every corner, nominal and fresh first.
    pub scenarios: Vec<Scenario>,
    /// The usable energy's two ends, joules, and where they came from; or why it is unknown.
    pub capacity: Result<([f64; 2], String), String>,
    /// The fraction of its capacity a degraded pack keeps; `None` with no degraded pack.
    pub degraded_factor: Option<f64>,
    /// The six kinds no phase is of.
    pub missing: Vec<PhaseKind>,
    /// What the report takes for granted, in words.
    pub assumptions: Vec<String>,
    /// Every declared assumption's swing, the most dominant first.
    pub dominant: Vec<Swing>,
}

/// Solves `record`'s timeline at one corner.
struct Solver<'a> {
    project: &'a ProjectId,
    bench: Option<(&'a LayoutDoc, &'a Contacts)>,
    boards: &'a [BoardInput<'a>],
    record: &'a PowerRecord,
    ambient_c: Option<f64>,
}

/// Why one instant has no reading.
enum Halt {
    Waits(Vec<String>),
    Fails(String),
}

impl Solver<'_> {
    /// A figure at the ambient; `None` (with why, in `waits`) when it is unknown.
    fn figure(&self, figure: Option<&Figure>, what: String, waits: &mut Vec<String>) -> Option<f64> {
        match figure {
            None => {
                waits.push(what);
                None
            }
            Some(f) => match f.at(self.ambient_c, &what) {
                Ok((value, _)) => Some(value),
                Err(why) => {
                    waits.push(why);
                    None
                }
            },
        }
    }

    /// The network during `phase`, or at its first instant when `instant`.
    fn reading(
        &self,
        phase: &Phase,
        instant: bool,
        factor: &dyn Fn(&str) -> f64,
        degraded: Option<&Pack>,
        fresh_ohms: f64,
    ) -> Result<Reading, Halt> {
        let mut r = self.record.clone();
        let mut waits = Vec::new();
        let starting = |part: &str| instant && phase.starts.iter().any(|p| p == part);
        for l in &mut r.loads {
            let part = l.supply.part.clone();
            let amps = if starting(&part) {
                self.figure(
                    l.startup_amps.as_ref(),
                    format!("{part}'s startup peak"),
                    &mut waits,
                )
            } else {
                match phase.state_of(&part) {
                    "active" => Some(l.amps),
                    "idle" => self.figure(
                        l.idle_amps.as_ref(),
                        format!("{part}'s idle draw"),
                        &mut waits,
                    ),
                    _ => Some(0.0),
                }
            };
            l.amps = amps.unwrap_or(0.0) * factor(&part);
        }
        // A converter starting draws its own startup peak at its input, beside what its loads
        // add, where it otherwise draws its idle draw.
        for c in &mut r.converters {
            if starting(&c.part) {
                match &c.startup_amps {
                    Some(peak) => c.idle_amps = Some(peak.clone()),
                    None => waits.push(format!("{}'s startup peak", c.part)),
                }
            }
        }
        let ohms = match degraded {
            Some(pack) => {
                if let Some(s) = r.supply.as_mut() {
                    s.volts = pack.volts;
                }
                pack.ohms
            }
            None => fresh_ohms,
        };
        if !waits.is_empty() {
            return Err(Halt::Waits(waits));
        }
        let a: Account = account::account_with(
            self.project,
            self.bench,
            self.boards,
            &r,
            self.ambient_c,
            ohms,
        )
        .map_err(|e| Halt::Fails(e.to_string()))?;
        for flow in &a.converters {
            if flow.idle_w.is_none() {
                waits.push(if starting(&flow.part) {
                    format!("{}'s startup peak", flow.part)
                } else {
                    format!("{}'s idle draw", flow.part)
                });
            }
        }
        if !waits.is_empty() {
            return Err(Halt::Waits(waits));
        }
        let mut lowest: Option<(String, f64)> = None;
        let mut margin: Option<(String, f64)> = None;
        for flow in a.loads.iter().filter(|f| phase.draws(&f.part)) {
            if lowest.as_ref().is_none_or(|(_, v)| flow.volts < *v) {
                lowest = Some((flow.part.clone(), flow.volts));
            }
            if let Some(least) = self.record.load_of(&flow.part).and_then(|l| l.min_volts) {
                let m = flow.volts - least;
                if margin.as_ref().is_none_or(|(_, v)| m < *v) {
                    margin = Some((flow.part.clone(), m));
                }
            }
        }
        // The account's own startup limits take every peak at once; the phase's instant is
        // what is solved here. A load that is off has no rail to keep.
        let off_rails: Vec<String> = a
            .loads
            .iter()
            .filter(|f| !phase.draws(&f.part))
            .map(|f| format!("{} rail", f.part))
            .collect();
        let breaches = a
            .limits
            .iter()
            .filter(|l| !l.what.ends_with("startup peak") && !off_rails.contains(&l.what))
            .filter(|l| l.margin().is_some_and(|m| m < 0.0))
            .map(|l| l.text())
            .collect();
        Ok(Reading {
            source_amps: a.source_amps,
            terminal_w: a.source_watts - a.source_amps * a.source_amps * ohms,
            lowest,
            margin,
            breaches,
        })
    }

    /// Every phase at one corner.
    fn run(&self, factor: &dyn Fn(&str) -> f64, degraded: Option<&Pack>, fresh_ohms: f64) -> Outcome {
        let mut phases = Vec::new();
        let mut waits: Vec<String> = Vec::new();
        for phase in &self.record.timeline.phases {
            let steady = self.reading(phase, false, factor, degraded, fresh_ohms);
            let start = (!phase.starts.is_empty())
                .then(|| self.reading(phase, true, factor, degraded, fresh_ohms));
            let steady = match steady {
                Ok(r) => Some(r),
                Err(Halt::Fails(why)) => return Outcome::Fails(format!("{}: {why}", phase.name)),
                Err(Halt::Waits(more)) => {
                    waits.extend(more.into_iter().map(|w| format!("{w} ({})", phase.name)));
                    None
                }
            };
            let start = match start {
                None => None,
                Some(Ok(r)) => Some(r),
                Some(Err(Halt::Fails(why))) => {
                    return Outcome::Fails(format!("the start of {}: {why}", phase.name));
                }
                Some(Err(Halt::Waits(more))) => {
                    waits.extend(
                        more.into_iter()
                            .map(|w| format!("{w} (the start of {})", phase.name)),
                    );
                    None
                }
            };
            if let Some(steady) = steady {
                phases.push(PhaseRun {
                    name: phase.name.clone(),
                    kind: phase.kind,
                    seconds: phase.seconds,
                    repeats: phase.repeats,
                    energy_j: steady.terminal_w * phase.seconds,
                    steady,
                    start,
                });
            }
        }
        if !waits.is_empty() {
            waits.sort();
            waits.dedup();
            return Outcome::Waits(waits);
        }
        let mut run = Run {
            phases: Vec::new(),
            peak_a: 0.0,
            peak_at: String::new(),
            lowest: None,
            margin: None,
            once_j: 0.0,
            once_s: 0.0,
            cycle_j: 0.0,
            cycle_s: 0.0,
            breaches: Vec::new(),
        };
        for p in &phases {
            let instants = [
                (Some(&p.steady), p.name.clone()),
                (p.start.as_ref(), format!("the start of {}", p.name)),
            ];
            for (reading, at) in instants {
                let Some(reading) = reading else { continue };
                if reading.source_amps > run.peak_a || run.peak_at.is_empty() {
                    run.peak_a = reading.source_amps;
                    run.peak_at = at.clone();
                }
                if let Some((part, v)) = &reading.lowest
                    && run.lowest.as_ref().is_none_or(|(low, _)| v < low)
                {
                    run.lowest = Some((*v, format!("{part} at {at}")));
                }
                if let Some((part, m)) = &reading.margin
                    && run.margin.as_ref().is_none_or(|(least, _)| m < least)
                {
                    run.margin = Some((*m, format!("{part} at {at}")));
                }
                run.breaches
                    .extend(reading.breaches.iter().map(|b| format!("{at}: {b}")));
            }
            if p.kind.once() {
                run.once_j += p.energy_j;
                run.once_s += p.seconds;
            } else {
                run.cycle_j += p.energy_j * f64::from(p.repeats);
                run.cycle_s += p.seconds * f64::from(p.repeats);
            }
        }
        run.phases = phases;
        Outcome::Run(run)
    }
}

/// The declared factor of `part` at `corner`: 1 where no range is declared.
fn factor_at(timeline: &Timeline, corner: Corner, part: &str) -> f64 {
    match (corner, timeline.range_of(part)) {
        (Corner::Low, Some(r)) => r.low,
        (Corner::High, Some(r)) => r.high,
        _ => 1.0,
    }
}

/// `record`'s timeline solved on the project's network over every declared range, with each
/// figure read at `ambient_c` °C when one is given.
///
/// Refused when no phase is stated, or when the network refuses to be followed at all (no
/// source, an unstated resistance, a short): [`super::account::account`]'s refusals. A corner the
/// network cannot carry, or that waits for an unknown figure, is reported as such.
pub fn report(
    project: &ProjectId,
    bench: Option<(&LayoutDoc, &Contacts)>,
    boards: &[BoardInput<'_>],
    record: &PowerRecord,
    ambient_c: Option<f64>,
) -> Result<Report, Error> {
    let timeline = &record.timeline;
    if timeline.phases.is_empty() {
        return Err(refuse(
            "the timeline has no phase: state boot, sensing, communication, motion, idle or \
             shutdown first"
                .to_owned(),
        ));
    }
    let nominal = account::account(project, bench, boards, record, ambient_c)?;
    let solver = Solver {
        project,
        bench,
        boards,
        record,
        ambient_c,
    };
    let battery = nominal.source_kind == SourceKind::Battery;
    let pack = timeline.pack.as_ref().filter(|_| battery);
    let fresh_ohms = pack.map_or(0.0, |p| p.fresh_ohms);

    let mut assumptions = vec![
        "a load a phase names neither active nor idle is off in it".to_owned(),
        "a startup peak lasts an instant at its phase's start: its energy is not counted"
            .to_owned(),
        "boot and shutdown run once; the other phases repeat in their order until the pack is \
         spent"
            .to_owned(),
        "a load range scales its active, idle and startup draws alike".to_owned(),
    ];
    for l in &record.loads {
        if timeline.range_of(&l.supply.part).is_none() {
            assumptions.push(format!(
                "{}: no range is declared, so its stated draws hold at every corner",
                l.supply.part
            ));
        }
    }
    match (battery, &timeline.pack) {
        (true, None) => assumptions.push(
            "no degraded pack is stated: only the fresh pack runs, an ideal source at the stated \
             voltage"
                .to_owned(),
        ),
        (false, Some(_)) => assumptions.push(
            "the source is an external supply: the degraded pack stated for a battery is left out"
                .to_owned(),
        ),
        _ => (),
    }
    for (part, why) in &nominal.unfed {
        assumptions.push(format!("{part} is not reached and draws nothing: {why}"));
    }

    let ranged = !timeline.ranges.is_empty();
    let corners: &[Corner] = if ranged {
        &[Corner::Nominal, Corner::Low, Corner::High]
    } else {
        &[Corner::Nominal]
    };
    let mut scenarios = Vec::new();
    for degraded in [false, true] {
        if degraded && pack.is_none() {
            continue;
        }
        for &corner in corners {
            let factor = |part: &str| factor_at(timeline, corner, part);
            let outcome = solver.run(&factor, pack.filter(|_| degraded), fresh_ohms);
            scenarios.push(Scenario {
                loads: corner,
                degraded,
                outcome,
            });
        }
    }

    let capacity: Result<([f64; 2], String), String> = if !battery {
        Err("an external supply stores no energy: its runtime is the supply's to give, not the \
             timeline's"
            .to_owned())
    } else if let Some(c) = &timeline.capacity {
        Ok((
            [c.low_wh * 3600.0, c.high_wh * 3600.0],
            format!("declared {} Wh to {} Wh ({})", c.low_wh, c.high_wh, c.source),
        ))
    } else {
        match nominal.usable_j {
            Some(j) => Ok((
                [j, j],
                format!(
                    "the battery's stated usable energy, {:.4} Wh, at both ends: no range is \
                     declared",
                    j / 3600.0
                ),
            )),
            None => Err(
                "the battery's usable energy is unknown: state it, or declare a capacity range"
                    .to_owned(),
            ),
        }
    };

    // Each declared assumption alone between its ends, everything else nominal and fresh.
    let base = scenarios.first().and_then(Scenario::run);
    let mid = capacity.as_ref().ok().map(|([low, high], _)| (low + high) / 2.0);
    let runtime_at = |run: Option<&Run>, joules: Option<f64>| -> Option<f64> {
        run?.runtime(joules?).ok()
    };
    let delta = |a: Option<f64>, b: Option<f64>| Some((a? - b?).abs());
    let lowest = |run: Option<&Run>| run.and_then(|r| r.lowest.as_ref().map(|(v, _)| *v));
    let peak = |run: Option<&Run>| run.map(|r| r.peak_a);
    let mut dominant = Vec::new();
    for range in &timeline.ranges {
        let end = |factor_end: f64| {
            let factor = |part: &str| if part == range.part { factor_end } else { 1.0 };
            solver.run(&factor, None, fresh_ohms)
        };
        let (at_low, at_high) = (end(range.low), end(range.high));
        let ran = |outcome: &Outcome| match outcome {
            Outcome::Run(r) => Some(r.clone()),
            _ => None,
        };
        let (low, high) = (ran(&at_low), ran(&at_high));
        let (low, high) = (low.as_ref(), high.as_ref());
        dominant.push(Swing {
            what: format!(
                "{} draws ×{} to ×{} ({})",
                range.part, range.low, range.high, range.source
            ),
            runtime_s: delta(runtime_at(low, mid), runtime_at(high, mid)),
            lowest_v: delta(lowest(low), lowest(high)),
            peak_a: delta(peak(low), peak(high)),
        });
    }
    if let (Some(c), Ok(([low, high], _))) = (&timeline.capacity, &capacity) {
        dominant.push(Swing {
            what: format!("usable energy {} Wh to {} Wh ({})", c.low_wh, c.high_wh, c.source),
            runtime_s: delta(runtime_at(base, Some(*low)), runtime_at(base, Some(*high))),
            lowest_v: Some(0.0),
            peak_a: Some(0.0),
        });
    }
    if let Some(p) = pack {
        let worn = scenarios
            .iter()
            .find(|s| s.degraded && s.loads == Corner::Nominal)
            .and_then(Scenario::run);
        dominant.push(Swing {
            what: format!(
                "degraded pack: {}% of its capacity, {} V, {} Ω against {} Ω fresh ({})",
                p.capacity_factor * 100.0,
                p.volts,
                p.ohms,
                p.fresh_ohms,
                p.source
            ),
            runtime_s: delta(
                runtime_at(base, mid),
                runtime_at(worn, mid.map(|j| j * p.capacity_factor)),
            ),
            lowest_v: delta(lowest(base), lowest(worn)),
            peak_a: delta(peak(base), peak(worn)),
        });
    }
    let key = |s: &Swing| [s.runtime_s, s.lowest_v, s.peak_a].map(|v| v.unwrap_or(-1.0));
    dominant.sort_by(|a, b| {
        let (ka, kb) = (key(a), key(b));
        kb[0]
            .total_cmp(&ka[0])
            .then(kb[1].total_cmp(&ka[1]))
            .then(kb[2].total_cmp(&ka[2]))
    });

    let missing = PhaseKind::ALL
        .into_iter()
        .filter(|k| !timeline.phases.iter().any(|p| p.kind == *k))
        .collect();
    Ok(Report {
        ambient_c,
        source_kind: nominal.source_kind,
        scenarios,
        capacity,
        degraded_factor: pack.map(|p| p.capacity_factor),
        missing,
        assumptions,
        dominant,
    })
}

fn hours(seconds: f64) -> String {
    format!("{:.3} h", seconds / 3600.0)
}

impl Report {
    /// The corner with `loads` and a `degraded` or fresh pack.
    pub fn scenario(&self, loads: Corner, degraded: bool) -> Option<&Scenario> {
        self.scenarios
            .iter()
            .find(|s| s.loads == loads && s.degraded == degraded)
    }

    /// Every corner's run; or what keeps a total over the ranges from being given.
    pub fn runs(&self) -> Result<Vec<(&Scenario, &Run)>, String> {
        let mut waits: Vec<String> = Vec::new();
        for s in &self.scenarios {
            match &s.outcome {
                Outcome::Run(_) => (),
                Outcome::Waits(w) => waits.extend(w.iter().cloned()),
                Outcome::Fails(why) => {
                    return Err(format!("{} does not run: {why}", s.label()));
                }
            }
        }
        if !waits.is_empty() {
            waits.sort();
            waits.dedup();
            return Err(format!("waits for {}", waits.join(", ")));
        }
        Ok(self
            .scenarios
            .iter()
            .filter_map(|s| s.run().map(|r| (s, r)))
            .collect())
    }

    /// The peak current over every corner, amperes: the least and the greatest, each with where.
    pub fn peak(&self) -> Result<[(f64, String); 2], String> {
        let runs = self.runs()?;
        let at = |s: &Scenario, r: &Run| (r.peak_a, format!("{}, {}", s.label(), r.peak_at));
        let least = runs
            .iter()
            .map(|&(s, r)| at(s, r))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let most = runs
            .iter()
            .map(|&(s, r)| at(s, r))
            .max_by(|a, b| a.0.total_cmp(&b.0));
        least.zip(most).map(|(l, m)| [l, m]).ok_or_else(|| "no corner ran".to_owned())
    }

    /// The minimum rail over every corner, volts: the lowest and the highest, each with where.
    pub fn lowest(&self) -> Result<[(f64, String); 2], String> {
        let runs = self.runs()?;
        let all: Vec<(f64, String)> = runs
            .iter()
            .filter_map(|(s, r)| {
                r.lowest
                    .as_ref()
                    .map(|(v, at)| (*v, format!("{}, {at}", s.label())))
            })
            .collect();
        let least = all.iter().min_by(|a, b| a.0.total_cmp(&b.0)).cloned();
        let most = all.iter().max_by(|a, b| a.0.total_cmp(&b.0)).cloned();
        least
            .zip(most)
            .map(|(l, m)| [l, m])
            .ok_or_else(|| "no load draws in any phase".to_owned())
    }

    /// The energy of one occurrence of each phase over every corner, joules: `(phase, least,
    /// greatest)`, in the timeline's order.
    pub fn energy_per_task(&self) -> Result<Vec<(String, f64, f64)>, String> {
        let runs = self.runs()?;
        let Some((_, first)) = runs.first() else {
            return Err("no corner ran".to_owned());
        };
        Ok(first
            .phases
            .iter()
            .map(|p| {
                let all = runs.iter().filter_map(|(_, r)| r.energy_of(&p.name));
                let (low, high) = all.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), e| {
                    (l.min(e), h.max(e))
                });
                (p.name.clone(), low, high)
            })
            .collect())
    }

    /// The runtime over every corner and both ends of the capacity range, seconds: the shortest
    /// and the longest, each with where.
    pub fn runtime(&self) -> Result<[(f64, String); 2], String> {
        let (ends, _) = self.capacity.as_ref().map_err(Clone::clone)?;
        let runs = self.runs()?;
        let mut all = Vec::new();
        for (s, r) in &runs {
            let kept = if s.degraded {
                self.degraded_factor.unwrap_or(1.0)
            } else {
                1.0
            };
            for joules in ends {
                let usable = joules * kept;
                let t = r.runtime(usable).map_err(|why| format!("{}: {why}", s.label()))?;
                all.push((t, format!("{}, {:.4} Wh usable", s.label(), usable / 3600.0)));
            }
        }
        let least = all.iter().min_by(|a, b| a.0.total_cmp(&b.0)).cloned();
        let most = all.iter().max_by(|a, b| a.0.total_cmp(&b.0)).cloned();
        least
            .zip(most)
            .map(|(l, m)| [l, m])
            .ok_or_else(|| "no corner ran".to_owned())
    }

    /// The nominal timeline phase by phase, then the peak, the minimum rail and the energy per
    /// task over every corner, and every breach.
    pub fn timeline_line(&self) -> String {
        let mut out = Vec::new();
        match self.scenarios.first().map(|s| (s, &s.outcome)) {
            Some((s, Outcome::Run(run))) => {
                let phases: Vec<String> = run
                    .phases
                    .iter()
                    .map(|p| {
                        let start = p.start.as_ref().map_or_else(String::new, |r| {
                            format!(", starting {:.4} A", r.source_amps)
                        });
                        let lowest = p.steady.lowest.as_ref().map_or_else(
                            || "nothing draws".to_owned(),
                            |(part, v)| format!("lowest {part} {v:.4} V"),
                        );
                        format!(
                            "{} ({}, {} s ×{}): {:.4} A{start}, {lowest}, {:.4} J",
                            p.name,
                            p.kind.label(),
                            p.seconds,
                            p.repeats,
                            p.steady.source_amps,
                            p.energy_j
                        )
                    })
                    .collect();
                out.push(format!("{}: {}", s.label(), phases.join(" · ")));
            }
            Some((s, Outcome::Waits(w))) => {
                out.push(format!("{}: waits for {}", s.label(), w.join(", ")))
            }
            Some((s, Outcome::Fails(why))) => {
                out.push(format!("{} does not run: {why}", s.label()))
            }
            None => out.push("no corner".to_owned()),
        }
        match self.peak() {
            Ok([low, high]) => out.push(format!(
                "peak current {:.4} A ({}) to {:.4} A ({})",
                low.0, low.1, high.0, high.1
            )),
            Err(why) => out.push(format!("peak current unknown: {why}")),
        }
        match self.lowest() {
            Ok([low, high]) => out.push(format!(
                "minimum rail {:.4} V ({}) to {:.4} V ({})",
                low.0, low.1, high.0, high.1
            )),
            Err(why) => out.push(format!("minimum rail unknown: {why}")),
        }
        match self.energy_per_task() {
            Ok(tasks) => {
                let tasks: Vec<String> = tasks
                    .iter()
                    .map(|(name, low, high)| format!("{name} {low:.4}–{high:.4} J"))
                    .collect();
                out.push(format!("energy per task {}", tasks.join(", ")));
            }
            Err(why) => out.push(format!("energy per task unknown: {why}")),
        }
        let breaches: Vec<String> = self
            .scenarios
            .iter()
            .filter_map(|s| s.run().map(|r| (s, r)))
            .flat_map(|(s, r)| r.breaches.iter().map(move |b| format!("{}, {b}", s.label())))
            .collect();
        if !breaches.is_empty() {
            out.push(format!("breached: {}", breaches.join("; ")));
        }
        if !self.missing.is_empty() {
            let kinds: Vec<&str> = self.missing.iter().map(|k| k.label()).collect();
            out.push(format!("no phase of {}", kinds.join(", ")));
        }
        out.join(" | ")
    }

    /// The runtime's range over the capacity range and every corner.
    pub fn runtime_line(&self) -> String {
        let capacity = match &self.capacity {
            Ok((_, from)) => from.clone(),
            Err(why) => return format!("runtime unknown: {why}"),
        };
        let degraded = self.degraded_factor.map_or_else(
            || "no degraded pack".to_owned(),
            |f| format!("a degraded pack keeps {}%", f * 100.0),
        );
        match self.runtime() {
            Ok([short, long]) => format!(
                "{} ({}) to {} ({}) · usable energy {capacity}; {degraded}",
                hours(short.0),
                short.1,
                hours(long.0),
                long.1
            ),
            Err(why) => format!("runtime unknown: {why} · usable energy {capacity}"),
        }
    }

    /// The declared assumptions, the most dominant first, then what the report takes for granted.
    pub fn dominant_line(&self) -> String {
        let swings: Vec<String> = self
            .dominant
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let or_unknown = |v: Option<f64>, text: &dyn Fn(f64) -> String| {
                    v.map_or_else(|| "unknown".to_owned(), text)
                };
                format!(
                    "{}. {} moves the runtime by {}, the minimum rail by {} and the peak by {}",
                    i + 1,
                    s.what,
                    or_unknown(s.runtime_s, &|t: f64| hours(t)),
                    or_unknown(s.lowest_v, &|v: f64| format!("{v:.4} V")),
                    or_unknown(s.peak_a, &|a: f64| format!("{a:.4} A")),
                )
            })
            .collect();
        let declared = if swings.is_empty() {
            "no range or degraded pack is declared".to_owned()
        } else {
            swings.join("; ")
        };
        format!("{declared} | taken for granted: {}", self.assumptions.join("; "))
    }
}
