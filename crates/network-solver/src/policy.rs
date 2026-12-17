//! Opt-in selection for the proved stage-074 DC timer pair. Demand is supplied
//! by the run owner. Presentation reads snapshots and cannot activate a backend.
//!
//! [`budget`] carries the general cost-driven policy: separate inclusive entry and return
//! thresholds, a minimum residence at a level, a required duration beyond each threshold and a
//! peak-memory admission test, recorded separately from this prepared RC pair.
pub mod budget;

use crate::{
    Error,
    transition::{Boundary, Fidelity, Load, Occurrence},
};
use std::collections::VecDeque;
const DWELL: u64 = 5_000_000;
const ERROR_V: f64 = 0.002;
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Demand {
    pub automatic: bool,
    pub pinned: Option<Fidelity>,
    pub detailed_steps: bool,
    pub accuracy_v: f64,
    pub pressure_percent: u8,
    pub peak_slots: usize,
}
impl Default for Demand {
    fn default() -> Self {
        Self {
            automatic: false,
            pinned: None,
            detailed_steps: false,
            accuracy_v: 0.01,
            pressure_percent: 50,
            peak_slots: 5,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Reason {
    Manual,
    Pinned,
    RequiredObservable,
    Accuracy,
    HighPressure,
    LowPressure,
    Hysteresis,
    Dwell,
    PeakBudget,
    ConflictingPin,
}
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Observation {
    pub state: Boundary,
    pub effective: Fidelity,
    pub reason: Reason,
    pub paused: bool,
    pub work: u64,
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    version: u8,
    profile: String,
    state: Observation,
    demand: Demand,
    last_switch: u64,
    events: VecDeque<(u64, Fidelity, Reason)>,
}
pub struct Policy {
    run: Occurrence,
    demand: Demand,
    last_switch: u64,
    reason: Reason,
    paused: bool,
    work: u64,
    history: VecDeque<(u64, Fidelity, Reason)>,
}
impl Policy {
    pub fn new(writer: u64) -> Result<Self, Error> {
        let run = Occurrence::new(
            writer,
            1,
            1000.,
            5.,
            Load::Capacitor { farads: 1e-6 },
            0,
            0,
            Some(12_000_000),
        )?;
        Ok(Self {
            run,
            demand: Demand::default(),
            last_switch: 0,
            reason: Reason::Manual,
            paused: false,
            work: 0,
            history: VecDeque::new(),
        })
    }
    pub fn observe(&self) -> Observation {
        Observation {
            state: self.run.boundary(),
            effective: self.run.fidelity(),
            reason: self.reason,
            paused: self.paused,
            work: self.work,
        }
    }
    pub fn history(&self) -> &VecDeque<(u64, Fidelity, Reason)> {
        &self.history
    }
    pub fn demand(&self) -> Demand {
        self.demand
    }
    pub fn configure(&mut self, d: Demand) -> Result<Observation, Error> {
        if !d.accuracy_v.is_finite() || d.accuracy_v <= 0. || d.pressure_percent > 100 {
            return Err(Error::InvalidModel);
        }
        self.demand = d;
        self.resolve()?;
        Ok(self.observe())
    }
    fn resolve(&mut self) -> Result<(), Error> {
        let d = self.demand;
        let current = self.run.fidelity();
        let boundary = self.run.boundary();
        let mandatory = if d.detailed_steps {
            Some(Reason::RequiredObservable)
        } else if d.accuracy_v < ERROR_V {
            Some(Reason::Accuracy)
        } else {
            None
        };
        self.paused = false;
        let (desired, reason, immediate) = if let Some(r) = mandatory {
            if d.pinned == Some(Fidelity::Reduced) {
                self.reason = Reason::ConflictingPin;
                self.paused = true;
                return Ok(());
            }
            (Fidelity::Detailed, r, true)
        } else if let Some(pin) = d.pinned {
            (pin, Reason::Pinned, true)
        } else if !d.automatic {
            (current, Reason::Manual, false)
        } else if d.pressure_percent >= 85 {
            (Fidelity::Reduced, Reason::HighPressure, false)
        } else if d.pressure_percent <= 55 {
            (Fidelity::Detailed, Reason::LowPressure, false)
        } else {
            (current, Reason::Hysteresis, false)
        };
        self.reason = reason;
        if current != desired {
            if !immediate && boundary.time_ns - self.last_switch < DWELL {
                if d.peak_slots < slots(current) {
                    self.reason = Reason::PeakBudget;
                    self.paused = true;
                    return Ok(());
                }
                self.reason = Reason::Dwell;
                return Ok(());
            }
            if d.peak_slots < 5 {
                self.reason = Reason::PeakBudget;
                self.paused = immediate || d.peak_slots < slots(current);
                return Ok(());
            }
            self.run.transfer(boundary, desired, d.peak_slots)?;
            self.last_switch = boundary.time_ns;
            if self.history.len() == 32 {
                self.history.pop_front();
            }
            self.history.push_back((boundary.time_ns, desired, reason));
        }
        if d.peak_slots < slots(self.run.fidelity()) {
            self.paused = true;
            self.reason = Reason::PeakBudget;
        }
        Ok(())
    }
    pub fn advance(&mut self, target: u64) -> Result<Observation, Error> {
        self.resolve()?;
        if !self.paused {
            self.work = self.work.saturating_add(self.run.advance(target)?);
            self.resolve()?;
        }
        Ok(self.observe())
    }
    /// Only an admitted owner may restore active state. A viewer keeps Observation alone.
    pub fn restore(
        o: Observation,
        d: Demand,
        last_switch: u64,
        writer: u64,
    ) -> Result<Self, Error> {
        if o.state.writer != writer || last_switch > o.state.time_ns || o.state.revision == 0 {
            return Err(Error::Stale);
        }
        let mut boundary = o.state;
        if o.effective == Fidelity::Reduced {
            boundary.revision = boundary.revision.checked_sub(1).ok_or(Error::Stale)?;
        }
        let mut run = Occurrence::resume_dc_capacity(boundary, 1000., 5., 1e-6)?;
        if o.effective == Fidelity::Reduced {
            run.transfer(run.boundary(), o.effective, 5)?;
        }
        let mut p = Self {
            run,
            demand: d,
            last_switch,
            reason: o.reason,
            paused: o.paused,
            work: o.work,
            history: VecDeque::new(),
        };
        p.configure(d)?;
        Ok(p)
    }
    pub fn archive(&self) -> Archive {
        Archive {
            version: 1,
            profile: "B44/series-RC-1000ohm-1uF-5V/1".into(),
            state: self.observe(),
            demand: self.demand,
            last_switch: self.last_switch,
            events: self.history.clone(),
        }
    }
    pub fn reopen(a: Archive, writer: u64) -> Result<Self, Error> {
        if a.version != 1
            || a.profile != "B44/series-RC-1000ohm-1uF-5V/1"
            || a.events.len() > 32
            || a.events.iter().any(|(t, _, _)| *t > a.last_switch)
            || !a.events.iter().map(|e| e.0).is_sorted()
        {
            return Err(Error::IncompatibleState);
        }
        let mut p = Self::restore(a.state, a.demand, a.last_switch, writer)?;
        p.history = a.events;
        Ok(p)
    }
    pub fn last_switch(&self) -> u64 {
        self.last_switch
    }
}
fn slots(f: Fidelity) -> usize {
    match f {
        Fidelity::Detailed => 4,
        Fidelity::Reduced => 1,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn automatic_dwell_admission_and_offline_restore() {
        let mut p = Policy::new(75).unwrap();
        let mut d = Demand {
            automatic: true,
            pressure_percent: 90,
            ..Demand::default()
        };
        p.configure(d).unwrap();
        assert_eq!(p.observe().reason, Reason::Dwell);
        let o = p.advance(DWELL).unwrap();
        assert_eq!(o.effective, Fidelity::Reduced);
        for n in [84, 86, 81, 84] {
            d.pressure_percent = n;
            p.configure(d).unwrap();
        }
        assert_eq!(p.history().len(), 1);
        let before = p.observe();
        let restored = Policy::restore(before, d, p.last_switch(), 75).unwrap();
        assert_eq!(before.state, restored.observe().state);
        d.detailed_steps = true;
        d.peak_slots = 1;
        p.configure(d).unwrap();
        assert!(p.advance(9_000_000).unwrap().paused);
        assert_eq!(p.observe().state, before.state);
        d.peak_slots = 5;
        p.configure(d).unwrap();
        assert_eq!(p.observe().effective, Fidelity::Detailed);
        assert_eq!(p.observe().state.storage, before.state.storage);
    }
}
