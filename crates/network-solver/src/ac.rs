//! 1 V AC excitation, relative to the group's electrical reference and current bias snapshot.
use crate::{ElementId, Error, Group, Model, Node, linear::Plan};
use std::collections::BTreeSet;

pub const METHOD: &str = "m6-ac/1";
#[derive(Clone, Copy, Debug)]
pub struct Phasor {
    pub real: f64,
    pub imag: f64,
}

impl Group {
    /// Peak voltage phasors in the requested node order. Each linear element's
    /// derivative is constant throughout its domain, including at this bias.
    pub fn ac(&self, hz: f64, drive: ElementId, probes: &[Node]) -> Result<Vec<Phasor>, Error> {
        if !(0.001..=1e9).contains(&hz) || probes.len() > 32 {
            return Err(Error::InvalidModel);
        }
        let s = &self.state;
        if !matches!(s.models[self.port(drive)?], Model::Voltage { .. }) {
            return Err(Error::InvalidModel);
        }
        let n = s.nodes.len()
            + s.models
                .iter()
                .filter(|m| matches!(m, Model::Voltage { .. }))
                .count();
        if n > 32 {
            return Err(Error::ResourceLimit);
        }
        let plan = Plan::new(vec![BTreeSet::new(); 2 * n]);
        let mut system = plan.system();
        let omega = std::f64::consts::TAU * hz;
        let mut branch = s.nodes.len();
        for (port, model) in s.ports.iter().zip(&s.models) {
            let (g, b) = match *model {
                Model::Resistor { ohms } => (ohms.recip(), 0.),
                Model::Switch {
                    closed,
                    on_ohms,
                    off_ohms,
                } => (if closed { on_ohms } else { off_ohms }.recip(), 0.),
                Model::Capacitor { farads, .. } => (0., omega * farads),
                Model::Inductor { henries, .. } => (0., -1. / (omega * henries)),
                Model::Current { .. } => continue,
                Model::Voltage { .. } => {
                    for (pin, sign) in [(port.a, 1.), (port.b, -1.)] {
                        for offset in [0, n] {
                            let p = pin.map(|i| i + offset);
                            let k = Some(branch + offset);
                            system.add(p, k, sign);
                            system.add(k, p, sign);
                        }
                    }
                    if port.id == drive {
                        system.rhs(Some(branch), 1.)
                    }
                    branch += 1;
                    continue;
                }
                Model::Diode { .. } | Model::Heat { .. } | Model::Controlled { .. } => {
                    return Err(Error::InvalidModel);
                }
            };
            for (i, si) in [(port.a, 1.), (port.b, -1.)] {
                for (j, sj) in [(port.a, 1.), (port.b, -1.)] {
                    let sign = si * sj;
                    let ii = i.map(|k| k + n);
                    let jj = j.map(|k| k + n);
                    system.add(i, j, g * sign);
                    system.add(ii, jj, g * sign);
                    system.add(i, jj, -b * sign);
                    system.add(ii, j, b * sign);
                }
            }
        }
        let x = system.solve()?;
        probes
            .iter()
            .map(|id| {
                Ok(match s.node(*id)? {
                    None => Phasor { real: 0., imag: 0. },
                    Some(i) => Phasor {
                        real: x[i],
                        imag: x[n + i],
                    },
                })
            })
            .collect()
    }
}

/// Inclusive log spacing. Single-point sweeps require identical limits.
pub fn frequencies(first: f64, last: f64, count: usize) -> Result<Vec<f64>, Error> {
    if count == 0 || count > 512 {
        return Err(Error::ResourceLimit);
    }
    if !(0.001..=1e9).contains(&first)
        || !(first..=1e9).contains(&last)
        || (count == 1 && first != last)
    {
        return Err(Error::InvalidModel);
    }
    Ok((0..count)
        .map(|i| {
            if i + 1 == count {
                last
            } else {
                first * (last / first).powf(i as f64 / (count - 1) as f64)
            }
        })
        .collect())
}
