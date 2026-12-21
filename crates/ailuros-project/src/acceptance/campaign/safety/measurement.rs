//! The original operator samples and the decision used at both capture
//! and review. A stored conclusion is never a substitute for this calculation.
use super::{Deserialize, Limit, Pins, Serialize, Status};

pub const ROOT: &str = "evidence/stopping/";
pub const SCHEMA: &str = "ailuros.measured-stop/1";
const CONDITIONS: [&str; 8] = [
    "expiry",
    "stale",
    "link",
    "unknown",
    "conflict",
    "local",
    "withdraw",
    "calibration",
];
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    pub ns: u64,
    pub travel_mm: f64,
    pub speed_mm_s: f64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trial {
    pub schema: String,
    pub id: String,
    pub controller: String,
    pub inputs: Pins,
    pub slots: [String; 2],
    pub units: [String; 2],
    pub firmware: String,
    pub kind: String,
    pub condition: String,
    pub recorded: String,
    pub instrument: String,
    pub accuracy: [f64; 3],
    pub recovery: Option<u64>,
    pub samples: Vec<Sample>,
}
pub struct Decision {
    pub status: Status,
    pub summary: String,
    pub restarts: usize,
}
pub fn measurement(
    samples: &[Sample],
    accuracy: [f64; 3],
    braking_m: f64,
) -> Result<Decision, String> {
    let [mm, rate, rest] = accuracy;
    if !(3..=4096).contains(&samples.len())
        || samples[0].ns != 0
        || samples
            .windows(2)
            .any(|r| r[0].ns >= r[1].ns || r[0].travel_mm > r[1].travel_mm)
        || !samples
            .iter()
            .all(|v| v.travel_mm >= 0. && v.travel_mm.is_finite() && v.speed_mm_s.is_finite())
        || !accuracy.iter().all(|x| *x >= 0. && x.is_finite())
        || rest <= rate
        || !(braking_m > 0. && braking_m.is_finite())
    {
        return Err("Record at least three increasing sample times from the stop at zero, cumulative travel, speed and nonnegative errors. Resolution must be finer than the rest criterion.".into());
    }
    if samples[0].speed_mm_s.abs() - rate <= rest {
        return Err("The initial sample must show motion above uncertainty.".into());
    }
    let mut stopped = false;
    let mut consecutive = 0;
    let mut rest_at = None;
    let mut restarts = 0;
    for r in samples {
        if r.speed_mm_s.abs() + rate <= rest {
            consecutive += 1;
            if !stopped && consecutive >= 2 {
                stopped = true;
                rest_at = Some(r.ns)
            }
        } else {
            consecutive = 0;
            if stopped && r.speed_mm_s.abs() - rate > rest {
                restarts += 1;
                stopped = false
            }
        }
    }
    let end = samples.last().ok_or("Missing end of measurement.")?;
    let travel = end.travel_mm - samples[0].travel_mm;
    let range = ((travel - 2. * mm).max(0.), travel + 2. * mm);
    let status = if restarts > 0 {
        Status::Failed
    } else if !stopped || consecutive < 2 {
        Status::Inconclusive
    } else {
        Limit::AtMost(1000. * braking_m).decide(range)
    };
    Ok(Decision {
        status,
        restarts,
        summary: format!(
            "Measured travel [{:.5}, {:.5}] mm · rest confirmed {:?} ns · {restarts} observed restarts · {status:?}",
            range.0, range.1, rest_at
        ),
    })
}

pub fn recovery_evidence(
    samples: &[Sample],
    accuracy: [f64; 3],
    braking_m: f64,
    when: Option<u64>,
) -> Result<Decision, String> {
    let mut result = measurement(samples, accuracy, braking_m)?;
    let reason = match when {
        None => "Recovery was not recorded".to_owned(),
        Some(t) => {
            let count = samples.partition_point(|s| s.ns < t);
            if t == 0 || count >= samples.len() {
                return Err(
                    "Mark recovery after the stop and inside the measured interval.".into(),
                );
            }
            let quiet = |s: &Sample| s.speed_mm_s.abs() + accuracy[1] <= accuracy[2];
            let ended = count >= 2 && samples[count - 2..count].iter().all(quiet);
            let observed = &samples[count..];
            if ended && observed.len() >= 2 && observed.iter().all(quiet) {
                let travel = observed.last().unwrap().travel_mm - samples[count - 1].travel_mm;
                if travel <= 2. * accuracy[0] {
                    result.summary.push_str(&format!(
                        " · recovery at {t} ns · {} samples at rest after recovery",
                        observed.len()
                    ));
                    return Ok(result);
                }
                result.status = Status::Failed;
                "Travel increased beyond uncertainty after recovery".to_owned()
            } else {
                format!(
                    "Recovery at {t} ns needs confirmed rest before it and two or more quiet samples after it"
                )
            }
        }
    };
    if result.status == Status::Passed {
        result.status = Status::Inconclusive
    }
    result.summary.push_str(&format!(
        " · {reason} · recovery assessment {:?}",
        result.status
    ));
    Ok(result)
}

impl Trial {
    pub fn label(&self) -> Result<String, String> {
        super::study_id(&self.id)?;
        if self.schema != SCHEMA
            || !matches!(self.kind.as_str(), "restrained" | "floor")
            || !CONDITIONS.contains(&self.condition.as_str())
            || self.units[0] == self.units[1]
            || self.slots[0] == self.slots[1]
            || self
                .units
                .iter()
                .chain(&self.slots)
                .chain([&self.recorded, &self.firmware, &self.instrument])
                .any(|s| s.trim().is_empty() || s.len() > 160 || s.chars().any(char::is_control))
        {
            return Err("Choose restrained or floor and a stop condition. Identify both units, firmware revision, session and instrument.".into());
        }
        Ok(format!("{ROOT}{}.json", self.id))
    }
}
