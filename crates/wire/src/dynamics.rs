//! Stage ↔ Dynamics: poses with velocities, commands, Area events (design: `04c` C10 "Dynamics
//! sampling", C13; `02f` §12; `05a` §2).

use crate::time::Ns;

/// Row of the placement table; also the placement's root slot (C2.4).
pub type Row = u32;

/// An Area of Influence.
pub type AreaId = u32;

/// The fixed step of the simulation: 1/120 s.
pub const TICK_NS: u64 = 8_333_333;

/// Resolved pose: position of the box centre in world units, orientation, uniform scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub pos: [f64; 3],
    /// Unit quaternion x, y, z, w.
    pub rot: [f32; 4],
    pub scale: f32,
}

impl Pose {
    pub const IDENTITY_ROT: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

    /// A pose lying flat on the canvas plane, unscaled.
    pub fn flat(x: f64, y: f64) -> Pose {
        Pose { pos: [x, y, 0.0], rot: Self::IDENTITY_ROT, scale: 1.0 }
    }

    #[inline]
    pub fn is_rotated(&self) -> bool {
        self.rot != Self::IDENTITY_ROT
    }
}

/// Linear and angular velocity of a body: units per second and radians per second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vel {
    pub lin: [f32; 3],
    pub ang: [f32; 3],
}

/// Poses and velocities of the awake bodies at one tick. Handed over whole through a ring of
/// pooled buffers; the Stage returns them through the return ring.
#[derive(Clone, Debug, Default)]
pub struct PoseSnapshot {
    pub tick: u64,
    /// Simulation time of the tick on `CLOCK_MONOTONIC`.
    pub t_ns: Ns,
    /// Awake bodies only, in a stable order (the same index for a body while the set is
    /// unchanged).
    pub poses: Vec<(Row, Pose, Vel)>,
    /// Every body sleeps: the last snapshot before the thread parks.
    pub settled: bool,
}

/// Stage → Dynamics.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum DynCmd {
    /// Start stepping.
    Wake,
    /// Come to rest: publish a final snapshot with `settled` and park.
    Settle,
    Stop,
    /// A card is held by the pointer: its kinematic target. Sent at most once per composed frame
    /// (the newest target wins).
    Hold { row: Row, target: Pose },
    /// The held card was released.
    Release { row: Row },
}

/// Dynamics → Stage.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DynEvent {
    /// The world left rest: snapshots are published again.
    Awake,
    /// A placement left and entered Areas in one step: one change (R40–R43).
    Area(AreaChange),
}

/// One placement's crossing of Area boundaries.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AreaChange {
    pub tick: u64,
    pub row: Row,
    pub left: Box<[AreaId]>,
    pub entered: Box<[AreaId]>,
    /// The card is held: the change is only previewed until the release.
    pub held: bool,
}
