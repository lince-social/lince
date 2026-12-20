//! Algebraic source stamps for two named across variables within one small M6 group.
//! The ordinary group initializer, SDIRK controller, LU and checkpoint handle both domains.
use crate::{Error, Group, Node, State, linear::System, step};
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Law {
    /// Current from the electrical node to ground; the thermal node receives V*I.
    Joule { ohms: f64, alpha: f64 },
    /// Inject gain times the first node's across variable into the second node.
    Transfer { gain: f64 },
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coupling {
    pub driver: Node,
    pub receiver: Node,
    pub law: Law,
}
impl Coupling {
    fn indices(self, s: &State) -> Result<(usize, usize), Error> {
        let p = s.node(self.driver)?.ok_or(Error::InvalidModel)?;
        let t = s.node(self.receiver)?.ok_or(Error::InvalidModel)?;
        if p == t {
            return Err(Error::InvalidModel);
        }
        Ok((p, t))
    }
    pub(crate) fn validate(self, s: &State) -> Result<(), Error> {
        self.indices(s)?;
        match self.law {
            Law::Transfer { gain } if gain.is_finite() => Ok(()),
            Law::Joule { ohms, alpha }
                if ohms.is_finite() && ohms > 0. && alpha.is_finite() && alpha >= 0. =>
            {
                Ok(())
            }
            _ => Err(Error::InvalidModel),
        }
    }
    pub(crate) fn stamp(self, s: &State, x: &[f64], a: &mut System<'_>) -> Result<(), Error> {
        let (p, t) = self.indices(s)?;
        let (v, temp) = (x[p], x[t]);
        match self.law {
            Law::Transfer { gain } => a.add(Some(t), Some(p), -gain),
            Law::Joule { ohms, alpha } => {
                let factor = 1. + alpha * temp;
                if factor <= 0. || !factor.is_finite() {
                    return Err(Error::NonConverged);
                }
                let g = 1. / (ohms * factor);
                let i = v * g;
                let di_dt = -i * alpha / factor;
                a.add(Some(p), Some(p), g);
                a.add(Some(p), Some(t), di_dt);
                a.rhs(Some(p), di_dt * temp);
                a.add(Some(t), Some(p), -2. * i);
                a.add(Some(t), Some(t), -v * di_dt);
                a.rhs(Some(t), -v * i - v * di_dt * temp);
            }
        }
        Ok(())
    }
    pub(crate) fn converged(self, s: &State, x: &[f64], next: &[f64]) -> Result<bool, Error> {
        if matches!(self.law, Law::Transfer { .. }) {
            return Ok(true);
        }
        let (p, t) = self.indices(s)?;
        Ok([p, t]
            .into_iter()
            .all(|i| (next[i] - x[i]).abs() <= 1e-10 * (1. + next[i].abs())))
    }
    pub(crate) fn fingerprint(self, put: &mut impl FnMut(u64)) {
        put(self.driver);
        put(self.receiver);
        match self.law {
            Law::Joule { ohms, alpha } => {
                put(1);
                put(ohms.to_bits());
                put(alpha.to_bits())
            }
            Law::Transfer { gain } => {
                put(2);
                put(gain.to_bits())
            }
        }
    }
}
impl Group {
    /// Install a bounded set in one revision. A failed projection leaves the old state live.
    pub fn set_couplings(&mut self, revision: u64, links: &[Coupling]) -> Result<(), Error> {
        if revision != self.revision() {
            return Err(Error::Stale);
        }
        if links.len() > 16 || !links.is_empty() && self.unknowns() > 64 {
            return Err(Error::ResourceLimit);
        }
        let mut candidate = self.get_state();
        for &link in links {
            link.validate(&candidate)?;
        }
        let storage = candidate.storage(&candidate.x);
        candidate.couplings = links.to_vec();
        candidate.revision = revision.checked_add(1).ok_or(Error::ResourceLimit)?;
        step::initialize(&self.plan, &mut candidate, &storage)?;
        self.state = candidate;
        Ok(())
    }
}

/// Construct a single group with its laws already in the initial solve.
/// A current-driven Joule element can be the only return path. Projecting
/// that network without the law first would leave its driver floating.
pub fn group(
    authority: u64,
    revision: u64,
    elements: &[crate::Element],
    reference: Node,
    links: &[Coupling],
) -> Result<Group, Error> {
    crate::assemble(authority, revision, elements, &[reference], links)?
        .pop()
        .ok_or(Error::MissingReference(reference))
}
