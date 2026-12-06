# Stage 028 — handoff note (agent, 2026-12-05)

Notes beside `028-shape-a-room-in-the-native-editor.lingua`, which agents do not edit.
**Not compiled, not run** (the swarm's rule; CI compiles and tests). The stage is not passed.
Branch `stage-028`, cut from `stage-024` (its provider), with `main` merged.

## What was built

D07.1 (rooms are analytic) and D07.2 (free meshes, radial edges, operation names) on the one
store, in stage 023's room, inspected with stage 024's content router.

| Part | Where | What |
| --- | --- | --- |
| Analytic wall | `crates/scene/src/doc/wall.rs` | `Wall`: a plane frame (its placement's), a rectangular profile `length` × `height` with rectangular hole loops (`Opening`: id, left edge, sill, width, height) and a thickness, every dimension a `Length` in whole micrometres (typed exactly: `Length::parse`, shown "1.2 m"). `check` protects the boundary: openings at least 1 cm (`MARGIN`) from the edges and from each other, at least 1 cm a side, at most 64. Edits return a new wall or refuse: `with_opening`, `without_opening`, `with_length`, `with_appearance` (07.T02: flat / sharp / smooth shading and a colour, beside the geometry). `surface(revision)` derives stage 022's `Surface`: front and back are the profile with its holes triangulated by constrained Delaunay (`spade` 2.15.1), each triangle wound counter-clockwise about its outward normal with `robust::orient2d`; start, end, top, bottom and each opening's four reveals are rectangles. Face ids come from the feature and its role (`face_id`, `role_of`): the wall's six faces keep 022's box ids (front 1 … bottom 6), an opening's reveals are its id × 16 + 7…10, so an edit keeps the ids of what it did not touch. `blocks` gives the solid parts as boxes (for colliders); `hit` the face a sight line meets. Fixture `room_wall()`: the east part of 023's dividing wall (3.4 × 2.6 × 0.3 m) posed in the room (length along +x, height along +z, front towards the first room). |
| Radial-edge mesh | `crates/scene/src/doc/radial.rs` | `RadialMesh`: vertices, edges each with its radial cycle of face uses (face, direction), faces with their loops. Every element is named by the operation that made it, its parents' keys and its role (`Name`, `Key` = FNV-1a of the name), and found by key (`find`). Operations: `face`, `remove_face`, `move_vertices` (numeric, optionally snapped), `extrude` (copies, sides and cap named from the operation; refused whole if a name is taken). Fixture `slab_and_wall`: a slab's top split in two and a zero-thickness wall on the split line, one edge bounding three faces. |
| Document | `crates/scene/src/doc.rs`, `doc/field.rs` | `Placement::wall: Option<Wall>`; `DocOp::Wall { slot, from, to }` with its guarded inverse (checked by `check_wall`, also on placing; named `Shape` until 062's exact-part `DocOp::Shape` reached main first); `Field::Wall(slot)` written by `Wall` and by placing or removing a walled placement, read with `Placed`. |
| Store | `crates/journal/src/model/codec.rs`, `tree.rs`, `delegation.rs` | **Numbers taken:** placement record flag **bit 5** (the wall), placement leaf **column 18**, op **tag 42** (`DocOp::Wall`), field **tag 17** (`Field::Wall`); the registry at the top of `codec.rs` and the column table in `tree.rs` list them. `Length` and `Wall` codecs (zigzag micrometres, openings, shading byte, colour, next id). A delegated copy keeps its wall. The refused-bit test now tries bits 8 and 63 (bits 6 and 7 are 034's relations and 062's exact part history). |
| Room | `crates/stage/src/stage/spatial/navigate/room.rs` | `with_wall(wall, pose)`: 023's room with the dividing wall's east box replaced by the wall's blocks; `BEFORE_WALL`, `BEHIND_WALL` (cameras in the first and second room). |
| Showoff | `crates/interface/src/room_wall.rs`, `crates/component-hosts/src/lib.rs` (`RoomWallPage`), `crates/workspace/src/edit.rs`, `crates/interface/src/window.rs`, `lib.rs` | The "Room wall" section of the edit panel's Workspaces tab, collapsed by default: "Open the room's wall" (a store in the Program's data directory, `showoff-room-wall`), "Make a measured opening" (1 × 1.2 m, 2 m along, sill 0.9 m), "Inspect both sides from the room", "Lengthen the wall to 4 m", "Shade the wall smooth", "Undo the wall edit", "Redo the wall edit", "Reopen the room's wall"; lines "Room wall readout" and "Room wall status". Every edit is one accepted edit (saved); undo accepts the inverse as a new edit. |
| Driver case | `crates/interface/cases/workspace-028-room-wall.case`, `BUNDLED`, tag `workspace` | The section's steps in order. |

`crates/scene/Cargo.toml` gains `spade = "=2.15.1"` and `robust = "=1.2.0"` (both already in
`Cargo.lock`; only `lince-scene`'s dependency list there changed).

## Completion checks

| Check | Covered by |
| --- | --- |
| 1. Make a measured opening in a wall and inspect both sides from the room; save, reopen and undo the edit | `doc::wall::tests::a_measured_opening_is_a_hole_seen_from_both_sides` (faces and names, front and back area = profile less the hole, every triangle wound outward and none in the hole, reveals facing in; sight lines through the hole meet nothing from either side, beside it the front from the front and the back from behind, an oblique one the left jamb); `crates/stage/tests/room_wall_null.rs` `a_measured_opening_lets_the_room_be_seen_through_from_both_sides` (in 023's room with the wall's blocks: the second room's north panel is occluded from the first room, reads through the opening once it is made (024's `Contents`), the second room sees through to the first room's south wall, beside the opening the first room meets the front at 0.85 m and the second the back at 1.15 m; the op undone hides the panel again); `lince_journal::model::tests::a_wall_opening_is_saved_reopened_and_undone` (accepted, reopened after a crash and from a snapshot exactly, undone as a new edit, a stale undo refused, reopened plain, then opened again and lengthened and reopened); `model::codec::tests::walls_read_back`; `room_wall::tests::the_sequence_opens_inspects_saves_reopens_undoes_and_lengthens`; the driver case |
| 2. Change the wall's length after the opening: untouched faces keep their ids, the wall re-triangulates inside the frame | `doc::wall::tests::lengthening_keeps_untouched_faces_and_retriangulates_inside_the_frame` (3.4 → 4 m: the same face ids and names, `same_faces` all unchanged; the reveals and the start keep their very triangles; the end moves to 4 m; every vertex inside 4 × 2.6 × 0.3 m; front area 4 × 2.6 − 1.44; the front's chart unchanged; a length that would cut the opening is refused); the section's "Lengthen" step and the case |

Also: `the_solid_blocks_cover_the_wall_less_its_openings`, `appearance_is_kept_beside_the_geometry`,
`lengths_are_typed_exactly`; `doc::radial::tests::*` (three faces on one edge, extrusion names,
snapped move).

## Replay

```bash
cargo test -p lince-scene doc::wall doc::radial
cargo test -p lince-journal model::
cargo test -p lince-stage --test room_wall_null
cargo test -p lince-interface room_wall
cargo xtask workspace showcase <new-directory>   # runs the workspace cases, this one included
```

In the program: Laboratory → **Showoff workspace** → Edit → **Workspaces** → **Room wall**, then
the case's order. Expected: opened 3.4 m long, 2.6 m high, 0.3 m thick, no opening, 12 triangles;
inspected: the north panel occluded, Front ahead and beside from the first room, the second
room's sight line stopping at 1.35 m on the Back; the opening saved; inspected again: the north
panel readable, nothing of the wall ahead, the second room's sight line reaching 8.20 m; reopened
with "1 opening (1 m × 1.2 m at 2 m, sill 0.9 m)"; on a fresh wall the opening undone ("no
opening") and redone; lengthened: "all 10 faces kept their ids, the opening's reveals kept their
triangles", every triangle inside the 4 m × 2.6 m × 0.3 m frame; shaded smooth with no geometry
change.

## Limits

- **Not compiled, not run, not measured** (re-triangulation time and remesh bytes are not
  recorded; one wall re-triangulates alone by construction).
- The wall is not drawn: model placements are not drawn from the one store yet (005c's limit),
  and the room's walking support keeps its boxes (Walk does not step through an opening; the
  colliders and sight lines do see it). The desktop's look and camera are untouched.
- Profiles are rectangles with rectangular holes; openings stay 1 cm inside the wall (no door
  reaching the floor), and no sloped or polygonal profile. Thickness is uniform.
- The radial-edge mesh is in memory only: it is not on the store, and no Showoff control edits
  it. Snapped moves round to a grid; no constraint solving, preview or cancel (stage 029).
- Mounts (022) on the wall's front follow it through `same_faces` (the front's chart is
  unchanged), shown by the chart test; no mounted Sand is wired into this section.
- Merging: flag bit 5, column 18, op tag 42 and field tag 17 are taken here; a stage merged
  before this one that took the same numbers must renumber one of them in the registry.

## Least sure to compile or pass

- `wall.rs`: spade's API as read from its 2.15.1 source (`Triangulation::new`, `insert`,
  `add_constraint`, `vertices()` / `inner_faces()` handles, `fix().index()`, `num_vertices`,
  `num_inner_faces`); the `cuts` closure taking `fn(&[f64; 4]) -> [f64; 2]` closures.
- `radial.rs`: the borrow in `Name::key` (the `eat` closure mutating `h`, then `Key(h)`).
- The float expectations: areas within 1e-9, the box rays within 0.05 units (f32 box tests), the
  "8.20 m" and "1.35 m" of the inspection text.
- `room_wall.rs`: `Exhibit` must be `Send` (it holds a `ModelStore`, as 022's state does on its
  worker).
