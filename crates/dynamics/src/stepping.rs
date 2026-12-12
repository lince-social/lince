//! A Dynamics world on the stepping interface of the time and event kernel (Workspace M5.R6,
//! EVT.T04), beside the physics thread ([`crate::thread`]), which keeps its own 120 Hz loop and
//! parks when every world rests.
//!
//! - **Clock.** The fixed 1/120 s step: step `k` ends at exactly `k × TICK_NS` of the domain's
//!   time ([`lince_wire::stepping::DYNAMICS`]). The world steps only while it moves or a command
//!   waits, as on the thread: at rest it is not due ([`Stepping::next_due`] is `None`), and its
//!   time moves on without steps.
//! - **Commands.** [`DynamicsDomain::push`] queues a command; it is applied at the next step
//!   boundary, before the step, and logged with the world's tick (the thread's order).
//! - **State** (M5.R7, M5.R8). A world is a function of its settings and its `(tick, command)`
//!   log (Y2), so its snapshot is that log with the commands still queued, and setting it replays
//!   the log ([`crate::thread::replay`]). A native capture of the engine's state, to restore
//!   without replaying, is left to a later stage.
//! - **Ports.** Input `wake` (a truth value; true wakes every body), output `awake bodies`
//!   (a whole number), which follows the step and so feeds nothing through at the same time.
//!   Events the world sends the Stage and Content are not carried here; batches belong to the
//!   thread.

use lince_wire::stepping::{
    Advanced, Clock, DYNAMICS, Port, PortId, Snapshot, StateHasher, StepError, Stepping, Time, Ty,
    Value,
};
use lince_wire::{Pose, Row, TICK_NS, Vel, WorldId, WorldSettings};

use crate::thread::{WorldLog, replay};
use crate::world::{Outbox, World, WorldCmd};

/// The input that wakes every body when it turns true.
pub const WAKE: PortId = 0;
/// The output that counts the bodies awake.
pub const AWAKE: PortId = 1;

/// A world advanced by the kernel's master.
#[derive(Debug)]
pub struct DynamicsDomain {
    name: String,
    id: WorldId,
    settings: WorldSettings,
    world: World,
    log: Vec<(u64, WorldCmd)>,
    pending: Vec<WorldCmd>,
    now: Time,
    awake: i64,
    crossings: u64,
    max_steps: u32,
    ports: Vec<Port>,
    out: Outbox,
    changed: Vec<(Row, Pose, Vel)>,
}

/// A domain's state, inside a [`Snapshot`].
#[derive(Clone, Debug)]
struct Saved {
    id: WorldId,
    log: Vec<(u64, WorldCmd)>,
    pending: Vec<WorldCmd>,
    tick: u64,
    now: Time,
    awake: i64,
    crossings: u64,
}

impl DynamicsDomain {
    /// A new, empty world `id` with `settings`, at time 0.
    pub fn new(name: &str, id: WorldId, settings: WorldSettings) -> DynamicsDomain {
        DynamicsDomain {
            name: name.to_string(),
            id,
            world: World::new(id, settings.clone()),
            settings,
            log: Vec::new(),
            pending: Vec::new(),
            now: 0,
            awake: 0,
            crossings: 0,
            max_steps: u32::MAX,
            ports: vec![
                Port::input("wake", Ty::Bool),
                Port::output("awake bodies", Ty::Int),
            ],
            out: Outbox::default(),
            changed: Vec::new(),
        }
    }

    /// Queues `cmd` for the next step boundary.
    pub fn push(&mut self, cmd: WorldCmd) {
        self.pending.push(cmd);
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    /// Committed Area boundary changes observed on the live Stage outbox.
    pub fn crossings(&self) -> u64 {
        self.crossings
    }

    /// At most `steps` steps per advance; the rest at the next one (the domain falls behind
    /// rather than holding its master).
    pub fn set_max_steps(&mut self, steps: u32) {
        self.max_steps = steps.max(1);
    }

    fn resting(&self) -> bool {
        self.pending.is_empty() && self.world.at_rest()
    }

    /// The end of the next step.
    fn next_step(&self) -> Time {
        DYNAMICS.next_after(self.now).unwrap_or(self.now)
    }

    /// The queued commands at this tick, then one step (or, with physics off, the commands'
    /// effects without a step, as the thread does).
    fn step_once(&mut self) {
        let tick = self.world.tick();
        for cmd in self.pending.drain(..) {
            self.log.push((tick, cmd.clone()));
            self.world.apply(cmd, &mut self.out);
        }
        if self.world.settings().physics {
            self.world.step(&mut self.out);
        } else {
            self.world.settle_commands();
        }
        for event in &self.out.stage {
            if matches!(event,crate::DynEvent::Area(change) if !change.held) {
                self.crossings = self.crossings.saturating_add(1);
            }
        }
        self.out.clear();
        self.changed.clear();
        self.world.drain_changed(&mut self.changed);
        self.awake = self.world.awake_rows().len() as i64;
    }
}

impl Stepping for DynamicsDomain {
    fn name(&self) -> &str {
        &self.name
    }

    fn clock(&self) -> Clock {
        Clock::fixed(TICK_NS)
    }

    fn ports(&self) -> &[Port] {
        &self.ports
    }

    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        Vec::new()
    }

    fn now(&self) -> Time {
        self.now
    }

    fn next_due(&self) -> Option<Time> {
        if self.resting() {
            None
        } else {
            Some(self.next_step())
        }
    }

    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        match port {
            WAKE => match value {
                Value::Bool(on) => {
                    if on {
                        self.push(WorldCmd::Wake);
                    }
                    Ok(())
                }
                _ => Err(StepError::WrongType {
                    port,
                    expected: Ty::Bool,
                }),
            },
            AWAKE => Err(StepError::NotAnInput(port)),
            _ => Err(StepError::NoSuchPort(port)),
        }
    }

    fn output(&self, port: PortId) -> Option<Value> {
        (port == AWAKE).then_some(Value::Int(self.awake))
    }

    fn advance_to(&mut self, t: Time) -> Advanced {
        let mut work = 0u32;
        while !self.resting() && work < self.max_steps {
            let s = self.next_step();
            if s > t {
                break;
            }
            self.step_once();
            self.now = s;
            work += 1;
        }
        let behind = !self.resting() && work >= self.max_steps && self.next_step() <= t;
        if !behind {
            self.now = self.now.max(t);
        }
        Advanced {
            reached: self.now,
            work,
        }
    }

    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now,
            hash: self.state_hash(),
            state: Box::new(Saved {
                id: self.id,
                log: self.log.clone(),
                pending: self.pending.clone(),
                tick: self.world.tick(),
                now: self.now,
                awake: self.awake,
                crossings: self.crossings,
            }),
        }
    }

    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let saved = snapshot
            .state
            .downcast_ref::<Saved>()
            .ok_or(StepError::ForeignSnapshot)?;
        if saved.id != self.id {
            return Err(StepError::ForeignSnapshot);
        }
        self.world = replay(&WorldLog {
            world: self.id,
            settings: self.settings.clone(),
            log: saved.log.clone(),
            final_tick: saved.tick,
        });
        self.changed.clear();
        self.world.drain_changed(&mut self.changed);
        self.log = saved.log.clone();
        self.pending = saved.pending.clone();
        self.now = saved.now;
        self.awake = saved.awake;
        self.crossings = saved.crossings;
        Ok(())
    }

    fn state_hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.u64(self.now);
        h.u64(self.world.tick());
        h.u64(self.pending.len() as u64);
        for command in &self.pending {
            match command {
                WorldCmd::ReviseMaterial { row, revision } => {
                    h.bytes(b"request-material");
                    h.u32(*row);
                    h.u64(*revision);
                }
                WorldCmd::AdoptMaterial {
                    row,
                    revision,
                    mass,
                    policy,
                } => {
                    h.bytes(b"adopt-material");
                    h.u32(*row);
                    h.u64(*revision);
                    h.f64(*mass);
                    h.bytes(&[*policy as u8]);
                }
                _ => {}
            }
        }
        h.i64(self.awake);
        let mut poses = Vec::new();
        self.world.all_poses(&mut poses);
        for (row, pose, vel) in poses {
            h.u32(row);
            if let Some((material, mass)) = self.world.material_state(row)
                && material.requested != 0
            {
                h.bytes(b"material/1");
                h.u64(material.requested);
                h.u64(material.active);
                h.u64(material.epoch);
                h.bytes(&[material.decision as u8]);
                h.f64(mass);
            }
            for p in pose.pos {
                h.f64(p);
            }
            for r in pose.rot {
                h.f32(r);
            }
            h.f32(pose.scale);
            for v in vel.lin.iter().chain(vel.ang.iter()) {
                h.f32(*v);
            }
        }
        h.finish()
    }
}
