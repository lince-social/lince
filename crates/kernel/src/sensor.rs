use lince_wire::stepping::{SECOND, Time};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Timing {
    Analytic,
    Tick,
    Sampled { period: Time },
}

pub fn covers(speed: f64, period: Time, depth: f64) -> bool {
    speed.abs() * (period as f64 / SECOND as f64) < depth
}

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
