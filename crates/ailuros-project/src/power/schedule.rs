//! The timing limits and the source schedule of a saved experiment (Ailuros 12, **Trace supply
//! and return**: "Add timing limits and a source schedule to the saved experiment").
//!
//! They are kept beside the experiment's recipe, as `experiments/<id>.power.json`, so the
//! experiment carries them when it is saved and reopened, the way its instruments are kept as
//! `experiments/<id>.instruments.json`.
//!
//! - **A timing limit** names a link, the pull-up its released line charges through, the
//!   capacitance it charges and the longest 30 % to 70 % rise it may take. Its rise is
//!   [`super::rise_30_70`]; removing the limit leaves the margin **unknown**, never met
//!   ([`super::timing_margin`]).
//! - **A source schedule** is the power the source delivers, interval by interval. Its energy is
//!   [`super::energy`], so 2 W for 15 minutes then 6 W for 45 minutes is 18 kJ, 5 Wh.

use serde::{Deserialize, Serialize};

use super::Timing;
use crate::Error;
use crate::objects::Quantity;

/// The schema this build reads and writes.
pub const SCHEMA: &str = "lince.experiment-power/1";

/// The most limits, and the most intervals, one experiment may state.
const MAX_ROWS: usize = 1024;

/// Where `experiment`'s timing limits and source schedule are kept.
pub fn path(experiment: &str) -> String {
    format!("experiments/{experiment}.power.json")
}

/// One link's timing limit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimingLimit {
    /// The link, as the builder names it: `SDA`, `the head's alert line`.
    pub link: String,
    /// The pull-up its released line charges through, ohms.
    pub pull_up_ohms: f64,
    /// The capacitance the line charges, farads.
    pub load_farads: f64,
    /// The longest 30 % to 70 % rise allowed, seconds; `None` when no specification is stated.
    #[serde(default)]
    pub max_rise_s: Option<f64>,
}

impl TimingLimit {
    /// The line's 30 % to 70 % rise, seconds.
    pub fn rise_s(&self) -> f64 {
        super::rise_30_70(self.pull_up_ohms, self.load_farads)
    }

    /// The rise against the limit.
    pub fn margin(&self) -> Timing {
        super::timing_margin(self.rise_s(), self.max_rise_s)
    }

    /// The limit and its margin, in a builder's words.
    pub fn line(&self) -> String {
        let rise_ns = self.rise_s() * 1e9;
        let limit = self
            .max_rise_s
            .map_or_else(|| "no limit stated".to_owned(), |s| format!("at most {:.2} ns", s * 1e9));
        let verdict = match self.margin() {
            Timing::Within { margin_s } => format!("pass, {:.2} ns to spare", margin_s * 1e9),
            Timing::Exceeded { over_s } => format!("fail, {:.2} ns over", over_s * 1e9),
            Timing::Unknown => "margin unknown".to_owned(),
        };
        format!(
            "{} · {} Ω pull-up, {:.2} pF · rise 30–70 % {rise_ns:.2} ns · {limit} · {verdict}",
            self.link,
            self.pull_up_ohms,
            self.load_farads * 1e12
        )
    }
}

/// One interval of the source schedule.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interval {
    pub watts: f64,
    pub seconds: f64,
}

/// `experiments/<id>.power.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExperimentPower {
    pub schema: String,
    /// The experiment these belong to, its recipe's id.
    pub experiment: String,
    #[serde(default)]
    pub timing: Vec<TimingLimit>,
    #[serde(default)]
    pub schedule: Vec<Interval>,
    /// Measured totals over one declared interval, independent of the planned schedule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<crate::coupled::Budget>,
}

fn refuse(experiment: &str, why: String) -> Error {
    Error::Refused(format!("{}: {why}", path(experiment)))
}

impl ExperimentPower {
    /// What `experiment` keeps, or nothing yet.
    pub fn read(experiment: &str, bytes: Option<&[u8]>) -> Result<ExperimentPower, Error> {
        let Some(bytes) = bytes else {
            return Ok(ExperimentPower {
                schema: SCHEMA.to_owned(),
                experiment: experiment.to_owned(),
                timing: Vec::new(),
                schedule: Vec::new(),
                budget: None,
            });
        };
        let kept: ExperimentPower = serde_json::from_slice(bytes)
            .map_err(|e| refuse(experiment, format!("does not read: {e}")))?;
        if kept.schema != SCHEMA {
            return Err(refuse(
                experiment,
                format!("declares {:?}; this build reads {SCHEMA}", kept.schema),
            ));
        }
        if kept.experiment != experiment {
            return Err(refuse(
                experiment,
                format!("belongs to experiment {:?}", kept.experiment),
            ));
        }
        kept.validate()?;
        Ok(kept)
    }

    /// Its bytes.
    pub fn bytes(&self) -> Result<Vec<u8>, Error> {
        self.validate()?;
        let mut out = serde_json::to_vec_pretty(self)
            .map_err(|e| refuse(&self.experiment, format!("cannot be written: {e}")))?;
        out.push(b'\n');
        Ok(out)
    }

    /// Every value finite and positive, each link limited once.
    pub fn validate(&self) -> Result<(), Error> {
        let bad = |why: String| Err(refuse(&self.experiment, why));
        if let Some(budget) = &self.budget {
            budget.check().map_err(|why| refuse(&self.experiment, why))?;
        }
        if self.timing.len() > MAX_ROWS || self.schedule.len() > MAX_ROWS {
            return bad(format!("states more than {MAX_ROWS} limits or intervals"));
        }
        let positive = |v: f64| v.is_finite() && v > 0.0;
        let mut links = std::collections::BTreeSet::new();
        for t in &self.timing {
            let name = t.link.trim();
            if name.is_empty() || name.chars().any(char::is_control) || !links.insert(name) {
                return bad(format!("link {name:?} is unnamed or limited twice"));
            }
            if !positive(t.pull_up_ohms) || !positive(t.load_farads) {
                return bad(format!("{name}: a pull-up and a capacitance are positive"));
            }
            if t.max_rise_s.is_some_and(|s| !positive(s)) {
                return bad(format!("{name}: a rise limit is a positive time"));
            }
        }
        for (n, i) in self.schedule.iter().enumerate() {
            if !(i.watts.is_finite() && i.watts >= 0.0) || !positive(i.seconds) {
                return bad(format!(
                    "interval {}: {} W for {} s is not a schedule",
                    n + 1,
                    i.watts,
                    i.seconds
                ));
            }
        }
        Ok(())
    }

    /// States `limit`, replacing the one for the same link.
    pub fn set_timing(&mut self, limit: TimingLimit) -> Result<(), Error> {
        let mut next = self.clone();
        next.timing.retain(|t| t.link.trim() != limit.link.trim());
        next.timing.push(TimingLimit {
            link: limit.link.trim().to_owned(),
            ..limit
        });
        next.timing.sort_by(|a, b| a.link.cmp(&b.link));
        next.validate()?;
        *self = next;
        Ok(())
    }

    /// Removes `link`'s rise limit and keeps the link: its margin becomes unknown.
    pub fn remove_limit(&mut self, link: &str) -> Result<(), Error> {
        let t = self
            .timing
            .iter_mut()
            .find(|t| t.link == link.trim())
            .ok_or_else(|| refuse(&self.experiment, format!("states no link {link:?}")))?;
        t.max_rise_s = None;
        Ok(())
    }

    /// Replaces the source schedule.
    pub fn set_schedule(&mut self, schedule: Vec<Interval>) -> Result<(), Error> {
        let mut next = self.clone();
        next.schedule = schedule;
        next.validate()?;
        *self = next;
        Ok(())
    }

    /// The energy the schedule delivers; `None` with no schedule.
    pub fn energy(&self) -> Option<Quantity> {
        if self.schedule.is_empty() {
            return None;
        }
        let intervals: Vec<(f64, f64)> =
            self.schedule.iter().map(|i| (i.watts, i.seconds)).collect();
        Some(super::energy(&intervals))
    }
}

/// A schedule typed as `2 W 15 min, 6 W 45 min`: intervals separated by commas, each a power in
/// W and a duration in s, min or h.
pub fn parse_schedule(text: &str) -> Result<Vec<Interval>, String> {
    text.split(',')
        .filter(|part| !part.trim().is_empty())
        .map(|part| {
            let words: Vec<&str> = part.split_whitespace().collect();
            let [watts, "W", time, unit] = words.as_slice() else {
                return Err(format!(
                    "{:?} is not an interval: write a power and a time, such as 2 W 15 min",
                    part.trim()
                ));
            };
            let number = |s: &str| {
                s.parse::<f64>()
                    .map_err(|_| format!("{s} is not a number"))
            };
            let scale = match *unit {
                "s" => 1.0,
                "min" => 60.0,
                "h" => 3600.0,
                other => return Err(format!("{other} is not s, min or h")),
            };
            Ok(Interval {
                watts: number(watts)?,
                seconds: number(time)? * scale,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept() -> ExperimentPower {
        ExperimentPower::read("divider", None).unwrap()
    }

    /// 12, "Add timing limits and a source schedule to the saved experiment." The page's values:
    /// 1 kΩ with 100 pF rises in 84.73 ns and with 200 pF in 169.46 ns (R·C·ln(7/3), worked here
    /// by hand); a trial 120 ns maximum passes then fails; removing it leaves the margin unknown.
    /// 2 W for 15 min then 6 W for 45 min is 18 kJ, 5 Wh. Both survive their bytes.
    #[test]
    fn timing_limits_and_a_source_schedule_are_kept_with_the_experiment() {
        let mut power = kept();
        let line = |farads: f64, max: Option<f64>| TimingLimit {
            link: "SDA".to_owned(),
            pull_up_ohms: 1_000.0,
            load_farads: farads,
            max_rise_s: max,
        };
        power.set_timing(line(100e-12, Some(120e-9))).unwrap();
        let ln = (7.0_f64 / 3.0).ln();
        assert!((power.timing[0].rise_s() - 1_000.0 * 100e-12 * ln).abs() < 1e-15);
        assert!((power.timing[0].rise_s() * 1e9 - 84.73).abs() < 0.005);
        assert!(matches!(power.timing[0].margin(), Timing::Within { .. }));
        assert!(power.timing[0].line().contains("pass"));

        power.set_timing(line(200e-12, Some(120e-9))).unwrap();
        assert_eq!(power.timing.len(), 1, "one limit per link");
        assert!((power.timing[0].rise_s() * 1e9 - 169.46).abs() < 0.005);
        let Timing::Exceeded { over_s } = power.timing[0].margin() else {
            panic!("fails");
        };
        assert!((over_s * 1e9 - (169.46 - 120.0)).abs() < 0.005);

        power.remove_limit("SDA").unwrap();
        assert_eq!(power.timing[0].margin(), Timing::Unknown);
        assert!(power.timing[0].line().contains("margin unknown"));

        let schedule = parse_schedule("2 W 15 min, 6 W 45 min").unwrap();
        power.set_schedule(schedule).unwrap();
        let energy = power.energy().unwrap();
        assert!((energy.value - (2.0 * 900.0 + 6.0 * 2_700.0)).abs() < 1e-9);
        assert!((energy.value / 3_600.0 - 5.0).abs() < 1e-12);

        let again = ExperimentPower::read("divider", Some(&power.bytes().unwrap())).unwrap();
        assert_eq!(again, power);
        assert!(ExperimentPower::read("other", Some(&power.bytes().unwrap())).is_err());
        assert!(parse_schedule("2 W fifteen min").is_err());
        let empty = Interval {
            watts: 1.0,
            seconds: 0.0,
        };
        assert!(power.set_schedule(vec![empty]).is_err());
    }
}
