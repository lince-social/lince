# Stage 022 — handoff note (agent, 2026-12-05)

Notes beside `022-mount-a-desktop-item-to-a-surface.lingua`, which agents do not edit. Branch
`stage-022`, cut from `main` (with 005b, 005c, 018, 019 and 032a merged). **Nothing here was
compiled or run by the agent**: the code, the tests and the case wait for CI and the manager's
run. The stage is not passed.

## What was built

D04.4 on the one store: a mount on a flat face anchors to the plane frame of its face group (two
coordinates, an offset along the normal, a side), survives a remesh of the wall through face
correspondence, and keeps a last pose with a repair path when its support goes (R0147–R0149).

| Part | Where | What |
| --- | --- | --- |
| Supporting surfaces | `crates/scene/src/doc/surface.rs` | `Surface` (vertices, triangles each in a `FaceId` face group, a revision, face names); `Surface::chart` gives a flat face's `Chart` (origin, `u`, `v`, normal `u × v`) from the face's plane alone: area-weighted normal, the foot of the support's origin on the plane, the support's Y (X for a face looking up or down) along the plane, so two triangulations of a face give the same chart; a curved face is refused (`Unresolved::NotFlat`; the barycentric anchor for curved faces is not built). `contains` (point on a face's triangles), `barycentric` / `at_barycentric` (the per-revision anchor, used to show it is not durable), `Fate` and `Correspondence` (unchanged, modified, split, merged, removed, ambiguous: R0148), `same_faces` (a re-triangulation), `successors`, `split_face`, `wall` (a box wall, faces cut into cells, triangle order turning with the revision) |
| Mounts | `crates/scene/src/doc/mount.rs` | `Mount` (support placement, face group, chart at its source revision, `at`, `offset`, `side`, `turn`, `revision`, `last` pose, `attached`); `Mount::local` (the item's pose in the support's frame), `support_pose` (where the support stood when it last resolved), `detached`; `remap` (follows a remesh: the mount's point must lie on exactly one successor face with the same normal, else `Unresolved`); `mount_at` (a mount on a chosen face from a pose: placing and repairing); `nearest_face` (a suggestion only, R0147); `Document::mounted_pose`, `mounted_on`. The fixture: `wall_and_sand`, `wall_surface(revision)` (cut 1, 4, 3, 2 cells a side by revision), `WALL_AT`, `SAND_AT` |
| Document | `crates/scene/src/doc.rs`, `doc/nest.rs` | `Placement::mount`; `DocOp::Mount { slot, from, to }` with its inverse. `Document::frame` follows an attached mount through its support (support frame ∘ chart ∘ local offset), an unattached one stands at its last pose. A mounted placement has no frame parent; cycles through supports are refused (`check_parent` walks parents and supports); a support with an attached mount cannot be removed (`InUse`): the mount is detached first, in the same edit |
| Store | `crates/journal/src/model/codec.rs`, `tree.rs` | `Mount` codec; op tag 22 (`Mount`), 23 and 24 (placing and removing a mounted placement; an unmounted one is still written with 005c's tags 10 and 11, same bytes); placement leaf column 13 (mounts), written only by a leaf holding a mounted placement, so other leaves keep their bytes and digests |
| Laboratory | `crates/workspace/src/scene/mount.rs`, `scene.rs`; `crates/interface/src/scene_doc/mount.rs`, `scene_doc.rs` | The "Surface mount" section of the Scene document inspector, Showoff only, collapsed by default, built with the same `look` controls as the 005b/005c sections; its store is `showoff-mount` in the Program's data directory, beside `showoff-assembly`. Controls below |
| Driver case | `crates/interface/cases/workspace-022-surface-mount.case`, registered in `BUNDLED`, tag `workspace` | The showcase end to end, snapshot `repaired` |

**The section** ("Surface mount"): "Open the wall and a Sand" (a 2 × 1.5 × 0.1 m wall at
(0, 1, −2) and a Sand bound to a Record, standing at (0.3, 1.2, −1.94), 1 cm before the front
face); "Mount the Sand on the nearest wall face"; the inspector lines "Mount: …", "Support Wall 1 ·
face Front", "On the face (m) a, b", "Offset along the normal (m) o · front side", "Turn about the
normal (°) t", "Source revision r", "Retained pose (m) …" (unresolved only), "In the root frame
(m) …", "Content Record …"; fields "On the face X/Y (m)", "Offset along the normal (m)", "Turn
about the normal (°)" with "Apply to the mount"; "Wall turn about Y (°)" with "Turn the wall";
"Re-triangulate the wall"; "Remove the wall"; "Put a new wall where it stood" (at the support pose
the retained mount gives); "Repair the mount onto the nearest wall face"; "Undo/Redo mount edit";
"Reopen the surface mount". Every edit is one edit on the store; undo applies the inverse as a new
edit.

## Completion checks and what covers them

| Check | Covered by | Notes |
| --- | --- | --- |
| Place a Sand against a local surface frame; rotate the support; the mount in the inspector | `doc::mount::tests::a_sand_is_placed_against_the_local_frame_of_a_face`, `turning_the_support_carries_the_mount`; `scene_doc::mount::tests::a_mounted_sand_turns_with_its_wall_reopens_and_is_repaired_from_its_retained_pose`; the driver case | The wall turned 90° about Y carries the Sand from (0.5, 1.2, −1.94) to (0.06, 1.2, −2.5); the mount record is unchanged |
| 1. Reopen the rotated scene and check the local attachment | `lince_journal::model::tests::a_mount_on_a_turned_wall_reopens_attached_and_its_removal_reopens_repairable` (from the log after a crash, and from a snapshot); the section test; the driver case | |
| 1. Remove the support and repair the mount from the retained pose | `doc::mount::tests::removing_the_support_leaves_a_mount_to_repair_from_its_retained_pose` (with undo of each edit); the store test (reopened unresolved); the section test (also reopened while unresolved, then put back and repaired); the driver case | The repair suggests the nearest face and is applied by an explicit action |
| 2. Re-triangulate the supporting wall: the mount keeps its position on the face | `doc::surface::tests::a_new_triangulation_keeps_the_chart_and_not_the_triangles`; `doc::mount::tests::a_retriangulated_wall_keeps_the_mount_where_it_was_on_the_face` (12 → 192 triangles, triangle order changed; the same triangle index and weights land elsewhere; a split face goes to the half holding the point; removed and ambiguous faces leave it unresolved; a wrong merge is not taken); `scene_doc::mount::tests::a_retriangulated_wall_keeps_the_sand_at_its_place_on_the_face` (twice, on a turned wall, then reopened); the driver case | |

Other tests: `doc::mount::tests::a_mount_refuses_a_frame_parent_a_cycle_and_a_stale_edit`;
`surface::tests::*` (axes to quaternion, every face's chart, a curved face refused, a split);
the model codec round trips (a mount, a mounted placement under tag 24, an unmounted one still
under tag 10); `scene::mount::tests::the_mount_reads_plainly`.

## Replay

```bash
cargo test -p lince-scene doc::mount doc::surface
cargo test -p lince-journal model::
cargo test -p lince-workspace scene::mount
cargo test -p lince-interface scene_doc::mount
cargo xtask workspace showcase <new-directory>   # runs the workspace cases, this one included
```

In the program: Laboratory → **Showoff workspace** → Edit → **Workspaces** → **Scene document**
→ **Surface mount** → **Open the wall and a Sand** → **Mount the Sand on the nearest wall face**,
then the controls above in the case's order. Expected: the Sand at "0.3, 1.2, −1.94" on face Front
at "0.3, 0.2", offset 0.01, front side; after "Apply to the mount" with X 0.5 and "Turn the wall"
with 90: "In the root frame (m) 0.06, 1.2, −2.5"; "Re-triangulated the wall: 12 → 192 triangles.
The Sand kept its place on face Front."; the reopened store says the Sand is attached to face
Front of Wall 1; after "Remove the wall": "Mount: unresolved, the support was removed", retained
pose 0.06, 1.2, −2.5; after a reopen, "Put a new wall where it stood" and the repair: attached
again at 0.5, 0.2 on Front, in the root frame 0.06, 1.2, −2.5.

## Limits

- **Not compiled, not run, not measured.** The affected-mapping count (one mount remapped per
  re-triangulation, no whole-scene refresh) is by construction, not measured.
- **The Sand is a placement of the model document standing for the desktop Sand**: the canvas Sand
  is not drawn on the wall, as model placements are not drawn from the one store yet (005c's
  limit); the Sand's look and behaviour on the desktop are untouched. The content identity is the
  Record bound to the placement. Linking the mounted placement to a canvas Room member (005c's
  bridge) is not wired for this section.
- **The wall's geometry is generated, not stored**: the surface is `wall_surface(revision)`; a
  reopen takes the revision from the mount (or 1). A re-triangulation while the Sand is not mounted
  is forgotten on reopen.
- Only flat faces have a plane chart; the barycentric anchor D04.4 names for curved or sculpted
  surfaces is not built (a curved face is refused as `NotFlat`). The remesh correspondences come
  from the fixture (`same_faces`, `split_face`), not from a mesh editor.
- Ordinary Sand gravity (04.P03) is not involved: mounts live on model placements only.
- An undone re-triangulation restores the mount's chart and source revision but not the
  section's surface revision; the mount still resolves (its chart is kept), and its source
  revision then reads the older one.
- Merging: the codec's reserved ranges are op tags 15–17 and column 11 for stage 006, op tags
  18–21 and column 12 for stage 007, op tags 22–24 and column 13 for this stage (no Field tag and
  no header version is added here). Stages 006 and 007 also add `Placement` fields and "place /
  remove with …" layouts: those `Placement` codecs must be joined with this one's when they land. Stage 005d (not on main) matches `DocOp` exhaustively in `doc/field.rs`: it needs a
  `Mount` arm (writes and reads a mount field of the placement) when both land.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.

## Places least sure to compile

- `crates/workspace/src/scene/mount.rs`: the local `field` closure (annotated `&str` parameters,
  called with `&*Arc<str>`), and the `Place` button closure mapping two fields.
- `crates/journal/src/model/tree.rs`: `each_or(…, None, <Option<Mount> as Codec>::get)` and the
  zip of overrides with mounts.
- `crates/interface/src/scene_doc/mount.rs`: the borrows of the store's document across each
  action (the document is read, then the edit recorded); `Option::map_or_else` in "Put back".
- `crates/scene/src/doc/mount/tests.rs` and `surface.rs` tests: floating-point expectations at
  1e-9 (the rotated and re-triangulated poses), reasoned by hand only.
- The driver case has not been run: whether every control of the open section is on the
  1920 × 2000 output, and that `Ctrl+A` then typing replaces a field's text as in 005c's case.
