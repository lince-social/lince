//! Lince times are absolute integer nanoseconds. Translate relative to
//! the experiment origin *before* converting to a floating-point clock.
//! Refuse a timeline whose adjacent ticks collapse in FMI seconds.
use super::{
    Binding, Capabilities, Fmu, Step, TIME_TOLERANCE_S, thermal::MAX_POINTS, to_fmi_seconds,
};
use crate::Error;
use lince_kernel::Time;

fn epsilon(seconds: f64) -> f64 {
    // Cover rounding of the conversion and a single floating addition.
    // This is never allowed to cover half of a clock tick.
    TIME_TOLERANCE_S.max(seconds.abs() * f64::EPSILON * 2.)
}

fn checked(ns: i128, resolution: i128) -> Option<f64> {
    if ns < 0 || resolution <= 0 {
        return None;
    }
    let seconds = to_fmi_seconds(ns);
    let quantum = to_fmi_seconds(resolution);
    let next = to_fmi_seconds(ns.checked_add(resolution)?);
    (seconds.is_finite() && next > seconds && epsilon(seconds) < quantum * 0.5).then_some(seconds)
}

pub(super) fn accept(requested: i128, returned: f64, resolution: i128) -> Step {
    let Some(target) = checked(requested, resolution) else {
        return Step::Invalid;
    };
    if !returned.is_finite() || returned < 0. {
        return Step::Invalid;
    }
    if (returned - target).abs() <= epsilon(target) {
        Step::Reached
    } else if returned < target {
        Step::Early {
            last_successful_s: returned,
        }
    } else {
        Step::Overshot {
            reported_s: returned,
        }
    }
}

pub(super) fn seconds(t: Time, origin: Time) -> Result<f64, String> {
    let relative = i128::from(t) - i128::from(origin);
    checked(relative, 1).ok_or_else(|| {
        format!("The FMI clock cannot resolve one nanosecond at {t} ns from origin {origin} ns")
    })
}

pub(super) fn validate(
    points: &[u64],
    caps: &Capabilities,
    origin: u64,
) -> Result<Vec<Time>, Error> {
    if !(2..=MAX_POINTS).contains(&points.len())
        || points[0] != 0
        || !points.windows(2).all(|w| w[0] < w[1])
    {
        return Err(Error::Refused(format!(
            "Choose 2 to {MAX_POINTS} strictly increasing communication points beginning at zero"
        )));
    }
    let mut schedule = Vec::with_capacity(points.len());
    for &ms in points {
        let absolute = ms
            .checked_mul(1_000_000)
            .and_then(|delta| origin.checked_add(delta))
            .ok_or_else(|| {
                Error::Refused(format!(
                    "Origin {origin} ns and communication time {ms} ms overflow the Lince clock"
                ))
            })?;
        seconds(absolute, origin).map_err(Error::Refused)?;
        if let Some(&last) = schedule.last() {
            let dt = absolute - last;
            if !caps.can_handle_variable_step && dt != points[1] * 1_000_000 {
                return Err(Error::Refused(format!(
                    "A fixed-step FMU cannot change communication interval at {ms} ms"
                )));
            }
            if let Some(tick) = caps.internal_step_ns
                && (tick == 0 || dt % tick != 0)
            {
                return Err(Error::Refused(format!(
                    "The interval ending at {ms} ms must span whole internal steps of {tick} ns"
                )));
            }
        }
        schedule.push(absolute);
    }
    Ok(schedule)
}

impl Binding {
    /// Validate before launching a worker, and again at the domain boundary
    /// for hand-built bindings and non-worker host implementations.
    pub fn communication_points(&self, model: &Fmu) -> Result<Vec<Time>, Error> {
        let origin = Time::try_from(self.origin_ns).map_err(|_| {
            Error::Refused(format!(
                "The time origin {} ns is outside the Lince clock",
                self.origin_ns
            ))
        })?;
        validate(&self.schedule_ms, &model.capabilities, origin)
    }
}

/// Check the *actual* result before publishing time, output or an event.
/// Reject fractional early instants that cannot be replayed on the master.
pub(super) fn returned(
    from: Time,
    target: Time,
    origin: Time,
    result: super::Returned,
    variable: bool,
    tick: Option<u64>,
) -> Result<Time, String> {
    if result.terminate {
        return Err(format!(
            "The model requested termination at {} s",
            result.last_successful_s
        ));
    }
    if result.event && !result.early {
        return Err("Event mode was not negotiated for a completed communication point".into());
    }
    let last = result.last_successful_s;
    let requested = i128::from(target) - i128::from(origin);
    match super::accept_step(requested, last, 1) {
        Step::Reached if result.early => {
            Err("Early return must identify a point before the requested time".into())
        }
        Step::Reached => Ok(target),
        Step::Early { .. } if !result.early => Err(format!(
            "It reached {last} s without returning early. The communication point {target} ns is unmet."
        )),
        Step::Early { .. } if !variable => Err("A fixed communication step ended early".into()),
        Step::Early { .. } => {
            let ns = (last * 1e9).round() as i128;
            if !matches!(super::accept_step(ns, last, 1), Step::Reached) {
                return Err(format!(
                    "The early return at {last} s is off the nanosecond grid"
                ));
            }
            let absolute = Time::try_from(ns)
                .ok()
                .and_then(|t| origin.checked_add(t))
                .filter(|&t| from < t && t < target)
                .ok_or_else(|| {
                    format!("The early return at {last} s made no progress in {from}..{target} ns")
                })?;
            if tick.is_some_and(|tick| tick == 0 || (absolute - from) % tick != 0) {
                return Err("The early return splits a fixed internal step".into());
            }
            Ok(absolute)
        }
        Step::Overshot { .. } => Err(format!(
            "The FMU reported {last} s past the requested communication point"
        )),
        Step::Invalid => Err("The FMU returned an invalid or unresolved time".into()),
    }
}
