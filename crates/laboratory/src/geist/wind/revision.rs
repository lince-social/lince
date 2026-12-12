//! Prepare a telescoping link or fairing away from the integrator. The design,
//! observer, expected tick and grant must still agree when it is installed.
use super::{Design, Digest, MS, Motion, digest};
use crate::geist::encode;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Change {
    pub base: Digest,
    pub revised: Digest,
    pub at_ns: u64,
    pub before: Motion,
    pub after: Motion,
    pub momentum_nm_s: f64,
    /// Signed actuator work, including the change of height relative to the fixed pivot.
    pub work_j: f64,
}

#[derive(Clone, Copy)]
pub(super) struct Prepared {
    expected: Design,
    next: Design,
    base: Digest,
    revised: Digest,
    grant: Digest,
    step: u64,
}

fn identity(d: Design) -> Result<Digest, String> {
    Ok(digest(&encode(&("original-bob/gravity/hinge-q-v/1", d))?))
}

impl Prepared {
    pub(super) fn new(old: Design, next: Design, grant: Digest, step: u64) -> Result<Self, String> {
        old.validate()?;
        next.validate()?;
        if next.model.mass_kg != old.model.mass_kg || next.pivot_m != old.pivot_m {
            return Err("moving the fixed anchor or exchanging mass requires a cold start".into());
        }
        if !(1..10_000).contains(&step) || !step.is_multiple_of(20) || old == next {
            return Err("choose a changed design and a decision boundary inside the trial".into());
        }
        Ok(Self {
            expected: old,
            next,
            grant,
            step,
            base: identity(old)?,
            revised: identity(next)?,
        })
    }

    pub(super) fn apply(
        self,
        design: &mut Design,
        state: &mut Motion,
        grant: Digest,
        step: u64,
    ) -> Result<Change, String> {
        // Full exact read set for this fixture. No serialization, heap allocation
        // or owner calls on the successful integration path.
        if grant != self.grant || step != self.step || *design != self.expected {
            return Err("retired design, step or redesign grant".into());
        }
        let a = design.model;
        let b = self.next.model;
        a.validate(*state)?;
        let momentum = a.inertia() * state.rate;
        let after = Motion {
            angle: state.angle,
            rate: if a.inertia() == b.inertia() {
                state.rate
            } else {
                momentum / b.inertia()
            },
        };
        b.validate(after)?;
        // Pendulum::energy zeroes the potential at each link's own lowest point.
        let work_j = (b.energy(after) - a.energy(*state))
            - a.mass_kg * a.gravity * (b.length_m - a.length_m);
        if !work_j.is_finite()
            || (momentum - b.inertia() * after.rate).abs() > 1e-10 * momentum.abs().max(1.)
        {
            return Err("unresolved telescoping-link transfer".into());
        }
        let receipt = Change {
            base: self.base,
            revised: self.revised,
            at_ns: step * MS,
            before: *state,
            after,
            momentum_nm_s: momentum,
            work_j,
        };
        (*design, *state) = (self.next, after);
        Ok(receipt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_is_conditional_and_preserves_world_angular_momentum() {
        let mut d = Design::default();
        let mut next = d;
        next.model.length_m = 0.5;
        let mut s = Motion {
            angle: 0.,
            rate: 0.2,
        };
        let pre = (d, s);
        let proposal = Prepared::new(d, next, [1; 32], 4000).unwrap();
        assert!(proposal.apply(&mut d, &mut s, [2; 32], 4000).is_err());
        assert!(proposal.apply(&mut d, &mut s, [1; 32], 4001).is_err());
        assert_eq!((d, s), pre);
        let receipt = proposal.apply(&mut d, &mut s, [1; 32], 4000).unwrap();
        assert!((s.rate - 0.8).abs() < 1e-12);
        assert!((receipt.work_j - (4.905 + 0.06)).abs() < 1e-12);
        assert!(proposal.apply(&mut d, &mut s, [1; 32], 4000).is_err());
        assert_eq!(d, next);
        assert_eq!(s, receipt.after);
    }
}
