# Stage 023 — handoff note (agent, 2026-12-05)

Notes beside `023-move-through-a-room-in-orbit-fly-or-walk.lingua`, which agents do not edit.
**Not compiled, not run** (the swarm's rule; CI compiles and tests). The stage is not passed.
Branch `stage-023`, cut from `stage-022`, with `main` merged.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Controllers | `crates/stage/src/stage/spatial/navigate.rs` | `Navigator`: **Orbit** (a rigid turn about the selected subject: heading and elevation from a look drag, the turn keys, left/right and up/down; the wheel and forward/back change the distance by the flat zoom's step), **Fly** (the live controller's `camera::step`, `dolly`, `clear_start` and sphere slide, at the room's speed and look rate; with the defaults the live motion exactly), **Walk** (stage 032a's capsule on the room's distance-field support through `field::query::walk` and `drop_figure`; eye height and pitch from the room's `Horizon`). `Room` declares its colliders, an optional `Support`, a `Horizon` and `InputSettings` (each bounded). `switch` keeps pose and subject (Walk moves the camera to the eye over its feet); Walk refuses with a `Refusal` (no subject for Orbit, no support, no floor under the camera, a wall too close) and keeps the mode; a support that goes while walking pauses the walk with `SUPPORT_MISSING`; `set_focus(false)` holds everything (`FOCUS_LOST`); `back` returns to the viewpoint the last switch left, exactly. The walker holds no physics. |
| Fixture | `navigate/room.rs` | Two rooms on one floor (8 × 12 m, walls 2.6 m) joined by a 1.2 × 2.2 m doorway, an item in the first; one box list gives the colliders (units) and the support field (10 cm samples, swaps dropped). |
| Dynamics counters | `crates/dynamics/src/world.rs`, `engine.rs` | `World::active_bodies`, `World::active_islands` (rapier's persistent islands with an awake member, lone sleepers excluded; `None` on the planar engine). |
| Live camera | `camera.rs` | Only the visibility of constants changed; the live controller and its feel are untouched. |
| Showoff | `crates/interface/src/orbit_fly_walk.rs`, `crates/component-hosts/src/lib.rs` (`OrbitFlyWalkPage`), `crates/workspace/src/edit.rs`, `crates/interface/src/window.rs`, `lib.rs` | The "Orbit, Fly and Walk" section of the edit panel's Workspaces tab, collapsed by default: "Open the doorway room", "Orbit the item", "Fly to the doorway", "Walk through the doorway", "Switch back to Orbit", "Return to the previous viewpoint", "Lose focus while walking", "Remove the walking support", "Restore the walking support"; lines "Navigation readout" (mode, subject, camera, feet), "Dynamics census", "Navigation status". Beside the room a Dynamics world (the room's boxes as statics, three cards asleep by the doorway) steps at 120 Hz under each 60 Hz frame. Steps run in a thread on simulated frames. |
| Driver case | `crates/interface/cases/workspace-023-orbit-fly-walk.case`, `BUNDLED`, tag `workspace` | The section's steps in order, with the status, readout and census expected after each. |

## Completion checks

| Check | Covered by |
| --- | --- |
| 1. Orbit an item, fly to a doorway, walk through it and switch back; absent support, focus loss, return to the previous viewpoint | `crates/stage/tests/navigate_null.rs`: `orbit_an_item_fly_to_the_doorway_walk_through_it_and_switch_back` (0.6 rad round the item at the same distance, still looking at it; flight to the doorway; Walk on the floor, through the doorway under the lintel into the second room without a stop; Orbit again with the item; `back` to the walk), `walk_refuses_without_support_or_floor_and_pauses_when_support_goes` (no subject, no support, no floor, a wall; support removed mid-walk; the dividing wall stops a walk), `focus_loss_holds_the_pose_and_back_returns_to_the_previous_viewpoint`, `the_rooms_input_settings_are_bounded_and_used`; `orbit_fly_walk::tests::the_sequence_orbits_flies_walks_switches_back_and_handles_focus_and_support`; the driver case |
| 2. While walking, the count of active Dynamics bodies and solver islands does not change | `orbit_fly_walk::tests::walking_changes_no_active_dynamics_body_or_solver_island`: a Dynamics world with a card held on a circle (awake) and a pile asleep by the doorway, stepped beside a twin nobody walks in; over the whole route (in front of the doorway, through it, into the second room) the counts equal the twin's and the start's on every frame and the pile stays asleep. Counters: `crates/dynamics/tests/spatial.rs` `active_bodies_and_islands_are_counted_and_fall_to_zero_at_rest`. The case's census line says "unchanged" after the walk |

## Replay

```bash
cargo test -p lince-stage --test navigate_null
cargo test -p lince-dynamics --test spatial active_bodies
cargo test -p lince-interface orbit_fly_walk
cargo xtask workspace showcase <new-directory>   # runs the workspace cases, this one included
```

In the program: Laboratory → **Showoff workspace** → Edit → **Workspaces** → **Orbit, Fly and
Walk**, then the buttons in the order above.

## Limits

- **Not compiled, not run, not measured** (support queries per frame and input/frame samples are
  not recorded).
- The `Navigator` is not wired into the Stage's spatial views: the live desktop camera keeps its
  Fly and follow exactly as before. Wiring means a mode per spatial view and a room declaration
  per world.
- The room's support field is unturned (its axes are the world's); Walk does not slide along
  walls (a blocked step stops); streamed support replacement is only removal and restoration.
- No avatar, third-person view or camera obstruction (stages 035, 080).

## The mount on the unified placement record (stages 005d, 006, 007, 012, 016, 017 merged)

This branch carries stage 022, so merging `main` and `stage-codec-placement` put 022's mounts on
the one placement record (the registry at the top of `crates/journal/src/model/codec.rs`):

- `Placement` has `behaviors`, `unit` and `mount`; `delegation.rs`'s copy places no mount.
- Codec: **flag bit 2 `WITH_MOUNT`** in `KNOWN_FIELDS` and `placement_fields`, put and read after
  the unit; `mount: None` in `placement_v2`. A mounted placement is placed and removed with ops
  40 and 41. Op tags 23/24 and this branch's earlier 37/38 (and their four-tag helper) are gone
  and stay retired; **op 22** (`DocOp::Mount`) and **Field tag 16** (`Field::Mount`) stay. The
  registry marks op 22, bit 2 and field 16 as taken. Tests: `placement_records_read_back` over
  every combination of the three fields (1..8), a mounted-only placement as 40/41;
  `mounts_read_back` (op 22, field 16, the mount's own codec, a free Sand still on op 10).
- Fields (`crates/scene/src/doc/field.rs`): placing a mounted placement writes `Mount(slot)` and
  reads its attached support's `Placed`; `DocOp::Mount` writes `Mount(slot)` and reads
  `Placed(slot)`, `Mount(slot)` and the new support's `Placed`.
- Leaf columns (`tree.rs`): a `mounting` flag in the optional list, **column 13** written after 12
  and read by `get_leaf`; marked "written, read" in the table.
- Frames (`nest.rs`): `Document::frame` follows an attached mount through its support and reads
  the local pose in the support's unit (stage 007), a free placement in its parent's unit.
- `journal/src/model/tests.rs`: the merged version with 022's store test appended.
- Docs of `scene_doc.rs` and `workspace/src/scene.rs` name every section; every Session reset
  carries every kept section, every Showcase literal names every folder.

## Least sure to compile or pass

- `crates/interface/src/orbit_fly_walk.rs`: `Exhibit` must be `Send` (it holds a
  `lince_dynamics::World` and is shared with the step's thread); the held card's `Hold` keeping
  the counts steady in the twin test; the pile staying asleep for 2,400 settle ticks.
- `navigate.rs`: `self.admit(.., &self.camera)` then `self.refuse` in `switch`/`back`.
- Test tolerances reasoned by hand: orbit distance 0.05 units, the doorway path within ±0.35 m,
  the `AT_WALL` refusal, the dividing wall stopping a walk before 0.65 m.
- `Engine::active_islands` on rapier's `persistent_island_of`.
- The case: whether the open section's last controls are on the 1920 × 2000 output below the
  other Workspaces sections.
