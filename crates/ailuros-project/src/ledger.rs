pub mod day;
pub mod maintenance;
pub mod policy;
pub mod transfer;
use crate::Error;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval {
    pub from_s: u64,
    pub to_s: u64,
    pub offered_wh: f64,
    pub demanded_wh: f64,
    pub losses_wh: f64,
}

impl Interval {
    pub fn offer(from_s: u64, to_s: u64, offered_wh: f64) -> Interval {
        Interval {
            from_s,
            to_s,
            offered_wh,
            demanded_wh: 0.0,
            losses_wh: 0.0,
        }
    }

    pub fn demand(from_s: u64, to_s: u64, wanted_wh: f64) -> Interval {
        Interval {
            from_s,
            to_s,
            offered_wh: 0.0,
            demanded_wh: wanted_wh,
            losses_wh: 0.0,
        }
    }

    pub fn active(&self) -> bool {
        self.offered_wh != 0.0 || self.demanded_wh != 0.0
    }

    pub fn state(&self) -> (bool, bool) {
        (self.offered_wh > 0.0, self.demanded_wh > 0.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Movement {
    pub item: String,
    pub quantity: f64,
    pub unit: String,
    pub installation: String,
    pub unit_serial: Option<String>,
    pub at_s: u64,
    pub confirmed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settled {
    pub closing_wh: f64,
    pub unmet_wh: f64,
    pub excess_wh: f64,
    pub splits: Vec<u64>,
}

impl Settled {
    pub fn balances(
        &self,
        opening_wh: f64,
        gross_input_wh: f64,
        served_wh: f64,
        losses_wh: f64,
        tolerance_wh: f64,
    ) -> bool {
        let left = opening_wh + gross_input_wh;
        let right = self.closing_wh + served_wh + losses_wh + self.excess_wh;
        (left - right).abs() <= tolerance_wh
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ledger {
    pub unit: String,
    pub installation: String,
    pub intervals: Vec<Interval>,
    pub movements: Vec<Movement>,
}

impl Ledger {
    pub fn new(unit: &str, installation: &str) -> Ledger {
        Ledger {
            unit: unit.to_string(),
            installation: installation.to_string(),
            intervals: Vec::new(),
            movements: Vec::new(),
        }
    }

    pub fn validate(&self) -> Result<(), Error> {
        let mut previous: Option<u64> = None;
        for interval in &self.intervals {
            if interval.to_s <= interval.from_s {
                return Err(Error::Refused(format!(
                    "{}: a span from {} s to {} s does not close",
                    self.unit, interval.from_s, interval.to_s
                )));
            }
            if matches!(previous, Some(end) if interval.from_s < end) {
                return Err(Error::Refused(format!(
                    "{}: the span starting at {} s overlaps the one before it",
                    self.unit, interval.from_s
                )));
            }
            if [
                interval.offered_wh,
                interval.demanded_wh,
                interval.losses_wh,
            ]
            .iter()
            .any(|v| !v.is_finite() || *v < 0.0)
            {
                return Err(Error::Refused(format!(
                    "{}: offered, demanded and lost energy are finite and non-negative",
                    self.unit
                )));
            }
            if interval.losses_wh > interval.offered_wh {
                return Err(Error::Refused(format!("{}: losses exceed the offer", self.unit)));
            }
            previous = Some(interval.to_s);
        }
        Ok(())
    }

    pub fn settle(&self, storage_wh: f64, bounds: (f64, f64)) -> Settled {
        let (floor, capacity) = bounds;
        let mut storage = storage_wh.clamp(floor, capacity);
        let mut unmet = 0.0;
        let mut excess = 0.0;
        let mut splits = Vec::new();
        let mut was: Option<(bool, bool)> = None;
        let mut previous = None;
        for interval in &self.intervals {
            if let Some(end) = previous && interval.from_s > end {
                splits.push(end);
                was = None;
            }
            previous = Some(interval.to_s);
            if was != Some(interval.state()) {
                splits.push(interval.from_s);
                was = Some(interval.state());
            }
            let delta = interval.offered_wh - interval.losses_wh - interval.demanded_wh;
            let next = storage + delta;
            let closed = next.clamp(floor, capacity);
            excess += (next - capacity).max(0.);
            unmet += (floor - next).max(0.);
            if closed != next && delta != 0. {
                let fraction = ((closed - storage) / delta).clamp(0., 1.);
                let seconds = (interval.to_s - interval.from_s) as f64 * fraction;
                splits.push(interval.from_s.saturating_add(seconds.round() as u64).min(interval.to_s));
            }
            storage = closed;
        }
        splits.sort_unstable();
        splits.dedup();
        Settled {
            closing_wh: storage,
            unmet_wh: unmet,
            excess_wh: excess,
            splits,
        }
    }

    pub fn served_wh(&self, storage_wh: f64, bounds: (f64, f64)) -> f64 {
        let demanded: f64 = self.intervals.iter().map(|i| i.demanded_wh).sum();
        demanded - self.settle(storage_wh, bounds).unmet_wh
    }

    pub fn confirmed_movements(&self) -> Vec<Movement> {
        self.movements
            .iter()
            .filter(|m| m.confirmed)
            .cloned()
            .collect()
    }
}
