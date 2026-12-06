# Stage 024 — handoff note (agent, 2026-12-05)

Notes beside `024-use-content-from-inside-the-room.lingua`, which agents do not edit.
**Not compiled, not run** (the swarm's rule; CI compiles and tests). The stage is not passed.
Branch `stage-024`, cut from `stage-023` (which carries 022), with `main` merged.

## What was built

05.T07 on stage 023's room and walker, D07.9's withheld frame callbacks and D03.3's one panel
list with per-view visibility.

| Part | Where | What |
| --- | --- | --- |
| Content router | `crates/stage/src/stage/spatial/navigate/reach.rs` | `Panel` (a presentation mounted on a face: id, content Record, pose, half extents in item units, readable density, control rectangle, animated); `pose_on` puts it on a face chart (stage 022's `lince_scene::doc::surface::Chart`, here in world units). `Contents` holds the panels, one list for every view, and per view a `Seen` for each: `Reach` **off screen** (frustum or seen from behind), **occluded** (centre and four inset corners all hidden by the room's colliders), **marker** (projected density, logical px an item unit at its centre's depth, below the panel's readable density) or **readable**; `Reach::lod` maps to the Stage's `Lod`. `pointer` projects the device point with the Stage's own picking (`pick::ray`, `pick::face_hit`, a nearer collider hides the face): `Target::Content` (item space) on a readable panel, `Target::Marker` on a marker, else `Target::Navigation`. `press` on content gives its panel the keys (and uses its control when on it); anywhere else navigation takes them. `key`: text to the panel holding the keys, Escape gives them back. `camera_input`: the navigator gets nothing while a panel holds the keys. `frame`: the keys go back when their panel stops being readable in the input view (view 0); each panel readable in some view gets a frame callback when it wants one (animated or damaged), else the callback is withheld; mips only after a drawn frame; the buffer scale (eighths of an octave, 1/8–8) follows the largest device density among the views it reads in and is asked only when it changes; `popup` keeps a popup on its panel. |
| Fixture | `reach.rs` | `panels()`: a 40 × 30 cm clock with a control on the dividing wall's face towards the first room (2.3 m east, 1.4 m up, 1 cm off), and a 2 × 1.5 m screen on the second room's north wall, behind the dividing wall from the first room; both animated, readable from 0.6 px an item unit. `partition()`, `eye()` (1620 × 1080, the fixture camera), `FAR_SPOT`, `NEAR`, `AWAY`, `SECOND_ROOM`. |
| Showoff | `crates/interface/src/room_content.rs`, `crates/component-hosts/src/lib.rs` (`RoomContentPage`), `crates/workspace/src/edit.rs`, `crates/interface/src/window.rs`, `lib.rs` | The "Content inside the room" section of the edit panel's Workspaces tab, collapsed by default, built like 023's: "Open the room with its panels", "Press the panel's control", "Walk up to the wall panel", "Type into the panel", "Leave the panel", "Walk away from the panel", "Carry a partition in front of the panel", "Take the partition away"; lines "Content readout" (who has the keys, each panel's reach, distance and density, what was typed, control uses), "Content budget" (frames drawn, withheld, mip builds per panel), "Content status". Steps run in a thread on simulated 60 Hz frames. |
| Driver case | `crates/interface/cases/workspace-024-room-content.case`, `BUNDLED`, tag `workspace` | The section's steps in order with the status, readout and budget expected. |

No store, codec, Session or Showcase change: nothing is saved.

## Completion checks

| Check | Covered by |
| --- | --- |
| 1. Approach a mounted surface, use its control, walk away and resume navigation; hit target and focus transfer at both distances | `crates/stage/tests/reach_null.rs`: `approach_the_panel_use_its_control_walk_away_and_resume_navigation` (4.8 m: a marker, the press names it, keys stay with navigation, text goes nowhere; walk up to within 1.3 m: readable, a press on the wall beside it is navigation's, a press on the control is the content's at (100, 230) item units and takes the keys, typed text reaches it, the walk keys move nothing; Escape; walk back past 3 m: a marker again, the press names it, the control is not used, walking goes on); `the_keys_go_back_when_their_panel_is_hidden`; `two_views_share_the_panels_and_keep_their_own_visibility_and_input` (the keys follow the input view); `room_content::tests::the_sequence_presses_from_afar_approaches_uses_types_hides_and_walks_away`; the driver case |
| 2. An occluded or beyond-readable panel gets no redraw requests and costs no Content work | `an_occluded_or_distant_panel_gets_no_redraw_and_costs_no_content_work`: from 4.8 m the wall panel (a marker) and the north panel (occluded) want a frame on each of 60 frames and get none: 0 callbacks, 0 mips, 60 withheld, no buffer scale asked; near the wall panel the north panel is within its readable density but behind the wall: still nothing, while the wall panel draws every frame; a partition hides the wall panel and its frames stop, taken away they resume; in the second room the north panel reads and draws. The section's "Carry a partition" step: 0 drawn, 30 withheld |

Also: `the_buffer_scale_follows_projected_density_and_popups_stay_on_the_panel` (D07.9).

## Replay

```bash
cargo test -p lince-stage --test reach_null
cargo test -p lince-interface room_content
cargo xtask workspace showcase <new-directory>   # runs the workspace cases, this one included
```

In the program: Laboratory → **Showoff workspace** → Edit → **Workspaces** → **Content inside the
room**, then the buttons in the case's order. Expected: opened 4.84 m from the wall panel, a
marker, the north panel occluded; the far press "a marker, too far to use"; the walk up ends with
the wall panel readable (about 1.3 m, 0.77 px an item unit); the near press "the content took it at
100, 230 and holds the keys"; typing "Lince" reaches it and the walk keys move nothing; the
partition: occluded, 0 drawn and 30 withheld, the keys back with navigation; taken away: 30 drawn;
Escape; the walk away ends with a marker; the last press is a marker's. The budget line keeps the
north panel at 0 frames drawn.

## Limits

- **Not compiled, not run, not measured.** Frame times and Content work are counted, not timed.
- The router is not wired into the Stage's spatial views or into Park's Wayland panels: the live
  desktop's picking, focus and Demand are untouched (stage 026 handles Park's frame callbacks and
  buffer scale on its own branch). Wiring means the Stage's `spatial_faces` levels feeding
  `Contents` per view and `spatial_hit` asking `pointer`.
- The panels' content is a fixture (typed text, control uses, an animated clock); it is not a Sand
  drawn on the wall. Panel poses are put on charts of the room's faces directly, not resolved
  from a scene document mount (022's mounts are model placements, not drawn yet).
- Occlusion samples five points; a panel hidden at those five but visible elsewhere reads as
  occluded. No anisotropic sampling, mip generation or surface-tree flattening is done on a GPU
  here: the counters stand for them.
- Only one input view (view 0) routes keys; the walker's view is the only input in the exhibit.

## Least sure to compile or pass

- `reach.rs`: the borrows in `Contents::frame` (`self.panels.iter().zip(&mut self.state)` with
  `self.seen` read in the loop); `pick::ray` / `pick::face_hit` are `pub(crate)` and reached as
  `crate::stage::spatial::pick`.
- `reach_null.rs`: the walk stopping within 1.3 m (`NEAR`) with the walker's feet resting at the
  floor (eye 1.6 m); the press at (810, 40) device px landing on the dividing wall above the panel;
  the partition's box hiding all five samples from 1.3 m.
- `room_content.rs`: `Exhibit` must be `Send` (as 023's); `{:.0}` of the content point reading
  "100, 230".
