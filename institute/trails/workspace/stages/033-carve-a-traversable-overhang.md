# Stage 033 — handoff note (agent, 2026-12-05)

Notes beside `033-carve-a-traversable-overhang.lingua`, which agents do not edit. The stage is
**not passed**: the code was written without compiling or running it (the swarm's rule; CI
compiles and tests `stage-*` pushes), so nothing below is measured or observed yet.

Built on stage 032 (support products by revision) and stage 032a (the sparse brick field, the
capsule walk).

## What was built

| Item | Where | Notes |
| --- | --- | --- |
| The authored cave as an edit log (D08.1) | `crates/world/src/field/cave.rs`: `authored`, `passage`, `Cave::carve` | A block 1.2 m × 0.4 m × 0.55 m at 1 cm samples; carves: open ground (x < 0.30), a chamber (x 0.30–0.60, 4 cm side walls, roof underside at 0.45), the space under the overhang (x 0.30–0.42, free on three sides), open ground past the cliff (x > 0.90). Floor at 0.20, top (the overhang's top) at 0.55. |
| The protected passage (D08.2, M7.R5) | `passage()`: `Op::Protect` box centred (0.75, 0.20, 0.32), half (0.20, 0.08, 0.12) | 16 cm wide, 24 cm high, through the cliff (x 0.60–0.90). The field re-applies it after every later edit (stage 032a). |
| Simplification that keeps the passage open | `simplify_brick`, `Detail` (full, reduced 0.5 sample, coarsest 2 samples), `crate::simplify::chain_locked` | The existing quadric simplifier, extended with pinned vertices: two layers of cells at each brick's border (shared with neighbours, so no crack) and every vertex within 2 samples of an opening. After it, each opening is applied again as an analytic negative volume: a triangle reaching more than one sample inside it is cut (`intrudes`, conservative by the 1-Lipschitz bound, samples a quarter of the margin apart). |
| Support through simplification, on 032's products | `Cave::publish`, `Cave::boundary`; `Products::from_bricks` (`extract.rs`) | Every brick's render and collision products are published on `lince_world::support::Published` channels stamped with the cave's support revision (each edit, undo, detail change); render committed at once, collision at the boundary; the support the figure walks on is the active collision products. A product of an older revision offered late is refused. |
| Walkability with several spans per column (D08.5) | `product_column` | Vertical rays through the collision product: a surface facing up opens a span, the next facing down closes it. Under the overhang: the floor (0.20–0.45) and the overhang's top (0.55–∞). |
| The survey | `survey`, `Survey` | Stage 032a's `walk` along y = 0.2017 from x 0.10 to 1.10 (under the overhang, the chamber, the passage, out), `drop_figure` onto the floor under the overhang and onto its top, the passage's width and height by rays from its centre (`product_ray`), keep-out prisms (`intrusions`), a capsule sweep through the passage on the collision product (`sweep`). `clearance_as_authored`: passage 16 × 24 cm and 25 cm under the overhang, each within half a sample. |
| Edit and reopen | `fill_passage` (an addition over the cliff and the passage, x 0.56–0.94), `extend_overhang` (10 cm further out), `Cave::undo` (never undoes the authored edits), `Cave::text` / `Cave::open` | |
| Laboratory showcase | `crates/interface/src/driver/cave.rs`, the Cave overhang | A Castle in the store and a button on the Laboratory panel beside "Resting stone". A side view (the support's surfaces along the figure's line from `product_column`, the figure's path); "Walk the cave", "Fill the passage", "Extend the overhang", "Undo cave edit", "Reopen the cave", "Simplify the cave" (label "Detail: full/reduced/coarsest"); lines "Cave overhang status/walk/clearance/support/change". The placement saves the log as `cave.log`. |

## Tests (not run)

- `crates/world/src/field/cave.rs`:
  - `walk_under_the_overhang_and_through_the_protected_passage_then_edit_and_reopen` — the first
    check: the walk crosses under the overhang and through the passage on the floor; clearance as
    authored; no triangle in the passage and the sweep touches nothing; two stands under the
    overhang (and the samples' `walkable` agrees); after the fill (passage still free) and the
    extension (two stands further out) the same; the log's text reopened gives the same samples
    and the same survey; undo stops at the authored cave.
  - `at_the_coarsest_setting_the_passage_stays_open_and_the_overhang_and_floor_stay_walkable` —
    the second check: fewer triangles; every brick's active collision product from the new
    revision; walk, clearance, open passage, both levels walkable; the previous revision's full
    products offered late are all refused; a fill at the coarsest setting still passes; the
    reduced setting has no intrusion and a clear sweep.
  - `a_triangle_inside_an_opening_is_found_and_one_on_its_face_is_not`.
- `crates/interface/src/driver/cave.rs`: the saved log, and the Castle's flow (carve, fill,
  reopen, reduced, coarsest, undo) with the lines the case expects.

Driver case `crates/interface/cases/workspace-033-cave-overhang.case` (tag `workspace`,
registered in `BUNDLED`): open the Laboratory, place the Cave overhang, walk/clearance/support
after carving, filling, reopening and simplifying to the coarsest setting.

## Replay

```bash
cargo test -p lince-world field::cave
cargo test -p lince-interface driver::cave
cargo xtask workspace showcase <new-directory>   # runs the workspace cases, this one included
```

## Remaining limits

- Nothing compiled, run or measured: no triangle counts, times or query costs recorded.
- Pinning two cell layers at every brick border limits how far a brick simplifies (roughly the
  inner 5³ cells move); a cross-brick simplifier would go further.
- The survey reads one column under the overhang and one line through the cave, not the whole
  span voxelisation of the collision product.
- The walk's span test (`walk`) reads the samples, which simplification does not change; the
  collision product is what the figure rests on and what `product_column` reads.
- The collision swap is a channel commit inside `Cave`, not sent to a Dynamics world
  (`WorldCmd::SetSupport`), and mounted content on a face (08.P01) is not part of this stage.
- The field's meshes are not drawn in a spatial view; the side view stands for them.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
