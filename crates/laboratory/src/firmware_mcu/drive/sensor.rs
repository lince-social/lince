//! A purely resistive demand port. A representation change may replace this
//! algebraic group only. The CPU and both mechanical states stay live.
use super::ControlLoop;
use lince_network_solver::{Element, Group, Model, groups};
use lince_wire::time::thread_cpu_ns;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Authored,
    Functional,
    Wired,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SignalNets {
    pub source: u64,
    pub adc: u64,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct DrivePlan {
    pub authored: SignalNets,
    pub wired: SignalNets,
    pub initial_volts: f64,
    /// One entry per quarter of a run. The voltage changes halfway through.
    pub modes: [Mode; 4],
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Switch {
    pub ns: u64,
    pub from: Mode,
    pub to: Mode,
    pub pc: u32,
    pub x2: u32,
    pub retired: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PortCost {
    pub unknowns: usize,
    pub retained_bytes: usize,
    pub cpu_ns: u64,
    pub active_ns: u64,
}

impl SignalNets {
    fn group(self, voltage: f64) -> Result<Group, String> {
        let rail = u64::MAX;
        if [self.source, self.adc].iter().any(|&n| n == 0 || n == rail) {
            return Err("Signal net collides with an instrument reference".into());
        }
        let circuit = [
            Element {
                id: 1,
                a: rail,
                b: 0,
                model: Model::Voltage { volts: voltage },
            },
            Element {
                id: 2,
                a: rail,
                b: self.source,
                model: Model::Resistor { ohms: 1_000. },
            },
            Element {
                id: 3,
                a: self.adc,
                b: 0,
                model: Model::Resistor { ohms: 100_000. },
            },
        ];
        // The voltage source and ADC load always share the instrument return.
        let mut domains =
            groups(132, self.revision, &circuit, &[0]).map_err(|e| format!("{e:?}"))?;
        if domains.len() != 1 {
            return Err("Expected one referenced sensor group".into());
        }
        Ok(domains.remove(0))
    }

    fn divider(self, supply: f64) -> f64 {
        if self.source == self.adc {
            supply * 100. / 101.
        } else {
            0.
        }
    }

    fn observe(self, group: &Group, supply: f64) -> Result<(f64, f64), String> {
        let volts = group.volts(self.adc).map_err(|e| format!("{e:?}"))?;
        let amps = -group.amps(1).map_err(|e| format!("{e:?}"))?;
        let expected = self.divider(supply);
        if !volts.is_finite()
            || !amps.is_finite()
            || (volts - expected).abs() > 1e-8
            || (amps - expected / 100_000.).abs() > 1e-9
        {
            return Err("ADC net disagrees with the loaded divider reference".into());
        }
        Ok((volts, amps))
    }

    /// The same DC group used by the static port inspector and the live worker.
    pub fn sample(self, supply: f64) -> Result<(f64, f64), String> {
        self.observe(&self.group(supply)?, supply)
    }
}

impl DrivePlan {
    fn nets(&self, mode: Mode) -> SignalNets {
        if mode == Mode::Wired {
            self.wired
        } else {
            self.authored
        }
    }
}

pub(super) struct Sensor {
    plan: DrivePlan,
    mode: Mode,
    group: Option<Group>,
    supply: Option<f64>,
}

impl Sensor {
    pub(super) fn new(plan: DrivePlan) -> Result<Self, String> {
        if plan.initial_volts != 1. && plan.initial_volts != 2. {
            return Err("Expected the one or two volt sensor fixture".into());
        }
        Ok(Self {
            plan,
            mode: plan.modes[0],
            group: None,
            supply: None,
        })
    }

    pub(super) fn step(
        &mut self,
        k: usize,
        cpu: &super::Cpu,
        report: &mut ControlLoop,
    ) -> Result<f64, String> {
        let start = thread_cpu_ns();
        let mode = self.plan.modes[k / super::QUARTER];
        let nets = self.plan.nets(mode);
        let supply = if k < 2 * super::QUARTER {
            self.plan.initial_volts
        } else {
            3. - self.plan.initial_volts
        };
        let switched = mode != self.mode;
        if switched {
            // Both authorized input levels must have the same loaded transfer,
            // even when the supply and representation change on the same tick.
            let previous = self.plan.nets(self.mode);
            for level in [1., 2.] {
                if (previous.divider(level) - nets.divider(level)).abs() > 1e-8 {
                    return Err("Incompatible signal path. Check the wired jumper.".into());
                }
            }
        }
        if switched || self.supply.is_none() {
            self.group = if mode == Mode::Functional {
                None
            } else {
                Some(nets.group(supply)?)
            };
        } else if self.supply != Some(supply)
            && let Some(g) = &mut self.group
        {
            g.edit(g.revision(), 1, Model::Voltage { volts: supply })
                .map_err(|e| format!("{e:?}"))?;
        }
        let cost = &mut report.ports[mode as usize];
        let volts = if let Some(g) = &self.group {
            cost.unknowns = cost.unknowns.max(g.unknowns());
            cost.retained_bytes = cost
                .retained_bytes
                .max(size_of::<Group>() + g.retained_bytes());
            nets.observe(g, supply)?.0
        } else {
            cost.retained_bytes = size_of::<SignalNets>();
            nets.divider(supply)
        };
        if switched {
            report.switches.push(Switch {
                ns: k as u64 * super::DT_NS,
                from: self.mode,
                to: mode,
                pc: cpu.pc,
                x2: cpu.r[2],
                retired: report.retired,
            });
        }
        self.mode = mode;
        self.supply = Some(supply);
        report.volts.push(volts);
        cost.cpu_ns += thread_cpu_ns().saturating_sub(start);
        cost.active_ns += super::DT_NS;
        Ok(volts)
    }
}
