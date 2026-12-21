//! A closed-loop fault is credited only when the original controller
//! samples cover the full exercise, including the recovery probe.
use super::{Deserialize, Serialize};
use crate::motion::{RoutePoint, Tick, core::Reason};

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub controller: String,
    pub cause: String,
    pub at: u64,
    pub recovery: u64,
}
impl Scenario {
    pub fn reason(&self) -> Result<Reason, String> {
        match self.cause.as_str() {
            "stale" => Ok(Reason::StaleSensor),
            "link" => Ok(Reason::LinkLost),
            "unknown" => Ok(Reason::WrongPod),
            "conflict" => Ok(Reason::Conflict),
            "calibration" => Ok(Reason::StaleCalibration),
            _ => Err("Choose stale, link, unknown, conflict or calibration.".into()),
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outcome {
    pub summary: String,
    pub transitions: Vec<String>,
    pub trace: Vec<Tick>,
    pub restarts: usize,
    pub refused: bool,
    pub tripped: bool,
    pub complete: bool,
    pub end_ns: u64,
}

impl Outcome {
    pub fn verify(
        &self,
        c: &Scenario,
        period: u64,
        missed: &[u64],
        end: u64,
    ) -> Result<(), String> {
        let reason = format!("{:?}", c.reason()?);
        let trace = &self.trace;
        let start = trace
            .iter()
            .position(|t| t.ns == c.at)
            .ok_or("No simulated fault tick.")?;
        let back = trace
            .iter()
            .position(|t| t.ns == c.recovery)
            .ok_or("Missing recovery tick.")?;
        let requests = RoutePoint::parse(
            trace[back]
                .request
                .as_deref()
                .ok_or("Missing recovery request.")?,
        )?;
        let [probe] = requests.as_slice() else {
            return Err("Require one fresh request at recovery.".into());
        };
        // The controller can intentionally miss updates. Validate that exact
        // schedule, including both edges of the interval, without filling gaps.
        if !self.complete
            || self.end_ns != end
            || period == 0
            || c.at / period < 2
            || missed.len() > 256
            || missed.windows(2).any(|s| s[0] >= s[1])
            || missed.iter().any(|&ns| {
                ns == 0
                    || ns >= end
                    || ns % period != 0
                    || (c.at.saturating_sub(period)
                        ..=c.recovery.saturating_add(period.saturating_mul(2)))
                        .contains(&ns)
            })
            || trace.len() as u64 + missed.len() as u64 - 1 != end / period
            || !(0..=end / period)
                .map(|i| i * period)
                .filter(|ns| missed.binary_search(ns).is_err())
                .eq(trace.iter().map(|t| t.ns))
            || !self.tripped
            || !self.refused
            || self.restarts != 0
            || start >= back
            || back + 2 >= trace.len()
            || probe.delivered != c.recovery
            || probe.issued != c.recovery
            || (probe.forward_mm_s == 0. && probe.yaw_rad_s == 0.)
            || !trace[back].refused
            || trace[start].state != "Stopping"
            || trace[start].reason.as_deref() != Some(reason.as_str())
            || start == 0
            || trace[start - 1].state != "Following"
            || trace[start - 1].duty == [0.; 2]
            || trace[start..]
                .iter()
                .any(|t| t.state == "Following" || t.duty != [0.; 2])
        {
            return Err(format!(
                "Review simulated {}. Require the complete trace, active motion, zero drive and no restart.",
                c.cause
            ));
        }
        Ok(())
    }
}
