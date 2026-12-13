//! Run a service-backed controller or a user-entered force through the same
//! solver, membership, authority limits and diagnostics used for learning.
use super::{
    Command, Comparison, Controller, Decision, Feature, Mode, Problem, Simulation, World,
    run_episode,
};
use crate::geist::control::{Policy, store::Installed};

pub(super) trait Driver {
    fn decide(
        &mut self,
        sim: &mut Simulation,
        now: u64,
        stop: &dyn Fn() -> bool,
    ) -> Result<Decision, String>;
    fn seen(&self) -> &[f64];
    fn said(&self) -> &[f64];
    fn withdraw(&mut self, sim: &mut Simulation) -> Result<(), String>;
}

impl Driver for Controller {
    fn decide(
        &mut self,
        sim: &mut Simulation,
        now: u64,
        _: &dyn Fn() -> bool,
    ) -> Result<Decision, String> {
        self.tick(sim, now)
    }
    fn seen(&self) -> &[f64] {
        self.input()
    }
    fn said(&self) -> &[f64] {
        self.output()
    }
    fn withdraw(&mut self, sim: &mut Simulation) -> Result<(), String> {
        self.release(sim)
    }
}
impl Driver for Policy {
    fn decide(
        &mut self,
        sim: &mut Simulation,
        now: u64,
        stop: &dyn Fn() -> bool,
    ) -> Result<Decision, String> {
        self.tick(sim, now, stop)
    }
    fn seen(&self) -> &[f64] {
        self.input()
    }
    fn said(&self) -> &[f64] {
        match self {
            Self::Local(c) => c.output(),
            // Service responses can be Pass or Release, with no numeric
            // output. Their applied actions are always recorded separately.
            Self::Service(..) => &[],
        }
    }
    fn withdraw(&mut self, sim: &mut Simulation) -> Result<(), String> {
        self.release(sim)
    }
}

pub fn installed(
    p: &Problem,
    d: &Installed,
    path: &str,
    stop: impl Fn() -> bool,
) -> Result<Comparison, String> {
    p.charge(2)?;
    if d.binding() != &p.binding {
        return Err("The installed controller mapping changed".into());
    }
    let mut sim = Simulation::new(p, None)?;
    let mut policy = d.controller(&sim, Mode::Live, path)?;
    if let Policy::Local(c) = &policy {
        c.reserve_decisions(u64::from(p.goal.horizon))?;
    }
    run_episode(
        p,
        &mut sim,
        &mut policy,
        true,
        |_, _, _| Ok(()),
        |_, _| {},
        stop,
    )
}

struct Constant<'a> {
    commands: &'a [Command],
    held: Vec<Command>,
}

impl Driver for Constant<'_> {
    fn decide(
        &mut self,
        sim: &mut Simulation,
        now: u64,
        _: &dyn Fn() -> bool,
    ) -> Result<Decision, String> {
        sim.apply(if now == 0 { self.commands } else { &self.held })?;
        Ok(Decision::Applied)
    }
    fn seen(&self) -> &[f64] {
        &[]
    }
    fn said(&self) -> &[f64] {
        &[]
    }
    fn withdraw(&mut self, sim: &mut Simulation) -> Result<(), String> {
        sim.release()
    }
}

/// Reassert the continuous drive at each decision, and apply any impulses
/// once only at the start. Units and ports are those of the motion snapshot.
pub fn constant(
    p: &Problem,
    commands: &[Command],
    stop: impl Fn() -> bool,
) -> Result<Comparison, String> {
    let World::Physical(plant) = &p.world else {
        return Err("Select a physical world".into());
    };
    p.charge(2)?;
    let mut sim = Simulation::new(p, None)?;
    let impulses = plant.drives()..2 * plant.drives();
    let mut manual = Constant {
        commands,
        held: commands
            .iter()
            .copied()
            .filter(|c| !impulses.contains(&c.port))
            .collect(),
    };
    run_episode(
        p,
        &mut sim,
        &mut manual,
        true,
        |_, _, _| Ok(()),
        |_, _| {},
        stop,
    )
}
