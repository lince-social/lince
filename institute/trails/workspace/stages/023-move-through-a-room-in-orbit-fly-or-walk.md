# Stage 023 — handoff note (agent, 2026-12-05)

Notes beside `023-move-through-a-room-in-orbit-fly-or-walk.lingua`. **Not compiled, not run**
(the swarm's rule; CI compiles). The stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Controllers | `crates/stage/src/stage/spatial/navigate.rs` | `Navigator`: Orbit (rigid turn about the selected subject, dolly by the flat zoom's step), Fly (the live controller's `camera::step`, `dolly`, `clear_start` and sphere slide, at the room's speed), Walk (stage 032a's capsule on the room's distance-field support via `field::query::walk`/`drop_figure`; eye height and pitch from the room's `Horizon`). `Room` declares colliders, `Support` (optional), `Horizon`, `InputSettings` (bounded). `switch` keeps pose and subject; Walk refuses with `Refusal` (no subject, no support, no floor, wall) and pauses with `SUPPORT_MISSING` when support goes; `set_focus(false)` holds everything; `back` returns to the previous viewpoint exactly. |
| Fixture | `navigate/room.rs` | Two rooms joined by a 1.2 × 2.2 m doorway, an item; one box list gives both colliders and the support field. |
| Dynamics counters | `crates/dynamics/src/world.rs`, `engine.rs` | `World::active_bodies`, `World::active_islands` (rapier persistent islands with an awake member). |
| Live camera | `camera.rs` | Only visibility of constants changed; the live controller is untouched. |

## Checks

- Check 1: `crates/stage/tests/navigate_null.rs` (`orbit_an_item_fly_to_the_doorway_walk_through_it_and_switch_back`, refusals and support loss, focus loss and `back`, input settings).
- Check 2: the walker holds no physics (it takes no `World`); counters tested in `crates/dynamics/tests/spatial.rs`. **Partly covered**: no test yet steps a Dynamics world beside a walk and compares counts.

## Not done

- No Showoff section and no driver case `workspace-023-orbit-fly-walk.case` yet.
- The Navigator is not wired into the Stage's spatial views (live camera feel unchanged).

## Least sure to compile / pass

- `navigate.rs` borrow in `switch`/`back` (`self.admit(.., &self.camera)` then `self.refuse`).
- Test tolerances (orbit distance 0.05 units, doorway path, `AT_WALL` refusal) reasoned by hand.
- `Engine::active_islands` use of rapier's `persistent_island_of`.
