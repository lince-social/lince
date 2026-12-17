//! Boundary transfer for a series RC timer and a PWM-driven series RL load.
//! The timer belongs to the occurrence and survives replacement of its backend.
//!
//! [`prepare`] and [`transfer`] generalize that to any group: the replacement is built
//! privately, the inputs due at the accepted kernel instant are settled in one deterministic
//! batch, the candidate is checked against the same boundary outputs and tolerances, ownership
//! moves exactly once and a late result is refused. A failure or cancellation leaves the last
//! valid owner in place; when it cannot, the group pauses. [`Switch`] records what was carried,
//! estimated, reinitialized or lost, and holds the reverse map a return needs.
use crate::{Element, ElementId, Error, Group, Model, Node, State, groups};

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

/// Which model owns a run: its identity, its revision and the digest of the checkpoint it was
/// built from. The digest is a [`State::fingerprint`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelRef {
    pub id: String,
    pub revision: u64,
    pub digest: u64,
}

/// What crossed the boundary with the switch.
#[derive(Clone, Debug, PartialEq)]
pub enum Carried {
    /// Elapsed simulated time, carried exactly: the replacement starts at this instant.
    Phase { ns: u64 },
    /// A capacitor voltage (V), carried exactly.
    Charge { element: ElementId, volts: f64 },
    /// An inductor current (A), carried exactly.
    Flux { element: ElementId, amps: f64 },
    /// Reconstructed by solving the replacement, not transferred.
    Estimated(String),
    /// Started from the replacement's own initial condition.
    Reinitialized(String),
}

/// A declared map back to a previous owner, with the checkpoint it was taken at.
#[derive(Clone, Debug, PartialEq)]
pub struct StateMap {
    pub name: String,
    pub at_ns: u64,
    pub digest: u64,
    pub checkpoint: State,
}

impl StateMap {
    /// Whether a checkpoint carrying `digest` must be refused: a model digest other than the
    /// one this map was taken from describes a different circuit.
    pub fn reject_stale(&self, digest: u64) -> bool {
        digest != self.digest
    }
}

/// How a return to the previous model is served.
#[allow(
    clippy::large_enum_variant,
    reason = "a mapped return carries the whole checkpoint by value, as the Record states"
)]
#[derive(Clone, Debug, PartialEq)]
pub enum Return {
    /// A validated reverse map at the checkpoint's own instant.
    Mapped(State),
    /// Replay the input history from a compatible checkpoint.
    Replay { from_ns: u64 },
    /// No map and no compatible checkpoint: the owner must restart explicitly.
    Restart { reason: String },
}

/// One accepted transfer of ownership and what it cost.
#[derive(Clone, Debug, PartialEq)]
pub struct Switch {
    pub at_ns: u64,
    pub from: ModelRef,
    pub to: ModelRef,
    pub carried: Vec<Carried>,
    pub lost: Vec<&'static str>,
    pub reason: String,
    /// Boxed so that an [`Outcome`] stays small whether or not a map was recorded.
    reverse: Option<Box<StateMap>>,
}

impl Switch {
    /// The validated reverse map, when the switch recorded one.
    pub fn reverse(&self) -> Option<&StateMap> {
        self.reverse.as_deref()
    }
    /// Whether a checkpoint carrying `digest` must be refused against the model that now owns
    /// the group.
    pub fn reject_stale(&self, digest: u64) -> bool {
        self.to.digest != digest
    }
    /// How a return at `at_ns` can be served. A reverse map is used only at the instant its
    /// checkpoint was taken: resuming an old capacitor voltage at a later time without
    /// accounting for the elapsed interval is the error this refusal prevents, so a different
    /// instant gets a replay from the checkpoint instead.
    pub fn back(&self, at_ns: u64) -> Return {
        match &self.reverse {
            Some(map) if map.at_ns == at_ns => Return::Mapped(map.checkpoint.clone()),
            Some(map) => Return::Replay { from_ns: map.at_ns },
            None => Return::Restart {
                reason: format!(
                    "no validated reverse map from {} back to {}",
                    self.to.id, self.from.id
                ),
            },
        }
    }
}

/// What a transfer attempt settled on.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Ownership moved once, at the accepted instant.
    Transferred(Switch),
    /// The last valid owner stays in place.
    KeptPrevious { reason: String },
    /// No valid owner could be left: the affected group stops at its instant.
    Paused { reason: String },
}

/// An input that falls due at or before the switch instant. `channel` orders inputs that fall
/// due at the same instant, so a simultaneous burst settles deterministically.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DueInput {
    pub at_ns: u64,
    pub channel: u64,
    pub element: ElementId,
    pub model: Model,
}

/// What a live switch asks for, captured before anything is built.
pub struct Request<'a> {
    /// The accepted kernel instant. The live group must already stand at it.
    pub at_ns: u64,
    /// The present owner; its `digest` fences a stale request.
    pub from: ModelRef,
    /// The replacement. Its `digest` is filled in from the privately built group.
    pub to: ModelRef,
    /// The replacement's elements, on the live group's reference.
    pub replacement: &'a [Element],
    /// Nodes whose across values both models must agree on.
    pub boundary: &'a [Node],
    /// Inputs due at or before `at_ns`.
    pub due: &'a [DueInput],
    /// Absolute agreement required at every boundary node, in volts.
    pub tolerance_v: f64,
    /// Why the switch was requested.
    pub reason: String,
}

/// A replacement built privately. It owns nothing of the running group until [`transfer`], and
/// dropping it — or [`Candidate::cancel`] — leaves the previous owner untouched.
pub struct Candidate {
    at_ns: u64,
    from: ModelRef,
    to: ModelRef,
    boundary: Vec<Node>,
    due: Vec<DueInput>,
    group: Group,
    carried: Vec<Carried>,
    lost: Vec<&'static str>,
    reason: String,
    map_name: String,
    peak_bytes: usize,
    tolerance_v: f64,
}

impl Candidate {
    /// The accepted instant this candidate was built for.
    pub fn at_ns(&self) -> u64 {
        self.at_ns
    }
    /// What the switch would carry, estimate or reinitialize.
    pub fn carried(&self) -> &[Carried] {
        &self.carried
    }
    /// What the switch would lose.
    pub fn lost(&self) -> &[&'static str] {
        &self.lost
    }
    /// Retained heap of both models while they are in memory together.
    pub fn peak_bytes(&self) -> usize {
        self.peak_bytes
    }
    /// Abandon the prepared switch. The previous owner keeps the group.
    pub fn cancel(self) -> Outcome {
        Outcome::KeptPrevious {
            reason: format!(
                "the switch to {} prepared at {} ns was cancelled",
                self.to.id, self.at_ns
            ),
        }
    }
}

/// Build the replacement privately at an accepted kernel instant, mapping only supported state.
///
/// The live group must already stand at `request.at_ns`, so every carried value is read at the
/// instant it is resumed at. A capacitor voltage and an inductor current carry exactly when the
/// replacement keeps the same element id; otherwise they are reported as reinitialized or lost.
pub fn prepare(live: &Group, request: Request<'_>) -> Result<Candidate, Error> {
    if request.at_ns < live.time_ns() {
        return Err(Error::PastTime);
    }
    if request.at_ns != live.time_ns() {
        return Err(Error::Unsupported(
            "prepare at the accepted kernel instant, once the live group has reached it",
        ));
    }
    if !(request.tolerance_v.is_finite() && request.tolerance_v >= 0.) {
        return Err(Error::InvalidModel);
    }
    if request.from.digest != live.fingerprint() {
        return Err(Error::Stale);
    }
    for &node in request.boundary {
        if !live.has_node(node) {
            return Err(Error::UnknownPort);
        }
    }
    let previous = live.elements();
    let mut carried = vec![Carried::Phase { ns: request.at_ns }];
    let mut lost = Vec::new();
    let mut parts = Vec::with_capacity(request.replacement.len());
    for element in request.replacement {
        let mut element = *element;
        let before = previous.iter().find(|p| p.id == element.id).copied();
        match (&mut element.model, before) {
            (Model::Capacitor { initial_volts, .. }, Some(p))
                if matches!(p.model, Model::Capacitor { .. }) =>
            {
                *initial_volts = live.volts(p.a)? - live.volts(p.b)?;
                carried.push(Carried::Charge {
                    element: p.id,
                    volts: *initial_volts,
                });
            }
            (Model::Inductor { initial_amps, .. }, Some(p))
                if matches!(p.model, Model::Inductor { .. }) =>
            {
                *initial_amps = live.amps(p.id)?;
                carried.push(Carried::Flux {
                    element: p.id,
                    amps: *initial_amps,
                });
            }
            (Model::Capacitor { .. } | Model::Inductor { .. }, _) => {
                carried.push(Carried::Reinitialized(format!(
                    "element {} starts from its own declared initial condition",
                    element.id
                )));
            }
            _ => {}
        }
        parts.push(element);
    }
    for p in &previous {
        if request.replacement.iter().any(|e| e.id == p.id) {
            continue;
        }
        match p.model {
            Model::Capacitor { .. } => lost.push(
                "a capacitor voltage of the previous model has no element in the replacement",
            ),
            Model::Inductor { .. } => lost.push(
                "an inductor current of the previous model has no element in the replacement",
            ),
            _ => lost.push("an element of the previous model is not in the replacement"),
        }
    }
    lost.sort_unstable();
    lost.dedup();
    for &node in request.boundary {
        carried.push(Carried::Estimated(format!(
            "node {node} is reconstructed by solving the replacement, not transferred"
        )));
    }
    let mut built = groups(
        live.state.authority,
        live.revision(),
        &parts,
        &[live.reference()],
    )?;
    if built.len() != 1 {
        return Err(Error::Unsupported(
            "the replacement is not one connected group on the live reference",
        ));
    }
    let mut group = built.remove(0);
    group.state.time = request.at_ns;
    let mut to = request.to;
    to.digest = group.fingerprint();
    Ok(Candidate {
        at_ns: request.at_ns,
        from: request.from,
        to,
        boundary: request.boundary.to_vec(),
        due: request.due.to_vec(),
        peak_bytes: live.retained_bytes() + group.retained_bytes(),
        group,
        carried,
        lost,
        reason: request.reason,
        map_name: String::from("network-solver/state-map/1"),
        tolerance_v: request.tolerance_v,
    })
}

/// Settle the due inputs, check the candidate and transfer ownership once.
///
/// An input due after the accepted instant is a late result and is refused. The due inputs
/// settle in `(instant, channel, element)` order as one atomic batch, so no probe observes half
/// of a simultaneous update. The candidate must agree with the previous owner at every declared
/// boundary node within the declared tolerance. On acceptance the previous group is dropped
/// with its pending step, its armed monitors and its timers; nothing of it can report later.
pub fn transfer(live: &mut Group, candidate: Candidate) -> Result<Outcome, Error> {
    if let Some(late) = candidate.due.iter().find(|i| i.at_ns > candidate.at_ns) {
        return Ok(Outcome::KeptPrevious {
            reason: format!(
                "an input due at {} ns is later than the {} ns switch",
                late.at_ns, candidate.at_ns
            ),
        });
    }
    if live.time_ns() != candidate.at_ns {
        return Ok(Outcome::Paused {
            reason: format!(
                "the group stands at {} ns, not at the accepted {} ns",
                live.time_ns(),
                candidate.at_ns
            ),
        });
    }
    let mut due = candidate.due.clone();
    due.sort_by_key(|i| (i.at_ns, i.channel, i.element));
    let changes: Vec<(ElementId, Model)> = due.iter().map(|i| (i.element, i.model)).collect();
    if !changes.is_empty()
        && let Err(e) = live.edit_batch(live.revision(), &changes)
    {
        return Ok(Outcome::KeptPrevious {
            reason: format!("a due input was refused ({e:?}); the previous owner keeps the group"),
        });
    }
    for &node in &candidate.boundary {
        let (held, offered) = (live.volts(node)?, candidate.group.volts(node)?);
        if (held - offered).abs() > candidate.tolerance_v {
            return Ok(Outcome::KeptPrevious {
                reason: format!(
                    "node {node}: {held} V against {offered} V exceeds the {} V boundary tolerance",
                    candidate.tolerance_v
                ),
            });
        }
    }
    let reverse = Box::new(StateMap {
        name: candidate.map_name,
        at_ns: candidate.at_ns,
        digest: live.fingerprint(),
        checkpoint: live.get_state(),
    });
    *live = candidate.group;
    Ok(Outcome::Transferred(Switch {
        at_ns: candidate.at_ns,
        from: candidate.from,
        to: candidate.to,
        carried: candidate.carried,
        lost: candidate.lost,
        reason: candidate.reason,
        reverse: Some(reverse),
    }))
}
