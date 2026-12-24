use crate::{Error, equivalent::Output, transition::Fidelity};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pressure {
    pub source: String,
    pub sample_interval_ns: u64,
    pub required_above_ns: u64,
    pub required_below_ns: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin {
    None,
    Detail,
    Reduced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Hold,
    Reduce,
    Detail,
    Defer { reason: &'static str },
}

pub struct Policy {
    pub enter_reduced_percent: u8,
    pub return_detail_percent: u8,
    pub min_residence_ns: u64,
    pub pressure: Pressure,
    pub pin: Pin,
    level: Fidelity,
    since_ns: u64,
    above_since: Option<u64>,
    below_since: Option<u64>,
    invalid: Option<String>,
    required: BTreeSet<Output>,
    cost_switches: u64,
    last_ns: u64,
}

impl Policy {
    pub fn prepared(now_ns: u64) -> Self {
        Self {
            enter_reduced_percent: 85,
            return_detail_percent: 55,
            min_residence_ns: 5_000_000,
            pressure: Pressure {
                source: String::from("kernel run owner, resident-set share"),
                sample_interval_ns: 1_000_000,
                required_above_ns: 1_000_000,
                required_below_ns: 1_000_000,
            },
            pin: Pin::None,
            level: Fidelity::Detailed,
            since_ns: now_ns,
            above_since: None,
            below_since: None,
            invalid: None,
            required: BTreeSet::new(),
            cost_switches: 0,
            last_ns: now_ns,
        }
    }
    pub fn new(
        now_ns: u64,
        enter_reduced_percent: u8,
        return_detail_percent: u8,
        min_residence_ns: u64,
        pressure: Pressure,
    ) -> Result<Self, Error> {
        if enter_reduced_percent > 100
            || return_detail_percent >= enter_reduced_percent
            || pressure.sample_interval_ns == 0
        {
            return Err(Error::InvalidModel);
        }
        Ok(Self {
            enter_reduced_percent,
            return_detail_percent,
            min_residence_ns,
            pressure,
            ..Self::prepared(now_ns)
        })
    }
    pub fn level(&self) -> Fidelity {
        self.level
    }
    pub fn since_ns(&self) -> u64 {
        self.since_ns
    }
    pub fn cost_switches(&self) -> u64 {
        self.cost_switches
    }
    pub fn invalid(&self) -> Option<&str> {
        self.invalid.as_deref()
    }
    pub fn required(&self) -> &BTreeSet<Output> {
        &self.required
    }
    pub fn observe(&mut self, now_ns: u64, percent: u8) -> Decision {
        if percent > 100 {
            return Decision::Defer {
                reason: "a demand reading above 100 % is not a measurement",
            };
        }
        if now_ns < self.last_ns {
            return Decision::Defer {
                reason: "the reading is older than the last one accepted",
            };
        }
        self.last_ns = now_ns;
        if percent >= self.enter_reduced_percent {
            self.above_since.get_or_insert(now_ns);
        } else {
            self.above_since = None;
        }
        if percent <= self.return_detail_percent {
            self.below_since.get_or_insert(now_ns);
        } else {
            self.below_since = None;
        }
        let above_window = self.pressure.required_above_ns;
        let below_window = self.pressure.required_below_ns;
        let wanted = match self.level {
            Fidelity::Detailed => self
                .above_since
                .filter(|&opened| now_ns - opened >= above_window)
                .map(|_| Fidelity::Reduced),
            Fidelity::Reduced => self
                .below_since
                .filter(|&opened| now_ns - opened >= below_window)
                .map(|_| Fidelity::Detailed),
        };
        let Some(wanted) = wanted else {
            return Decision::Hold;
        };
        if self.invalid.is_some() && wanted == Fidelity::Reduced {
            return Decision::Defer {
                reason: "an invalid operating condition requires the detailed model",
            };
        }
        if !self.required.is_empty() && wanted == Fidelity::Reduced {
            return Decision::Defer {
                reason: "a required output is served only by the detailed model",
            };
        }
        if self.conflicts(wanted) {
            return Decision::Defer { reason: "pinned" };
        }
        if now_ns - self.since_ns < self.min_residence_ns {
            return Decision::Defer { reason: "dwell" };
        }
        self.enter(now_ns, wanted);
        self.cost_switches += 1;
        match wanted {
            Fidelity::Reduced => Decision::Reduce,
            Fidelity::Detailed => Decision::Detail,
        }
    }
    pub fn require(&mut self, output: Output) -> Decision {
        self.required.insert(output);
        if self.pin == Pin::Reduced {
            return Decision::Defer { reason: "pinned" };
        }
        if self.level != Fidelity::Detailed {
            self.enter(self.last_ns, Fidelity::Detailed);
        }
        Decision::Detail
    }
    pub fn release(&mut self, output: Output) {
        self.required.remove(&output);
    }
    pub fn invalidate(&mut self, condition: &str) -> Decision {
        self.invalid = Some(condition.to_owned());
        if self.pin == Pin::Reduced {
            return Decision::Defer { reason: "pinned" };
        }
        if self.level != Fidelity::Detailed {
            self.enter(self.last_ns, Fidelity::Detailed);
        }
        Decision::Detail
    }
    pub fn revalidate(&mut self) {
        self.invalid = None;
    }
    pub fn admit(&self, peak_bytes: usize, available_bytes: usize) -> Result<(), Error> {
        if peak_bytes > available_bytes {
            return Err(Error::PeakUnaffordable {
                needed: peak_bytes,
                available: available_bytes,
            });
        }
        Ok(())
    }
    fn conflicts(&self, wanted: Fidelity) -> bool {
        matches!(
            (self.pin, wanted),
            (Pin::Detail, Fidelity::Reduced) | (Pin::Reduced, Fidelity::Detailed)
        )
    }
    fn enter(&mut self, now_ns: u64, level: Fidelity) {
        self.level = level;
        self.since_ns = now_ns;
        self.above_since = None;
        self.below_since = None;
    }
}
