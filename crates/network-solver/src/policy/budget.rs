//! The cost-driven part of automatic selection: when demand may lower the active model and
//! when it may restore detail.
//!
//! A switch for cost needs two independent facts, never one. **Sustained pressure**: the demand
//! reading must stay beyond an inclusive threshold for the configured duration, so a spike
//! shorter than that duration causes zero cost-driven switches. **Minimum residence**: the
//! current level must have been held for at least `min_residence_ns`, so the policy cannot
//! oscillate around a threshold. Minimum residence alone does not establish sustained pressure.
//!
//! A new required output and a lost validity condition take precedence over both delays and
//! take effect immediately. A pinned study is never lowered silently: a conflict returns
//! `Decision::Defer { reason: "pinned" }` and the caller must offer to change the pin or cancel
//! the request.
//!
//! The pressure source, the sampling interval, the required duration beyond each threshold and
//! the memory peak are recorded separately: the first three in [`Pressure`], the last through
//! [`Policy::admit`], which denies a transition whose peak does not fit.
//!
//! The prepared configuration is the Record's: inclusive thresholds of 85 % and 55 % with a
//! 5 ms minimum time at a level.

use crate::{Error, equivalent::Output, transition::Fidelity};
use std::collections::BTreeSet;

/// Where demand readings come from, how often they arrive and how long one must persist beyond
/// a threshold before it counts as sustained pressure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pressure {
    /// The named meter the readings come from.
    pub source: String,
    /// Nominal interval between readings on the simulation clock (ns).
    pub sample_interval_ns: u64,
    /// How long a reading must stay at or above the entry threshold (ns).
    pub required_above_ns: u64,
    /// How long a reading must stay at or below the return threshold (ns).
    pub required_below_ns: u64,
}

/// A builder's explicit choice, which automatic selection may not override silently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin {
    None,
    Detail,
    Reduced,
}

/// What one reading or one request decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Nothing changes.
    Hold,
    /// The reduced model takes over now.
    Reduce,
    /// The detailed model takes over now, or already runs.
    Detail,
    /// A change is wanted but withheld, with the reason the caller must show.
    Defer { reason: &'static str },
}

/// Cost-driven selection between the detailed and the reduced model of one run.
pub struct Policy {
    /// Inclusive percentage at or above which the reduced model is entered.
    pub enter_reduced_percent: u8,
    /// Inclusive percentage at or below which detail is restored.
    pub return_detail_percent: u8,
    /// Minimum time at the current level before a cost-driven switch (ns).
    pub min_residence_ns: u64,
    /// The demand record this policy acts on.
    pub pressure: Pressure,
    /// The pinned study, if any.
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
    /// The prepared Record configuration, starting in detail at `now_ns` with automatic
    /// selection enabled: an inclusive 85 % entry, an inclusive 55 % return, a 5 ms minimum
    /// residence and a 1 ms required duration beyond each threshold, sampled every 1 ms.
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
    /// A configuration of the caller's own, starting in detail at `now_ns`. The thresholds are
    /// inclusive and the entry threshold must sit strictly above the return threshold, or there
    /// is no hysteresis between them.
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
    /// The model that owns the run.
    pub fn level(&self) -> Fidelity {
        self.level
    }
    /// When the current level was entered (ns).
    pub fn since_ns(&self) -> u64 {
        self.since_ns
    }
    /// How many switches demand alone has caused. A required output, an invalid condition and a
    /// pin change are not counted here.
    pub fn cost_switches(&self) -> u64 {
        self.cost_switches
    }
    /// The lost validity condition, while one stands.
    pub fn invalid(&self) -> Option<&str> {
        self.invalid.as_deref()
    }
    /// Every output a consumer has required of this run.
    pub fn required(&self) -> &BTreeSet<Output> {
        &self.required
    }
    /// Record one demand reading on the simulation clock and decide.
    ///
    /// A reading at or beyond a threshold opens that threshold's window; a reading inside the
    /// band closes both. A switch needs the window to be at least as old as the required
    /// duration *and* the current level to have been held for the minimum residence.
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
    /// A newly required output takes precedence over the dwell and over the pressure duration:
    /// it is answered by the detailed model immediately. The admitted substitute's coverage is
    /// declared output-only — see [`crate::equivalent::Thevenin::supplies`] — so any output a
    /// consumer newly requires is treated as a demand for the detailed model. A pin to the
    /// reduced model conflicts, and the caller must offer to change the pin or cancel.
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
    /// Release a required output. The policy may return to the reduced model again once demand
    /// and the delays allow it.
    pub fn release(&mut self, output: Output) {
        self.required.remove(&output);
    }
    /// A lost validity condition takes effect immediately: the reduced model may no longer
    /// answer, so the detailed model takes over whatever the delays say. A pin to the reduced
    /// model conflicts and is reported rather than silently kept.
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
    /// Clear a lost validity condition once the operating point is inside the declared range
    /// again. The ordinary delays apply from here.
    pub fn revalidate(&mut self) {
        self.invalid = None;
    }
    /// Deny a transition that does not fit while both models are in memory together. The peak
    /// is supplied by the caller — [`crate::transition::Candidate::peak_bytes`] measures it —
    /// and is recorded apart from the pressure readings.
    pub fn admit(&self, peak_bytes: usize, available_bytes: usize) -> Result<(), Error> {
        if peak_bytes > available_bytes {
            return Err(Error::PeakUnaffordable {
                needed: peak_bytes,
                available: available_bytes,
            });
        }
        Ok(())
    }
    /// Whether the pin forbids `wanted`.
    fn conflicts(&self, wanted: Fidelity) -> bool {
        matches!(
            (self.pin, wanted),
            (Pin::Detail, Fidelity::Reduced) | (Pin::Reduced, Fidelity::Detailed)
        )
    }
    /// Take `level` at `now_ns`: the residence clock restarts and both pressure windows close,
    /// so the next switch needs fresh sustained pressure.
    fn enter(&mut self, now_ns: u64, level: Fidelity) {
        self.level = level;
        self.since_ns = now_ns;
        self.above_since = None;
        self.below_since = None;
    }
}
