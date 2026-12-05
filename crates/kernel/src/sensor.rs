//! When a sensor sees (D07.6): the timing rules functional devices use on this kernel.
//!
//! - A **scripted** target, whose motion is known ahead, is seen at the analytic time of impact
//!   ([`time_of_entry`]), to the nanosecond.
//! - A **simulated** body is seen at the Dynamics tick that finds it inside: 120 Hz, 8.3 ms
//!   ([`lince_wire::stepping::DYNAMICS`]).
//! - A **sampled** sensor sees a crossing only when the target cannot pass through the region
//!   between two samples: speed × period < region depth ([`covers`]).

use lince_wire::stepping::{SECOND, Time};

/// How a sensor's events are timed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Timing {
    /// A scripted target: the analytic time of impact.
    Analytic,
    /// A simulated body: the Dynamics tick.
    Tick,
    /// Sampled every `period` ns.
    Sampled { period: Time },
}

/// Whether a sampled sensor of `period` ns sees every target up to `speed` (units per second)
/// cross a region `depth` units deep.
pub fn covers(speed: f64, period: Time, depth: f64) -> bool {
    speed.abs() * (period as f64 / SECOND as f64) < depth
}

/// When a target at `start` moving at `velocity` (units per second, along one axis) first enters
/// the interval `[min, max]`, as a time `from` on; `None` if it never does. Already inside: `from`.
pub fn time_of_entry(from: Time, start: f64, velocity: f64, min: f64, max: f64) -> Option<Time> {
    if (min..=max).contains(&start) {
        return Some(from);
    }
    let edge = if start < min { min } else { max };
    let dt = (edge - start) / velocity;
    if !dt.is_finite() || dt < 0.0 {
        return None;
    }
    Some(from.saturating_add((dt * SECOND as f64).ceil() as Time))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_wire::stepping::DYNAMICS;

    #[test]
    fn the_coverage_rule_and_the_analytic_time_of_impact() {
        let tick = DYNAMICS.period;
        assert!(covers(1.0, tick, 0.01), "1 m/s against 1 cm at 120 Hz");
        assert!(
            !covers(10.0, tick, 0.01),
            "10 m/s passes through 1 cm unseen"
        );
        assert_eq!(time_of_entry(0, 0.0, 2.0, 1.0, 2.0), Some(SECOND / 2));
        assert_eq!(time_of_entry(5, 1.5, 2.0, 1.0, 2.0), Some(5));
        assert_eq!(time_of_entry(0, 3.0, 2.0, 1.0, 2.0), None, "moving away");
        assert_eq!(time_of_entry(0, 0.0, 0.0, 1.0, 2.0), None, "standing still");
    }
}
