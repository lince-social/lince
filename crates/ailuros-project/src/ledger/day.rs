//! Event-based energy accounting at the terminals of one installed pack.
//! Loads are gross at this boundary. Conversion heat inside a recorded
//! drive, branch or workspace interval is already part of its demand.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod settle;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Span {
    pub from: f64,
    pub until: f64,
}
impl Span {
    pub fn new(from: f64, until: f64) -> Self {
        Self { from, until }
    }
    pub fn seconds(self) -> f64 {
        self.until - self.from
    }
    pub fn valid(self, end: f64) -> bool {
        0. <= self.from && self.from < self.until && self.until <= end
    }
    pub fn covers(self, at: f64) -> bool {
        self.from <= at && at < self.until
    }
    pub fn overlaps(self, other: Span) -> bool {
        self.from < other.until && other.from < self.until
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum Task {
    Stop,
    Save,
    Shutdown,
    Wake,
    Reconnect,
    Resume,
    Travel,
    Work,
    Standby,
    Sleep,
    Video,
    Optional,
}
impl Task {
    pub fn parse(word: &str) -> Result<Self, String> {
        serde_json::from_value(serde_json::Value::String(word.into())).map_err(|_|format!("Unknown duty {word}. Choose work, travel, standby, sleep, wake, reconnect, resume, save, stop, shutdown, video or optional."))
    }
    pub fn protected(self) -> bool {
        matches!(self, Self::Stop | Self::Save | Self::Shutdown)
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draw {
    pub span: Span,
    pub unit: String,
    pub task: Task,
    pub watts: f64,
    pub origin: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Offer {
    pub span: Span,
    pub watts: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    pub serial: String,
    pub installation: String,
    pub initial_wh: f64,
    pub minimum_wh: f64,
    pub capacity_wh: f64,
    pub reserve_wh: f64,
    pub charge_w: f64,
    pub output_w: f64,
    pub charge_eff: f64,
    pub output_eff: f64,
    pub self_discharge_w: f64,
}
impl Pack {
    pub fn check(&self) -> Result<(), String> {
        if self.serial.trim().is_empty()
            || self.installation.trim().is_empty()
            || [
                self.initial_wh,
                self.minimum_wh,
                self.capacity_wh,
                self.reserve_wh,
                self.charge_w,
                self.output_w,
                self.self_discharge_w,
            ]
            .iter()
            .any(|v| !(0.0..=1e9).contains(v))
            || self.minimum_wh >= self.capacity_wh
            || !(self.minimum_wh..=self.capacity_wh).contains(&self.initial_wh)
            || !(self.minimum_wh..=self.capacity_wh).contains(&self.reserve_wh)
            || [self.charge_eff, self.output_eff]
                .iter()
                .any(|v| !(1e-6..=1.).contains(v))
        {
            return Err("Identify the pack and installation. Use ordered usable bounds, opening and reserve within them, nonnegative limits and efficiencies in (0,1].".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Day {
    pub period: String,
    pub boundary: String,
    pub seconds: f64,
    pub pack: Pack,
    pub unavailable: Vec<Span>,
    pub offers: Vec<Offer>,
    pub loads: Vec<Draw>,
    /// Positive magnitudes of signed drive returns, one per braking step.
    pub recovered: Vec<Draw>,
    /// Stop, shutdown and data preservation in useful Wh at the load.
    pub protected_wh: [f64; 3],
}
impl Day {
    pub fn validate(&self) -> Result<(), String> {
        self.pack.check()?;
        if self.period.trim().is_empty()
            || self.boundary.trim().is_empty()
            || !(1e-9..=3.2e8).contains(&self.seconds)
            || self.loads.len() + self.offers.len() + self.unavailable.len() + self.recovered.len()
                > 100_000
        {
            return Err("Name the period and electrical boundary, with up to 100000 intervals in a study of at most ten years.".into());
        }
        let valid = |span: Span, w: f64| span.valid(self.seconds) && (0.0..=1e9).contains(&w);
        for load in &self.loads {
            if !valid(load.span, load.watts)
                || load.unit.trim().is_empty()
                || load.origin.trim().is_empty()
            {
                return Err(format!("Invalid demand or time range for {}.", load.unit));
            }
        }
        let mut loads = self.loads.iter().collect::<Vec<_>>();
        loads.sort_by(|a, b| {
            a.unit
                .cmp(&b.unit)
                .then(a.span.from.total_cmp(&b.span.from))
        });
        for pair in loads.windows(2) {
            if pair[0].unit == pair[1].unit && pair[0].span.overlaps(pair[1].span) {
                return Err(format!(
                    "{} · overlapping duty already counts this unit at {} s.",
                    pair[0].unit, pair[1].span.from
                ));
            }
        }
        let step = |d: &Draw| {
            (
                d.origin.clone(),
                d.unit.clone(),
                d.span.from.to_bits(),
                d.span.until.to_bits(),
            )
        };
        let mut braking = self
            .loads
            .iter()
            .filter(|d| d.task == Task::Travel && d.watts == 0. && d.origin.starts_with("travel:"))
            .map(step)
            .collect::<BTreeSet<_>>();
        for credit in &self.recovered {
            if !valid(credit.span, credit.watts)
                || credit.watts <= 0.
                || credit.task != Task::Travel
                || !braking.remove(&step(credit))
            {
                return Err("Credit a signed travel return only once, against the corresponding drive step.".into());
            }
        }
        let mut traces = self
            .loads
            .iter()
            .filter(|d| {
                d.origin.starts_with("travel:")
                    || d.origin.starts_with("clock:")
                    || d.origin.starts_with("run:")
                    || d.origin.starts_with("phase:")
            })
            .collect::<Vec<_>>();
        traces.sort_by(|a, b| {
            a.origin
                .cmp(&b.origin)
                .then(a.span.from.total_cmp(&b.span.from))
        });
        if let Some(w) = traces
            .windows(2)
            .find(|w| w[0].origin == w[1].origin && w[0].span.overlaps(w[1].span))
        {
            return Err(format!(
                "{} already contributes to this interval.",
                w[0].origin
            ));
        }
        for v in &self.offers {
            if !valid(v.span, v.watts) {
                return Err("Check the start, end and power of each charge window.".into());
            }
        }
        if self.unavailable.iter().any(|v| !v.valid(self.seconds)) {
            return Err("Keep pack outages inside the study.".into());
        }
        if self.protected_wh.iter().any(|w| !w.is_finite() || *w < 0.)
            || self.protected_wh.iter().sum::<f64>() / self.pack.output_eff
                > self.pack.reserve_wh - self.pack.minimum_wh + 1e-10
        {
            return Err(
                "The reserve cannot cover stopping, shutdown and saving after conversion loss."
                    .into(),
            );
        }
        Ok(())
    }
    pub fn run(&self) -> Result<Forecast, String> {
        self.validate()?;
        if self.recovered.is_empty() {
            return settle::integrate(self);
        }
        let mut assumed = self.clone();
        assumed.offers.extend(self.recovered.iter().map(|u| Offer {
            span: u.span,
            watts: u.watts,
        }));
        let mut total = settle::integrate(&assumed)?;
        // Unserved propulsion invalidates the assumed trajectory. Re-evaluate
        // without any braking credit instead of manufacturing motion.
        if total
            .tasks
            .get(&Task::Travel)
            .is_some_and(|v| v.missed_wh > 1e-12)
        {
            total = settle::integrate(self)?;
            total
                .service
                .insert("Travel demand missed. All conditional drive returns withheld.".into());
        } else {
            total.returned_wh = self
                .recovered
                .iter()
                .map(|d| d.watts * d.span.seconds() / 3600.)
                .sum();
        }
        Ok(total)
    }
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Demand {
    pub served_wh: f64,
    pub missed_wh: f64,
    pub missed_s: f64,
    pub active_s: f64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub span: Span,
    pub online: bool,
    pub gross_wh: f64,
    pub served_wh: f64,
    pub missed_wh: f64,
    pub losses_wh: f64,
    pub unused_wh: f64,
    pub closing_wh: f64,
}
impl Row {
    pub fn line(&self) -> String {
        format!(
            "{:.6}–{:.6} s · pack {} · {:.6} Wh in, {:.6} served, {:.6} missed, {:.6} lost, {:.6} unused, {:.6} stored",
            self.span.from,
            self.span.until,
            if self.online { "online" } else { "unavailable" },
            self.gross_wh,
            self.served_wh,
            self.missed_wh,
            self.losses_wh,
            self.unused_wh,
            self.closing_wh
        )
    }
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Forecast {
    pub opening_wh: f64,
    pub gross_wh: f64,
    pub closing_wh: f64,
    pub served_wh: f64,
    pub missed_wh: f64,
    pub losses_wh: f64,
    pub unused_wh: f64,
    pub below_reserve_s: f64,
    pub delivered_from_pack_wh: f64,
    pub returned_wh: f64,
    /// Start of the first interval in which propulsion could not be supplied.
    pub first_missed_travel_s: Option<f64>,
    /// Least margin above still-unspent stop, shutdown and save budgets at the load.
    pub guard_margin_wh: f64,
    pub by_unit: BTreeMap<String, Demand>,
    pub tasks: BTreeMap<Task, Demand>,
    pub rows: Vec<Row>,
    pub service: BTreeSet<String>,
}
impl Forecast {
    pub fn residual(&self) -> f64 {
        self.opening_wh + self.gross_wh
            - self.closing_wh
            - self.served_wh
            - self.losses_wh
            - self.unused_wh
    }
    pub fn summary(&self) -> String {
        format!(
            "Opening {:.6} Wh · gross {:.6} Wh including {:.6} returned · closing {:.6} Wh\nDelivered {:.6} Wh · missed {:.6} Wh · losses {:.6} Wh · unused {:.6} Wh · residual {:.3e} Wh\nBelow reserve {:.3} s · {} segments · {}",
            self.opening_wh,
            self.gross_wh,
            self.returned_wh,
            self.closing_wh,
            self.served_wh,
            self.missed_wh,
            self.losses_wh,
            self.unused_wh,
            self.residual(),
            self.below_reserve_s,
            self.rows.len(),
            self.service.iter().cloned().collect::<Vec<_>>().join(" · ")
        )
    }
    pub fn units(&self) -> String {
        self.by_unit
            .iter()
            .map(|(name, d)| {
                format!(
                    "{name} · {:.6} Wh served · {:.6} Wh missed over {:.3} s · {:.3} s in use",
                    d.served_wh, d.missed_wh, d.missed_s, d.active_s
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}
