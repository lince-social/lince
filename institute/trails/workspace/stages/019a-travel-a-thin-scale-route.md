# Stage 019a — handoff note (agent, 2026-12-05)

Notes beside `019a-travel-a-thin-scale-route.lingua`, which agents do not edit.
The stage is **not passed**: the code was written without compiling or running it (the swarm's
rule); CI compiles, lints and tests it. Nothing below is measured yet. Built on `main` with stages
018 and 019 merged.

## What was built

All of the mechanism is in `crates/world/src/scale/` (one line added to
`crates/world/src/lib.rs`), no new dependency, no Stage or shader change.

| Design item | Where | What |
| --- | --- | --- |
| M3.R1, M3.R3 frames that each declare a unit | `scale/frame.rs` | a frame forest: parent, unit as an exact decimal kept beside its `f64` (rounded once), pose to the parent as a `lince_scene::WorldPos` and an `f64` quaternion (`DQuat`), a reach (where its unit governs), elements (ellipsoid, box, ball) with durable `ElementKey`s |
| M3.R4 relative poses | `Frames::rel` | through the nearest common ancestor, one similarity (`Rel`: rotation, scale, translation) per level; past 16 levels it answers `PathError::TooDeep`, between independent roots `Unrelated` |
| M3.R5, D03.4 render unit per view | `scale/unit.rs`, `scale/view.rs` | `RenderUnit::of(root frame)`: one render unit is one unit of the view's root frame, so the GPU cell (64 render units) and the near plane (0.5 render units) follow it; the GPU keeps its shape (cells and `f32` offsets, reversed depth, no far plane). The error bound `3·2⁻¹⁹ + 2⁻²⁴(d + 4l)` render units keeps a feature of size `s` within `s/1,000` wherever it covers a pixel, while `s` ≥ about 0.006 root units. `RenderUnit::FIXED` is today's 1 cm |
| M3.R6 culling in the view's own frame | `view::draw`, `view::choose_root` | the root is the deepest frame whose reach holds the camera (enter at 90 % of a child's reach, leave past the whole reach); the walk visits the root's subtree, then each ancestor with its other children, skipping a frame whose reach is outside the frustum or under a pixel; nothing passes through one absolute origin. Content past 2³⁶ render units is drawn there, scaled to keep its direction and angular size (`unit::far_factor`) |
| D05.13 decided by the engine | `view.rs` | `camera.rs`'s projection and frustum and `cull::TOLERANCE_PX` (1 px) are used unchanged; the ellipsoid is drawn from its formula as cube-face patches refined to one pixel of projected error (the distance is at least the camera's height over the surface) |
| D05.11 early scale test, 05.T15, fixture B48 | `scale/fixture.rs`, `scale/route.rs` | the route below, both ways, a second view, the widened extent, measurements in their own frames |
| Showcase | `crates/interface/src/scale_route.rs`, `crates/component-hosts/src/lib.rs` (`ScaleRoutePage`), `crates/workspace/src/edit.rs`, `crates/interface/src/window.rs`, `crates/interface/src/lib.rs` | the "Scale route" section of the edit panel's Workspaces tab |
| Driver case | `crates/interface/cases/workspace-019a-scale-route.case`, `crates/interface/src/driver/suite.rs` | tagged `workspace`, registered in `BUNDLED` |

**The fixture** (`fixture.rs`, no provider, terrain source or ephemeris): space (root, 1 km,
reach 10⁸ km) holds an ellipsoid frame (1 m; a = 6,378 km, b = 6,357 km, invented) at −2·10⁷ km
and the structure at (2·10⁷, 0, 10⁶) km. Under the ellipsoid: a site frame (1 m) at parametric
latitude 0.6, longitude 0.3, turned to the local normal; the supplied house (1 cm: floor, four
walls, a table); a table frame (0.1 mm) on the tabletop; the ball frame (10 µm) with the 40 mm
ball; the feature frame (1 µm, turned 0.4 rad) with the 7 mm die. The structure: cubes of 500 units,
three children per node at 800 units along the node's axes, each turned 0.7 rad, each level's
unit a twentieth of its parent's (1 km down to 0.78 µm): 3,280 frames, cubes from 500 km to
0.39 mm. The deepest relative pose (ball to the far cube) is 13 levels.

**The route** (`route.rs`, 60 Hz): A inward — orbit at three radii to above the site (60
frames), down to 21 mm from the ball (180); B outward — up from the ball toward the structure to 10⁹ m (120), across
and down to 0.94 mm from the far cube (240); B inward — up from the far cube toward the ball, then across and down (120 + 240); a rise heads toward the next target so the crossing never passes back by the place it left (a first version rose along a fixed direction and the return crossing swept past the structure, which the break check caught); A outward — up
from the ball to 2·10⁷ m (120), round to the orbit (60). A leg starts from the camera's pose
carried into its target's frame, turns along a great circle and changes distance geometrically.

## How to replay

```bash
cargo test -p lince-world scale
cargo test -p lince-interface scale_route
cargo xtask workspace showcase <new-directory>      # includes workspace-019a-scale-route.case
```

In the program: Laboratory → **Showoff workspace** → Edit → **Workspaces** → **Scale route** →
**Travel inward to the ball**, **Go to the far structure**, **Return to the ball**, **Travel
outward to the orbit**, **Open a second view at the far structure**, **Widen the empty extent a
thousand times**. Each step runs at 60 Hz in its own thread; the readout "Scale route render
unit" follows view 1's render unit as it changes (frame, unit, units per metre, GPU cell, near
plane) and the step's report replaces "Scale route status".

| Completion check | Unit test (`crates/world/src/scale/tests.rs`) | Case step | Expected |
| --- | --- | --- | --- |
| Inward and outward along both routes, stable selection | `both_routes_both_ways_keep_selection_precision_and_continuity` | the four travel steps | roots space → ellipsoid → site → house → table → ball, ball → … → space → node 0 … node 7 and back; the selection (ball, die) by durable key, drawn at its own size every time (0 wrong); camera step under half its distance to the nearer target each frame; at each root change the frame drawn with both roots, common entries within 0.05 px |
| The ball within 1 µm, the feature within 0.1 µm, in their own frames | `the_ball_and_the_feature_measure_in_their_own_frames` | "Measured in their own frames …" line after inward, return and second view | ball 40 mm (own frame and house frame), die 7 mm (own frame and table frame), the far cube's edge; the same after the whole route. The report also shows the ball measured from the space frame's origin, for contrast |
| Features drawn within a thousandth of their size (M3.R5) | the route test (`worst_ratio < 1e-3`), `the_error_bound_and_far_placement` | "probes … within … of their size" | the ball's poles, the die's and the far cube's corners as the GPU places them, against their exact positions through the nearest common ancestor |
| ≥ 99 % of frames on time | — (timing is the showcase's) | every step's first line and "Work a frame … median, … p95" | frames within their 16.7 ms period; the route's work a frame against 1 ms |
| Widen the empty extent a thousand times: rows, bytes and frame cost unchanged | `widening_the_empty_extent_a_thousand_times_changes_no_row_byte_or_draw` | "Widened the empty extent a thousand times" | 1,140 frames replayed with each extent: active rows, bytes and draw lists identical in every frame; the two timings side by side |
| A second view at the far structure keeps its own unit and near plane, neither changes the other | `a_second_view_keeps_its_own_unit_and_changes_nothing_of_the_first` | "Opened a second view at the far structure" | view 1 in the ball frame (near plane 5 µm), view 2 in the far cube's frame (0.39 µm); view 1's draw list bit for bit the same with view 2 open; view 2's the same drawn alone |
| Units, render units, relative poses, far placement | `units_are_exact_decimals_rounded_once`, `a_views_unit_cell_and_near_plane_come_from_its_root_frame`, `relative_poses_go_through_the_nearest_common_ancestor_within_sixteen_levels`, `far_content_keeps_its_direction_and_angular_size`, `ellipsoid_patches_bound_their_surface`, `a_root_unrelated_to_the_camera_draws_nothing` | — | as named |

## Limits and open points

- **Not compiled, not run, not measured.** Places most likely to need a fix from CI: the numeric
  assertions of the route test (root sequences, 0.05 px across root changes, the 4,000-row bound),
  the borrow of disjoint fields in `ScaleRoute::frame`, and the closure passed as
  `&mut dyn FnMut(&str)` in `scale_route.rs`.
- **The Stage does not draw it yet.** The Stage's spatial views still use one fixed unit of 1 cm
  and one origin per world (`RenderUnit::FIXED`); `view::Picture` (camera and entries in render
  units) is what a Stage view would take. Wiring it means giving each spatial view a root frame,
  re-expressing its World rows in that frame's unit, and letting the scene's camera near plane
  (0.5 units) follow the unit — the owner of `crates/stage` decides when. The instance scale cap
  of 10⁵ units per metre (`lince_scene::InstanceSpec`) is untouched; with a root frame of a
  model's own unit it stops binding.
- **The showcase's timing** is the World side of a frame (choosing the root and walking the
  frames and patches), not the GPU's. The ellipsoid's patches are counted with stage 018's payload
  size but not built; there is no horizon culling (the far side is coarse by distance).
- **Saved scenes** do not carry frames yet: the scene document files (`crates/scene/src/doc*`,
  `crates/journal`) were not touched, as other stages own them. Frames here are built by the
  fixture.
- **Measurement through the view** (picking two points on the drawn picture) is not built; the
  measurements are taken between authored points in a chosen frame.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
