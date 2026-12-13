//! The fixture inserts a co-moving pin on the one metre, one kilogram axis.
//! Private trials only. An edit to the authored mechanism still needs Keep.
use super::{Motion, TwoLink};
use crate::geist::{
    Digest,
    runtime::{Pendulum, SwingClock},
};
use serde::{Deserialize, Serialize};

/// Resolved by the owner from the authorized experiment and live stock.
/// The grant is never serialized as part of a transferable design.
#[derive(Clone, Copy, Debug)]
pub struct Boundary {
    pub source: Digest,
    pub grant: Digest,
    pub at_ns: u64,
    pub available_kg: f64,
}

pub struct PreparedPin {
    expected: Boundary,
    imported_kg: f64,
    limits_rad: Option<[f64; 2]>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Transfer {
    pub at_ns: u64,
    pub original: Motion,
    /// Right and up in the gravity frame.
    pub incoming_kg_m_s: [f64; 2],
    /// Zero is the midpoint's lowest position.
    pub incoming_potential_j: f64,
    pub endpoint_error_m: f64,
    pub speed_error_rad_s: f64,
}

impl PreparedPin {
    pub fn prepare(
        expected: Boundary,
        imported_kg: f64,
        limits_rad: Option<[f64; 2]>,
    ) -> Result<Self, &'static str> {
        if expected.grant == [0; 32]
            || expected.source == [0; 32]
            || !expected.at_ns.is_multiple_of(1_000_000)
            || !(0.01..=5.).contains(&imported_kg)
            || !expected.available_kg.is_finite()
            || imported_kg > expected.available_kg
        {
            return Err("invalid pin source, grant, mass or step");
        }
        // The old rod is straight. A stop excluding zero relative angle
        // would require an unaccounted discontinuity or a different model.
        if limits_rad.is_some_and(|[lo, hi]| {
            !lo.is_finite() || !hi.is_finite() || lo >= hi || lo > 0. || hi < 0.
        }) {
            return Err("joint limits exclude the original pose");
        }
        Ok(Self {
            expected,
            imported_kg,
            limits_rad,
        })
    }

    /// Preparation does not cache a pose. The owner samples motion at the
    /// agreed step and installs the complete replacement only on success.
    pub fn resolve(
        self,
        current: Boundary,
        state: Motion,
        cancelled: impl FnOnce() -> bool,
    ) -> Result<(TwoLink, Transfer), String> {
        if current.source != self.expected.source
            || current.grant != self.expected.grant
            || current.at_ns != self.expected.at_ns
            || !current.available_kg.is_finite()
            || current.available_kg < self.imported_kg
        {
            return Err("stale pin, changed grant or withdrawn stock".into());
        }
        let mut links = TwoLink::insert(state, self.imported_kg)?;
        links.limits_rad = self.limits_rad;
        let observed = links.observed()?;
        let (s, c) = state.angle.sin_cos();
        let (x, down) = observed.angle.sin_cos();
        let scale = self.imported_kg * 0.5 * state.rate;
        let transfer = Transfer {
            at_ns: current.at_ns,
            original: state,
            incoming_kg_m_s: [scale * c, scale * s],
            incoming_potential_j: 0.5 * self.imported_kg * 9.81 * (1. - c),
            endpoint_error_m: (x - s).hypot(down - c),
            speed_error_rad_s: (observed.rate - state.rate).abs(),
        };
        if transfer.endpoint_error_m > 1e-12
            || transfer.speed_error_rad_s > 1e-12 * state.rate.abs().max(1.)
        {
            return Err("pin projection displaced the original bob".into());
        }
        if cancelled() {
            return Err("pin insertion cancelled".into());
        }
        Ok((links, transfer))
    }
}

pub(super) fn exercise(
    source: Digest,
    grant: Digest,
    stop: &impl Fn() -> bool,
) -> Result<(TwoLink, Transfer), String> {
    let boundary = Boundary {
        source,
        grant,
        at_ns: 20_000_000,
        available_kg: 0.25,
    };
    let pin = PreparedPin::prepare(boundary, 0.25, None)?;
    let mut axis = SwingClock::new(
        Pendulum {
            damping: 0.,
            ..Pendulum::default()
        },
        Motion {
            angle: 0.2,
            rate: 0.5,
        },
        1_000_000,
    )?;
    axis.advance(0., boundary.at_ns)?;
    let (mut links, transfer) = pin.resolve(
        Boundary {
            at_ns: axis.now(),
            ..boundary
        },
        axis.motion(),
        stop,
    )?;
    for _ in 20..100 {
        if stop() {
            return Err("link trial cancelled".into());
        }
        links.advance_ms()?;
    }
    Ok((links, transfer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_pin_transfers_the_actual_boundary_state_or_is_discarded() {
        let context = Boundary {
            source: [1; 32],
            grant: [2; 32],
            at_ns: 20_000_000,
            available_kg: 0.25,
        };
        let prepare = || PreparedPin::prepare(context, 0.25, None).unwrap();
        let pin = prepare();
        let mut clock = SwingClock::new(Pendulum::default(), Motion::default(), 1_000_000).unwrap();
        clock.impulse(0.2).unwrap();
        clock.advance(0., context.at_ns).unwrap();
        let state = clock.motion();
        assert!(state.angle > 0. && state.rate > 0.);
        for changed in [
            Boundary {
                grant: [3; 32],
                ..context
            },
            Boundary {
                source: [4; 32],
                ..context
            },
            Boundary {
                available_kg: 0.21,
                ..context
            },
            Boundary {
                at_ns: clock.now() + 1_000_000,
                ..context
            },
        ] {
            assert!(prepare().resolve(changed, state, || false).is_err());
        }
        assert!(PreparedPin::prepare(context, 0.25, Some([0.1, 1.])).is_err());
        assert!(prepare().resolve(context, state, || true).is_err());
        let (mut links, transfer) = pin.resolve(context, state, || false).unwrap();
        assert_eq!(links.links, [state, state]);
        assert_eq!(clock.motion(), state);
        let (s, c) = state.angle.sin_cos();
        let [px, py] = transfer.incoming_kg_m_s;
        assert!((px * s - py * c).abs() < 1e-12);
        assert!((px.hypot(py) - links.imported_kg * state.rate / 2.).abs() < 1e-12);
        assert!((0.5 * (px * c + py * s) - links.angular_momentum_in).abs() < 1e-12);
        assert!(
            ((px * px + py * py) / (2. * links.imported_kg) - links.kinetic_in_j).abs() < 1e-12
        );
        assert!(
            (transfer.incoming_potential_j - links.imported_kg * 9.81 * (1. - c) / 2.).abs()
                < 1e-12
        );
        links.advance_ms().unwrap();
        assert_ne!(links.links[0].rate, links.links[1].rate);
        assert_eq!(clock.motion(), state);
        let blocked = PreparedPin::prepare(context, 0.25, Some([-1e-12, 1e-12])).unwrap();
        let (mut blocked, _) = blocked.resolve(context, state, || false).unwrap();
        assert!(blocked.advance_ms().is_err());
        assert_eq!(blocked.links, [state, state]);
    }
}
