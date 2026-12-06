# Stage 126 — handoff note (agent, 2026-12-05)

Notes beside `126-run-a-rigid-body-with-a-joint.lingua`, which agents do not edit. Branch
`stage-126`, cut from `stage-034` with `origin/main` merged (stage 125's evidence pack and stage
030 are on main; 071, 032 and 044a were already). **Nothing here was compiled or run by the
agent**; the stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| A bounded rigid world with joints (D18.1) | `crates/dynamics/src/jointed.rs`: `Fixture`, `BodyDef`, `HingeDef`, `Rig` | On this crate's Rapier engine (`rapier3d-f64`, or `rapier3d` under the `f32` feature, as `engine.rs` selects it), at a fixed step. Bodies have an explicit `Mode` (dynamic, kinematic, fixed), a `Mass` (kilograms, principal inertia, and its provenance as text), `Contact` parameters (friction, restitution) and a box shape; each names the source it came from. Revolute joints (Rapier impulse joints) with an axis, anchors in both bodies and optional limits, contacts between the jointed bodies off. `check` refuses non-finite, non-positive or dangling values and more than 4,096 bodies. |
| Run, pause, step, reset (18.T01) | `Rig::run`, `pause`, `resume`, `step`, `reset`, `impulse` | `run` steps only while running; `step` takes one step paused or not; `reset` rebuilds the world from the fixture: tick zero, paused, the initial state exactly. |
| Replay (D18.3) | `Rig::hash` | FNV-1a over the tick and every body's position, rotation and velocities. The same fixture and commands from a reset give the same hash on one machine and build (Rapier's enhanced determinism is off: no cross-machine claim). |
| Budgets (D18.4, D18.8) | `step_cost`, `hinged_arms(count, …)` | The fixture (one hinged arm: 2 bodies, 1 joint) and ten times it (20 bodies, 10 joints); mean step time measured on the machine that runs it. |
| The reference | `pivot_inertia` | The fixture load (1 N·s across the arm at its tip, gravity along the hinge) turns the arm at the impulse's moment about the hinge over the arm's inertia about it, at a constant rate until the limit. |
| From the store and the evidence | `crates/interface/src/driver/rigid.rs` | The world is built from stage 034's arm mechanism on the bench's own store: the joint's limits are the stored "Shoulder" relation's, the bodies' sources are the Base and Arm placements, the arm's mass and inertia come from its steel's density resolved by stage 125's `Pack::resolve` (an embedded offline pack, 7850 kg/m³, with its source, id and revision as the provenance). "Keep the pose" writes the simulated turn back as the shoulder's coordinate, its writer the simulation (stage 034's `Writer::Dynamics`). |
| Laboratory showcase | `driver/rigid.rs` | The Castle "Jointed body" (store kind `workspace.rigid`; a button on the Laboratory panel's assembly row), over stage 034's bench Castle, its store in `<data>/workspace-rigid/<item id>`. Rows: the bodies with mode, source, mass and provenance; the joint; tick, state, turn and reference; the replay hashes or step costs; the store. Buttons "Apply the load", "Run" (60 steps), "Pause", "Step", "Reset", "Replay twice", "Measure step cost", "Keep the pose". |
| Driver case | `crates/interface/cases/workspace-126-jointed-body.case`, in `BUNDLED`, tag `workspace` | Pictures `workspace-126-fixture`, `-at-limit`, `-replayed`. |

No codec numbers used.

## Completion checks and what covers them

| Check | Covered by |
| --- | --- |
| 1. Apply the fixture load; compare motion and limit behaviour with the reference | `jointed::tests::the_load_turns_the_arm_at_the_reference_rate_and_the_limit_stops_it` (the turn after half a second within 3 % of the reference; the highest turn within 0.08 rad of the 90° limit and the arm resting near it); `rigid::tests::the_jointed_body_runs_resets_and_replays`; case |
| 1. Inspect source identity; recover the initial state after reset | the same tests (`Rig::source`, the bodies line naming the Base and Arm placements; state and hash after reset equal the initial ones); case |
| 2. Reset and run twice: the same state hash | `jointed::tests::two_runs_from_a_reset_hash_alike`; Castle test; case |
| 2. The step cost at the fixture's size and at ten times its bodies | `two_runs_from_a_reset_hash_alike` (both measured); Castle "Measure step cost" (2 and 20 bodies, µs a step); case. Values are not asserted: they depend on the machine. |

Also `jointed::tests::pause_step_and_modes` (run while paused takes no step, a single step does; a
kinematic arm ignores the load; bad limits and a zero mass are refused).

## Replay

```sh
cargo test --locked -p lince-dynamics jointed
cargo test --locked -p lince-interface driver::rigid
lince-interface drive crates/interface/cases/workspace-126-jointed-body.case
```

Observed: not run; the step costs are to be read from the case's run on the reference machine.

## Remaining limits

- The world runs inside the Castle's bench, not on the physics thread (`thread.rs`) nor as a
  domain of the time and event kernel (044a's `DynamicsDomain` drives `World`, not `Rig`); M5
  integration, islands across the admitted pool and a sleeping world's zero cost (D18.4, D18.8) are
  later work. Bodies cannot sleep in the rig, which keeps replays simple.
- Revolute joints only (no prismatic, fixed, motors); boxes only; the contact parameters are set
  and shown but the fixture makes no contact (the jointed bodies' contacts are off).
- The world always starts the arm at a zero turn: a coordinate kept in the store is not read back
  as the next run's start.
- The reference is the impulse response about a hinge with gravity along it; joint compliance and
  the limit's softness are tolerated within 3 % and 0.08 rad, not modelled.
- Render, canonical and solver transforms: the rig's transforms stay in the rig; nothing is drawn
  in a spatial view yet.

## Least sure to compile

- `crates/dynamics/src/jointed.rs`: Rapier 0.36's API as read from its source (`PhysicsWorld`
  with struct update, `RevoluteJointBuilder::limits([Real; 2])`, `apply_impulse_at_point`,
  `MassProperties::new(Vector, Real, AngVector)`, glam's `Vector::ZERO` and quaternion fields);
  `Rig: Send` (held by the Castle's job).
- `crates/interface/src/driver/rigid.rs`: the `?` conversions from stage 125's `Result<_, String>`.
