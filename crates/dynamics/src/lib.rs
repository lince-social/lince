//! The physics thread of the interface core (`02f` Part 12, `04c` C10 and C13, `05g` §1–6,
//! `05z`).
//!
//! - [`world`]: one workspace's physics at a fixed 1/120 s — held bodies, sleep, Areas, the graph
//!   layout, batches settled "after physics steps", triggers; deterministic for a given
//!   `(tick, command)` log.
//! - [`engine`]: the engine under a world — [`plane`], the planar engine, for flat workspaces of
//!   unturned cards; rapier3d-f64 for spatial worlds and turned cards. Same contract either way.
//! - [`thread`]: the thread that owns the worlds, on `lince-wire`'s rings; one snapshot of every
//!   changed body per tick; parked when every world is at rest.
//! - [`areas`], [`graph`], [`geom`]: the laws of Areas and of the relation view's layout.
//! - [`statics`]: static colliders of spatial worlds from World's model (rooms, models, terrain).
//! - [`triggers`]: Record triggers as a pure decision.
//! - [`stepping`]: a world on the time and event kernel's stepping interface (M5), beside the
//!   thread.
//! - [`articulation`]: physical joints driving an authored rig: a mapped planar chain with mass,
//!   limits, motors and floor contact, one controller at a time (stage 142).
//! - [`jointed`]: a bounded rigid world with body modes, mass provenance, contact parameters and
//!   revolute joints with limits; run, pause, step and reset at a fixed step (stage 126). Its
//!   [`jointed::study`] is a motion study of an edited assembly: occurrences to bodies, mates to
//!   constraints, mass properties moved into one reference frame once, checkpoints keyed to the
//!   assembly, solver and inputs, and the reactions, power and losses 17 and 07 take
//!   (Ailuros 08).
//! - [`controller`]: the clocked control update over samples and limits, with its request
//!   expiry, its local stop and its watchdog enforced here and not by an open Workspace
//!   (Ailuros 18). It commands nothing real: every command it computes is simulated only, and no
//!   device adapter is reachable from this crate.
//! - [`inverse_dynamics`]: joint loads from a measured motion: planar Newton–Euler inverse
//!   dynamics of a two-segment arm against its closed-form Lagrangian (stage 179).
//! - [`garment`]: an attached garment: a warp–weft panel hung from a mapped chain's links, on an
//!   interactive XPBD tier and a validated implicit tier against one closed-form drape (stage 177).
//! - [`support`]: support beneath resting bodies: collision proxies replaced at a step boundary
//!   by source revision, sleepers kept asleep when their support moved less than the contact
//!   tolerance (stage 032).
//!
//! Decisions taken where the design leaves a gap or where this crate departs from it:
//! `DECISIONS.md`.

pub mod aggregate;
pub mod areas;
pub mod articulation;
pub mod controller;
pub mod engine;
pub mod garment;
pub mod geom;
pub mod graph;
pub mod inverse_dynamics;
pub mod jointed;
pub mod material_transition;
pub mod plane;
pub mod prelayout;
pub mod shared_view;
pub mod statics;
pub mod stepping;
pub mod support;
pub mod thread;
pub mod triggers;
pub mod world;

/// The dynamics vocabulary of `lince-wire`, for convenience.
pub use lince_wire::{
    AreaChange, AreaId, AreaRules, AreaSpec, Axis, BatchId, BodyChange, BodyKind, BodySpec, Change,
    Conflict, DT, Decimal, DynCmd, DynContentEvent, DynEvent, Edge, Force, ForceKind, ForceLaw,
    GraphLayout, GroupId, Immunity, Influence, InfluenceLine, PauseReason, Pose, PoseSnapshot,
    QuantityOp, Reach, RecordKey, RecordSet, Row, Rule, Shape, Sort, TICK_HZ, TICK_NS, Vel,
    WorldId, WorldSettings, body_flags,
};
pub use statics::{StaticId, StaticShape};
pub use stepping::DynamicsDomain;
pub use support::{SUPPORT_TOLERANCE, SupportReport, SupportState};
pub use thread::{Config, Links, LocalEnds, Report, WorldLog, local_links, replay, spawn};
#[cfg(feature = "measure")]
pub use world::StepStats;
pub use world::{BatchReport, Outbox, Restart, Tuning, World, WorldCmd};

#[cfg(feature = "f32")]
pub use rapier3d as rapier;
/// The physics engine, for tools that inspect it.
#[cfg(not(feature = "f32"))]
pub use rapier3d_f64 as rapier;
