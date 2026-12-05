# Stage 032a — handoff note (agent, 2026-12-05)

Notes beside `032a-keep-a-sparse-field-of-bricks.lingua`, which agents do not edit. The stage is
**not passed**: the code was written without compiling or running it (the swarm's rule; CI
compiles), so nothing below is measured or observed yet.

## What was built

The one sparse field container of architecture M7, in `crates/world/src/field.rs` and
`crates/world/src/field/` (pure Rust, std only, no new dependency):

| Item | Where | Notes |
| --- | --- | --- |
| Bricks of 8³ hashed by integer coordinates in a frame (M7.R1, FLD.T01) | `field.rs`: `BrickKey`, `KeyMap`, `Frame`, `DistanceField` | A held brick is `Band` (512 samples, 16 bits, narrow band of ±3 samples) or `Solid` (a key alone). Empty space holds nothing. `Frame` places field metres in the world (`WorldPos`, 100 units a metre). |
| Typed bricks with a unit, scalar or vector (FLD.T01) | `field/stencil.rs`: `TypedField` | One plane of 8³ `f32` per component, twice (two buffers per brick). |
| The edit log as the source (M7.R2, D08.1) | `field/log.rs`: `Edit`, `Op`, `Shape`, `Log` | Add or subtract a sphere, box, capsule or swept brush; `Protect` is an analytic negative volume re-applied after every later edit (M7.R5). Undo and redo by a cursor. The log as text, numbers in shortest exact form. |
| Exact incremental edits | `DistanceField::apply`, `undo`, `redo`, `from_log`, `rebuilt` | Edits are min/max of quantised samples, so applying one, replaying the log, and undoing (replay over the undone edit's bricks) give the same bits. |
| Per-changed-brick extraction, one-sample halo, Surface Nets (M7.R2, FLD.T02) | `field/extract.rs`: `Products::update`, `rebuild` | Dirty bricks come from a sample diff (a brick, plus neighbours whose halo changed). A render mesh (`MeshData`, clay colour) and a collision product (`Arc<TriBvh>`) per brick. `take_swaps` queues collider swaps for a physics step boundary. `border_faults` is the crack check. |
| Sphere and capsule support (M7.R3, FLD.T03) | `field/query.rs` | `sphere_contact` against the samples (radius up to band − 1 sample); `capsule_contact`, `drop_figure`, `walk` for any radius through the per-brick colliders, with the samples for the inside test. |
| Ray march for picking | `DistanceField::ray` | Sphere tracing, then bisection. |
| Span walkability, several open spans per column (D08.5) | `DistanceField::column`, `walkable`, `spans` | |
| One stencil kernel (M7.R4, FLD.T03) | `field/stencil.rs`: `Rule`, `TypedField::step` | Rows of 8 lanes (`[f32; 8]`) so the compiler can use SIMD on the CPU. Rules: `Diffusion` (diffusion and finite-volume heat), `Automaton`. Reaction–diffusion (two coupled components) is not a rule yet. |
| Budgets (D08.6) | `DistanceField::budget`, `Products::area`, `Extraction::elapsed` | Bytes per band brick, bytes per m² of surface, re-extraction time per brick (shown in the showcase's "last change" line). |
| Bricks as chunks | `DistanceField::chunk`, `read_chunk` | Byte encoding only; they are not written to the store yet (see Remaining). |

## B50 proofs (unit tests, not run)

`crates/world/src/field/tests.rs`, fixture a block 1 m wide at 1 cm samples:

- `memory_follows_the_surface_not_the_volume` — band bricks grow 3–5× from a 0.5 m block to a 1 m
  block (surface 4×, volume 8×); interior bricks cost a map entry; bytes below a dense grid;
  bytes per m² of surface.
- `a_second_carve_extracts_only_the_bricks_it_touched_and_borders_close` — after the bowl, a
  corner carve re-extracts only bricks within its reach plus one brick of halo; every other
  product keeps its generation; no border fault; incremental products equal a fresh extraction.
- `a_capsule_rests_on_the_carved_floor` — a 4 cm × 16 cm capsule lands at the bowl's floor
  (0.70 m ± 6 mm), normal up. Walking toward that bowl stops at its rim, a vertical wall no span
  admits; a shallow hollow (sides ≤ 37°) is walked across, down to its floor and out, at rest at
  every step. (The first run expected the walk to descend into the hemispherical bowl: wrong for
  the fixture, since its rim is vertical. The showcase's brush now rides 0.6 radius above the top
  so its hollows' sides stay walkable.)
- `a_protected_opening_stays_open_and_its_walls_hold_a_capsule` — an addition over the opening
  does not close it; no surface inside it; a capsule against its wall gets pushed back.
- `undo_restores_the_field_from_its_edit_log` — bit-for-bit equality after undo and redo;
  replaying the log equals the incremental field.
- `save_and_reopen_from_the_log` — the log's text reads back equal; the reopened field has the
  same bits, and redo still works after reopening; chunks read back.
- Spans, ray, sphere, frame, and three stencil tests (heat across a brick face, the kernel equal
  bit for bit to a per-sample reference, an automaton born across a face).

## Laboratory showcase

`crates/interface/src/driver/clay.rs`, the Block of clay: a Castle in the store (Castles) and on
the Laboratory panel's shelf (button "Block of clay", beside "Showoff workspace"). "Carve" is a
square standing for the block's top: a drag carves a round brush (4, 8 or 12 cm, "Brush") along
its path as one edit. "Undo carve", "Redo carve", "Walk the figure" (the capsule walked across
through the last carve), "Brick outlines" (the outline view: one square per column of bricks,
darker for more bricks). Every change runs as a job; after it, the "Block of clay check" line
says B50's checks: borders closed, only the bricks the change reached extracted again, the field
equal to its edit log. The placement saves the log as `clay.log`; a reopened block replays it.

Driver case `crates/interface/cases/workspace-032a-block-of-clay.case` (tag `workspace`,
registered in `BUNDLED`): open the Laboratory, place the block from the shelf, carve, carve
elsewhere, walk the figure, undo, with the checks expected after each change.

## Replay

```bash
cargo test -p lince-world field::
cargo test -p lince-interface clay
cargo xtask workspace showcase <new-directory>   # runs the workspace cases, this one included
```

## Remaining limits

- Nothing compiled, run or measured; budgets (bytes per brick and per m², time per brick) are
  computed by the code but no figure is recorded here yet.
- The block's meshes are not drawn in a spatial view: the showcase shows the field through the
  square, the outline view and its lines. Drawing the products as world objects (`Meshes::add`
  per brick) is the next step for a 3D look.
- Collider swaps are queued (`Products::take_swaps`) but not applied through stage 032's
  physics-step path, which does not exist in code yet.
- Bricks are not yet written as chunks of the one store; the edit log (the source) is saved in
  the placement's settings, which the scene store keeps.
- Re-applying openings after a mesh simplification (stage 031's simplifier) is not wired; here
  openings are applied in the samples after every edit, before extraction.
- Reaction–diffusion is not a rule of the kernel yet; the kernel steps components independently.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
