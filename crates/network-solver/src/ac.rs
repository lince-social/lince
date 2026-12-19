//! Small-signal AC analysis, relative to the group's electrical reference.
//!
//! Resistors, switches, capacitors and inductors are taken as they are. A diode is its
//! small-signal conductance, a controlled source its gain times its controller's small-signal
//! current, and a regulator output the condition it holds — regulated, in dropout or at its
//! limit — all at this revision's solved DC operating point ([`Group::dc_across`]); a group with
//! a junction, a controlled source or a regulator and no operating point is refused rather than
//! linearized about anything else. A heat element has no small-signal electrical equivalent and
//! is refused.
//!
//! Every independent source but the excitation is zeroed: a voltage source is a short and a
//! current source an open.
use crate::{
    ElementId, Error, Group, Model, Node, RegulatorMode,
    linear::{Plan, System},
};
use std::collections::BTreeSet;

pub const METHOD: &str = "m6-ac/2";
/// The lowest frequency one analysis accepts, hertz.
pub const LOWEST_HZ: f64 = 0.001;
/// The highest frequency one analysis accepts, hertz.
pub const HIGHEST_HZ: f64 = 1e9;
/// The most nodes and voltage sources together one analysis solves.
pub const MAX_UNKNOWNS: usize = 32;
/// The most probes one analysis reads.
pub const MAX_PROBES: usize = 32;

#[derive(Clone, Copy, Debug)]
pub struct Phasor {
    pub real: f64,
    pub imag: f64,
}

/// What drives one analysis.
#[derive(Clone, Copy)]
enum Excitation {
    /// 1 V AC on this voltage source.
    Voltage(ElementId),
    /// 1 A AC into the first node and out of the second.
    Current(Node, Node),
}

impl Group {
    /// Peak voltage phasors in the requested node order, for 1 V AC on the voltage source
    /// `drive`.
    pub fn ac(&self, hz: f64, drive: ElementId, probes: &[Node]) -> Result<Vec<Phasor>, Error> {
        if !matches!(self.state.models[self.port(drive)?], Model::Voltage { .. }) {
            return Err(Error::InvalidModel);
        }
        self.small_signal(hz, Excitation::Voltage(drive), probes)
    }

    /// The impedance (Ω) between `a` and `b`: the voltage of `a` relative to `b` with 1 A AC
    /// driven into `a` and drawn from `b`, every independent source zeroed.
    pub fn impedance(&self, hz: f64, a: Node, b: Node) -> Result<Phasor, Error> {
        if a == b {
            return Err(Error::InvalidModel);
        }
        let v = self.small_signal(hz, Excitation::Current(a, b), &[a, b])?;
        Ok(Phasor {
            real: v[0].real - v[1].real,
            imag: v[0].imag - v[1].imag,
        })
    }

    fn small_signal(
        &self,
        hz: f64,
        excitation: Excitation,
        probes: &[Node],
    ) -> Result<Vec<Phasor>, Error> {
        if !(LOWEST_HZ..=HIGHEST_HZ).contains(&hz) || probes.len() > MAX_PROBES {
            return Err(Error::InvalidModel);
        }
        let s = &self.state;
        // The branch unknown of each voltage source, in port order.
        let mut branches = vec![None; s.models.len()];
        let mut n = s.nodes.len();
        for (branch, model) in branches.iter_mut().zip(&s.models) {
            if matches!(model, Model::Voltage { .. } | Model::Regulator { .. }) {
                *branch = Some(n);
                n += 1;
            }
        }
        if n > MAX_UNKNOWNS {
            return Err(Error::ResourceLimit);
        }
        let linearized = s
            .models
            .iter()
            .any(|m| {
                matches!(
                    m,
                    Model::Diode { .. } | Model::Controlled { .. } | Model::Regulator { .. }
                )
            });
        let bias: &[f64] = match &s.equilibrium {
            Some(x) => x,
            None if linearized => {
                return Err(Error::Unsupported(
                    "a junction, a controlled source or a regulator is linearized about the DC \
                     operating point, and this group has none",
                ));
            }
            None => &s.x,
        };
        let omega = std::f64::consts::TAU * hz;
        // The small-signal admittance (G, B) of a two-terminal element, `None` for a voltage
        // source, a heat element or a controlled source.
        let admittance = |i: usize| -> Option<(f64, f64)> {
            match s.models[i] {
                Model::Capacitor { farads, .. } => Some((0., omega * farads)),
                Model::Inductor { henries, .. } => Some((0., -1. / (omega * henries))),
                Model::Voltage { .. }
                | Model::Heat { .. }
                | Model::Controlled { .. }
                | Model::Regulator { .. } => None,
                // A resistor, a switch, a diode at its bias; a current source conducts nothing.
                model => model
                    .conduction(s.ports[i].voltage(bias))
                    .map(|(_, slope)| (slope, 0.)),
            }
        };
        let plan = Plan::new(vec![BTreeSet::new(); 2 * n]);
        let mut system = plan.system();
        for (i, port) in s.ports.iter().enumerate() {
            match s.models[i] {
                Model::Voltage { .. } => {
                    let k = branches[i];
                    for (pin, sign) in [(port.a, 1.), (port.b, -1.)] {
                        stamp(&mut system, n, pin, k, (sign, 0.));
                        stamp(&mut system, n, k, pin, (sign, 0.));
                    }
                    if matches!(excitation, Excitation::Voltage(id) if id == port.id) {
                        system.rhs(k, 1.);
                    }
                }
                Model::Regulator { input, law } => {
                    // Its branch current enters at a; its row is the condition it holds at the
                    // operating point, without the constant levels, which are not signals.
                    let k = branches[i];
                    stamp(&mut system, n, port.a, k, (1., 0.));
                    stamp(&mut system, n, port.b, k, (-1., 0.));
                    let q = s.ports[self.port(input)?];
                    let at = port.branch.ok_or(Error::InvalidModel)?;
                    match law.mode(port.voltage(bias), q.voltage(bias), -bias[at]) {
                        RegulatorMode::Regulating => {
                            stamp(&mut system, n, k, port.a, (1., 0.));
                            stamp(&mut system, n, k, port.b, (-1., 0.));
                            stamp(&mut system, n, k, q.a, (-law.line, 0.));
                            stamp(&mut system, n, k, q.b, (law.line, 0.));
                            stamp(&mut system, n, k, k, (-law.load_ohms, 0.));
                        }
                        RegulatorMode::Dropout => {
                            stamp(&mut system, n, k, port.a, (1., 0.));
                            stamp(&mut system, n, k, port.b, (-1., 0.));
                            stamp(&mut system, n, k, q.a, (-1., 0.));
                            stamp(&mut system, n, k, q.b, (1., 0.));
                        }
                        RegulatorMode::Limiting => stamp(&mut system, n, k, k, (-1., 0.)),
                    }
                }
                Model::Heat { .. } => return Err(Error::InvalidModel),
                Model::Controlled { source, gain } => {
                    let c = self.port(source)?;
                    let q = s.ports[c];
                    match branches[c] {
                        Some(k) => {
                            stamp(&mut system, n, port.a, Some(k), (gain, 0.));
                            stamp(&mut system, n, port.b, Some(k), (-gain, 0.));
                        }
                        None => {
                            let (g, b) = admittance(c).ok_or(Error::InvalidModel)?;
                            let y = (gain * g, gain * b);
                            for (row, sr) in [(port.a, 1.), (port.b, -1.)] {
                                for (col, sc) in [(q.a, 1.), (q.b, -1.)] {
                                    let y = (y.0 * sr * sc, y.1 * sr * sc);
                                    stamp(&mut system, n, row, col, y);
                                }
                            }
                        }
                    }
                }
                _ => {
                    let (g, b) = admittance(i).ok_or(Error::InvalidModel)?;
                    for (row, sr) in [(port.a, 1.), (port.b, -1.)] {
                        for (col, sc) in [(port.a, 1.), (port.b, -1.)] {
                            stamp(&mut system, n, row, col, (g * sr * sc, b * sr * sc));
                        }
                    }
                }
            }
        }
        if let Excitation::Current(a, b) = excitation {
            system.rhs(s.node(a)?, 1.);
            system.rhs(s.node(b)?, -1.);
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

/// Add the complex coefficient `G + jB` at row `i`, column `j` of the real-and-imaginary system
/// whose imaginary half starts at `n`.
fn stamp(
    system: &mut System<'_>,
    n: usize,
    i: Option<usize>,
    j: Option<usize>,
    (g, b): (f64, f64),
) {
    let (ii, jj) = (i.map(|k| k + n), j.map(|k| k + n));
    system.add(i, j, g);
    system.add(ii, jj, g);
    system.add(i, jj, -b);
    system.add(ii, j, b);
}

/// Inclusive log spacing. Single-point sweeps require identical limits.
pub fn frequencies(first: f64, last: f64, count: usize) -> Result<Vec<f64>, Error> {
    if count == 0 || count > 512 {
        return Err(Error::ResourceLimit);
    }
    if !(LOWEST_HZ..=HIGHEST_HZ).contains(&first)
        || !(first..=HIGHEST_HZ).contains(&last)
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
