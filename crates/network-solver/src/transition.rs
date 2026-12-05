//! Boundary transfer for a series RC timer and a PWM-driven series RL load.
//! The timer belongs to the occurrence and survives replacement of its backend.
use crate::{Element, Error, Group, Model, groups};

#[derive(Clone, Copy, Debug)]
pub enum Load {
    Capacitor { farads: f64 },
    Inductor { henries: f64 },
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Fidelity {
    Detailed,
    Reduced,
}
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Boundary {
    pub writer: u64,
    pub revision: u64,
    pub time_ns: u64,
    pub storage: f64,
    pub deadline_ns: Option<u64>,
    pub delivered: u64,
}
enum Backend {
    Detailed(Group),
    Reduced(f64),
}
pub struct Occurrence {
    backend: Backend,
    boundary: Boundary,
    load: Load,
    ohms: f64,
    volts: f64,
    period: u64,
    on: u64,
}

impl Occurrence {
    /// A period of zero denotes DC; PWM starts high at time zero.
    pub fn new(
        writer: u64,
        revision: u64,
        ohms: f64,
        volts: f64,
        load: Load,
        period_ns: u64,
        on_ns: u64,
        deadline_ns: Option<u64>,
    ) -> Result<Self, Error> {
        if !(ohms.is_finite() && ohms > 0. && volts.is_finite())
            || on_ns > period_ns
            || deadline_ns == Some(0)
        {
            return Err(Error::InvalidModel);
        }
        let mut this = Self {
            backend: Backend::Reduced(0.),
            boundary: Boundary {
                writer,
                revision,
                time_ns: 0,
                storage: 0.,
                deadline_ns,
                delivered: 0,
            },
            load,
            ohms,
            volts,
            period: period_ns,
            on: on_ns,
        };
        this.backend = Backend::Detailed(this.network()?);
        Ok(this)
    }
    /// Install a persisted DC RC boundary at the master's absolute time. The across
    /// value initializes the actual M6 capacity. No synthetic timer edge is emitted.
    pub fn resume_dc_capacity(
        boundary: Boundary,
        resistance: f64,
        equilibrium: f64,
        capacity: f64,
    ) -> Result<Self, Error> {
        if !boundary.storage.is_finite()
            || !capacity.is_finite()
            || capacity <= 0.
            || !resistance.is_finite()
            || resistance <= 0.
            || !equilibrium.is_finite()
            || boundary
                .deadline_ns
                .is_some_and(|deadline| deadline <= boundary.time_ns)
        {
            return Err(Error::InvalidModel);
        }
        let mut resumed = Self {
            backend: Backend::Reduced(boundary.storage),
            boundary,
            ohms: resistance,
            volts: equilibrium,
            load: Load::Capacitor { farads: capacity },
            period: 0,
            on: 0,
        };
        resumed.backend = Backend::Detailed(resumed.network()?);
        Ok(resumed)
    }
    fn drive(&self, t: u64) -> f64 {
        if self.period == 0 || t % self.period < self.on {
            self.volts
        } else {
            0.
        }
    }
    fn network(&self) -> Result<Group, Error> {
        let stored = self.boundary.storage;
        let model = match self.load {
            Load::Capacitor { farads } => Model::Capacitor {
                farads,
                initial_volts: stored,
            },
            Load::Inductor { henries } => Model::Inductor {
                henries,
                initial_amps: stored,
            },
        };
        let elements = [
            Element {
                id: 1,
                a: 1,
                b: 0,
                model: Model::Voltage {
                    volts: self.drive(self.boundary.time_ns),
                },
            },
            Element {
                id: 2,
                a: 1,
                b: 2,
                model: Model::Resistor { ohms: self.ohms },
            },
            Element {
                id: 3,
                a: 2,
                b: 0,
                model,
            },
        ];
        let mut g = groups(
            self.boundary.writer,
            self.boundary.revision,
            &elements,
            &[0],
        )?
        .remove(0);
        g.state.time = self.boundary.time_ns;
        Ok(g)
    }
    pub fn boundary(&self) -> Boundary {
        self.boundary
    }
    pub fn fidelity(&self) -> Fidelity {
        match self.backend {
            Backend::Detailed(_) => Fidelity::Detailed,
            Backend::Reduced(_) => Fidelity::Reduced,
        }
    }
    fn tau(&self) -> f64 {
        match self.load {
            Load::Capacitor { farads } => self.ohms * farads,
            Load::Inductor { henries } => henries / self.ohms,
        }
    }
    /// Validate a captured source revision, writer and state before replacing
    /// the single active backend. On refusal the prior backend stays active.
    pub fn transfer(
        &mut self,
        captured: Boundary,
        to: Fidelity,
        budget_unknowns: usize,
    ) -> Result<(), Error> {
        if captured != self.boundary {
            return Err(Error::Stale);
        }
        if self.fidelity() == to {
            return Ok(());
        }
        let revision = self
            .boundary
            .revision
            .checked_add(1)
            .ok_or(Error::ResourceLimit)?;
        let replacement = match to {
            Fidelity::Detailed => {
                if budget_unknowns < 4 {
                    return Err(Error::ResourceLimit);
                }
                Backend::Detailed(self.network()?)
            }
            Fidelity::Reduced => {
                if self.period > 0
                    && self.on != 0
                    && self.on != self.period
                    && self.period as f64 * 1e-9 > self.tau() / 100.
                {
                    return Err(Error::IncompatibleState);
                }
                if budget_unknowns < 1 {
                    return Err(Error::ResourceLimit);
                }
                Backend::Reduced(captured.storage)
            }
        };
        self.backend = replacement;
        self.boundary.revision = revision;
        Ok(())
    }
    /// Returns accepted integration steps. Endpoints count once, including a
    /// deadline exactly coincident with a carrier edge or transfer.
    pub fn advance(&mut self, target: u64) -> Result<u64, Error> {
        if target < self.boundary.time_ns {
            return Err(Error::PastTime);
        }
        if target == self.boundary.time_ns {
            return Ok(0);
        }
        let mut t = self.boundary.time_ns;
        let tau = self.tau();
        let mut steps: u64 = 0;
        let value = match &mut self.backend {
            Backend::Reduced(v) => {
                let duty = if self.period == 0 {
                    1.
                } else {
                    self.on as f64 / self.period as f64
                };
                let eq = match self.load {
                    Load::Capacitor { .. } => self.volts * duty,
                    Load::Inductor { .. } => self.volts * duty / self.ohms,
                };
                let end = *v + (eq - *v) * (-((target - t) as f64) * 1e-9 / tau).exp_m1().neg();
                if !end.is_finite() {
                    return Err(Error::NonConverged);
                }
                *v = end;
                steps = 1;
                end
            }
            Backend::Detailed(g) => {
                let state = g.get_state();
                let run = (|| {
                    while t < target {
                        let switched = self.period != 0 && self.on != 0 && self.on != self.period;
                        let next = if switched {
                            let phase = t % self.period;
                            t.saturating_add(if phase < self.on {
                                self.on - phase
                            } else {
                                self.period - phase
                            })
                            .min(target)
                        } else {
                            target
                        };
                        let a = g.advance_to(next)?;
                        steps = steps.saturating_add(a.steps);
                        t = next;
                        if switched && (t % self.period == 0 || t % self.period == self.on) {
                            g.edit(
                                g.revision(),
                                1,
                                Model::Voltage {
                                    volts: if t % self.period == 0 { self.volts } else { 0. },
                                },
                            )?;
                        }
                    }
                    match self.load {
                        Load::Capacitor { .. } => g.volts(2),
                        Load::Inductor { .. } => g.amps(3),
                    }
                })();
                if run.is_err() {
                    g.set_state(&state)?
                }
                run?
            }
        };
        self.boundary.storage = value;
        self.boundary.time_ns = target;
        if self.boundary.deadline_ns.is_some_and(|d| d <= target) {
            self.boundary.deadline_ns = None;
            self.boundary.delivered += 1;
        }
        Ok(steps)
    }
}
use std::ops::Neg;
