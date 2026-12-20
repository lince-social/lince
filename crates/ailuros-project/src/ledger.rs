//! Stage 21: the time-ordered service study.
//!
//! A [`Ledger`] is a sequence of [`Interval`]s for one physical unit at one installation: what
//! was offered to storage, what was demanded of it and what was lost on the way, each over a
//! closed span of seconds.
//!
//! **Settling** ([`Ledger::settle`]) walks them in time order. Intervals are split at state
//! changes and at the storage bounds, losses are accounted **once** — on the offered side, where
//! they occur — and unserved demand stays explicit rather than being quietly carried forward.
//!
//! **Order decides the state.** The same 4 Wh offered before a demand and after it leave two
//! different closing states: offered first, storage reaches the demand and closes at 1 Wh with
//! nothing unserved; offered afterwards, only 1 Wh is there to serve, 3 Wh goes unserved and the
//! ledger closes at 4 Wh. Both balance. Raising the morning offer to 6 Wh leaves 2 Wh **unused**,
//! because the capacity is reached, and closes at 1 Wh again.
//!
//! **Unserved demand is not energy.** It is kept out of the energy sum and reported on its own
//! ([`Settled::unmet_wh`]), because adding it to anything would make a shortfall look like a
//! supply.
//!
//! **Simulation leaves stock unchanged.** There is no inventory handle in this module.
//! [`Ledger::confirmed_movements`] answers only the movements explicitly marked confirmed, and
//! those are the only ones `lince_store`'s inventory is ever fed: a projected exchange moves
//! nothing.

pub mod day;
pub mod maintenance;
pub mod policy;
pub mod transfer;
use crate::Error;

/// One closed span of the study.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval {
    /// Start, seconds from the study's origin, included.
    pub from_s: u64,
    /// End, seconds from the study's origin, excluded.
    pub to_s: u64,
    /// Energy offered to storage over this span, watt hours.
    pub offered_wh: f64,
    /// Energy demanded of storage over this span, watt hours.
    pub demanded_wh: f64,
    /// Energy lost getting the offer into storage, watt hours. Counted once, here.
    pub losses_wh: f64,
}

impl Interval {
    /// A span that offers energy and demands none.
    pub fn offer(from_s: u64, to_s: u64, offered_wh: f64) -> Interval {
        Interval {
            from_s,
            to_s,
            offered_wh,
            demanded_wh: 0.0,
            losses_wh: 0.0,
        }
    }

    /// A span that demands energy and offers none.
    pub fn demand(from_s: u64, to_s: u64, wanted_wh: f64) -> Interval {
        Interval {
            from_s,
            to_s,
            offered_wh: 0.0,
            demanded_wh: wanted_wh,
            losses_wh: 0.0,
        }
    }

    /// Whether this span offers or demands anything at all.
    pub fn active(&self) -> bool {
        self.offered_wh != 0.0 || self.demanded_wh != 0.0
    }

    /// What the storage is doing over this span: `(offering, demanding)`. A change of this pair
    /// is a state change, and the ledger splits at it.
    pub fn state(&self) -> (bool, bool) {
        (self.offered_wh > 0.0, self.demanded_wh > 0.0)
    }
}

/// One movement of physical stock.
#[derive(Clone, Debug, PartialEq)]
pub struct Movement {
    /// What moved: a pack, a connector, a pod.
    pub item: String,
    pub quantity: f64,
    pub unit: String,
    /// The installation it moved at.
    pub installation: String,
    /// The physical unit's serial, when the movement is of one identified unit.
    pub unit_serial: Option<String>,
    /// Seconds from the study's origin.
    pub at_s: u64,
    /// `true` only when a person confirmed the movement happened. A simulated or proposed
    /// exchange is never confirmed.
    pub confirmed: bool,
}

/// What settling a ledger established.
#[derive(Clone, Debug, PartialEq)]
pub struct Settled {
    /// Stored energy at close, watt hours.
    pub closing_wh: f64,
    /// Demand that could not be served, watt hours. Kept out of the energy sum.
    pub unmet_wh: f64,
    /// Energy offered that storage could not take, watt hours.
    pub excess_wh: f64,
    /// The instants the ledger split at: every state change and every storage bound reached.
    pub splits: Vec<u64>,
}

impl Settled {
    /// Whether the books balance: opening plus net input equals closing plus served plus losses
    /// plus unused, within `tolerance_wh`.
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

/// A time-ordered service study for one unit at one installation.
#[derive(Clone, Debug, PartialEq)]
pub struct Ledger {
    /// The physical unit's serial. Observed capacity, connector cycles and repairs attach here.
    pub unit: String,
    /// The installation it serves.
    pub installation: String,
    /// The spans, in time order.
    pub intervals: Vec<Interval>,
    /// Stock movements this study records. Only the confirmed ones are ever acted on.
    pub movements: Vec<Movement>,
}

impl Ledger {
    /// An empty study for one unit at one installation.
    pub fn new(unit: &str, installation: &str) -> Ledger {
        Ledger {
            unit: unit.to_string(),
            installation: installation.to_string(),
            intervals: Vec::new(),
            movements: Vec::new(),
        }
    }

    /// Refuse a study whose spans are not in order or do not close.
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

    /// Settle the study from an opening state.
    ///
    /// `bounds` is `(floor, capacity)` in watt hours: storage never falls below the floor and
    /// never rises above the capacity. The offer is reduced by the interval's losses — once, here
    /// — then added up to the capacity, and the remainder is *unused*, not stored. Demand is
    /// served down to the floor and whatever is left of it is *unserved*, not deferred.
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
            // Coincident load consumes the net offer directly. Only the
            // difference reaches storage or a bound during this span.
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

    /// The energy actually served over the whole study, watt hours: demanded less unserved.
    pub fn served_wh(&self, storage_wh: f64, bounds: (f64, f64)) -> f64 {
        let demanded: f64 = self.intervals.iter().map(|i| i.demanded_wh).sum();
        demanded - self.settle(storage_wh, bounds).unmet_wh
    }

    /// The movements a person confirmed. **Only these** are fed to inventory; a simulated run
    /// contributes none, because a projection moves no physical stock.
    pub fn confirmed_movements(&self) -> Vec<Movement> {
        self.movements
            .iter()
            .filter(|m| m.confirmed)
            .cloned()
            .collect()
    }
}
