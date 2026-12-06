# Stage 030a — handoff note (agent, 2026-12-05)

Notes beside `030a-count-the-parts-of-a-design.lingua`, which agents do not edit. The stage is
**not passed**: the code was written without compiling or running it (the swarm's rule), so
every test below is unverified until CI or the owner runs it.

Branch `stage-030a`, cut from origin/main with origin/stage-030 merged in (030 was not on main
yet; its two conflicts in `canvas_host/topology.rs` and `topology/controls.rs` were resolved by
keeping both the doorway of main and the mesh copies of 030).

## What was built

- **`crates/incremental/src/counts.rs`** (CNT.T01, D11.7 step one, M4.R1). Counts are queries
  of the stage 012a engine:
  - `Tally(def)`: a definition's slots, one occurrence each, plus each slot's own tally. The
    engine asks children before parents, so tallies fold in a topological order of the acyclic
    definition graph; a nested definition counts once per placement path and each definition's
    tally is computed once however often it is placed.
  - `Selected(sel)`: the same fold over the selected placements.
  - `Measure(def)`: area and volume of the definition's mesh. A shell is closed and oriented
    when every directed edge is met once and its reverse once; an open mesh has an area and no
    volume. Error class `mesh-measured`.
  - `Header(sel)`: the recipe (`Parts` or `Every definition`), the listed definitions and the
    revision, the digest of the selection's tally and the recipe.
  - `Row(sel, def)`: count with unit `ea`, area in m² and volume in m³, scaled by each
    occurrence's uniform scale (Σ s², Σ s³ carried in the tally). Unknown contents give
    `AtLeast` and `Incomplete`; missing meshes give `MeshUnloaded`.
  - `Takeoff` feeds the engine from a model `Document` of the one store
    (`lince_scene::doc`): each definition's slots and the picked placements (scale composed up
    the frame parents). Equal values mark nothing, so only what an edit touched recomputes. It
    refuses a document that does not validate.
  - `lamp_room()`: fixture B49 (housing placed once, module of two housings placed twice, an
    open-topped shade placed once; closed and open half-metre cubes as meshes).
  - `lince-incremental` now depends on `lince-scene` (Cargo.lock edited by hand).
- **Laboratory → Quantities** (`crates/interface/src/driver/panel/quantities.rs`), on a row of
  its own under the shelf. Summary first (recipe, revision, what recomputed, status), then the
  buttons "Delete a module", "Undo delete", "Unload meshes"/"Load meshes", "Count every
  definition"/"Count parts", then one line per definition, marked "changed" when its value
  changed. `lince-interface` now depends on `lince-incremental` (Cargo.lock edited by hand).
- **Driver case** `crates/interface/cases/workspace-030a-quantities.case`, tag `workspace`,
  registered in `BUNDLED`.

No codec entries were needed.

## Which test covers which check

`cargo test -p lince-incremental counts` and `cargo test -p lince-interface quantities`.

| Completion check | Test |
| --- | --- |
| Three housings, two inside a module placed twice: five | `counts::tests::five_housings_through_nesting` (also: the parts recipe lists housing and shade, not the module; every-definition lists the module ×2; areas 7.5 m², volume 0.625 m³) |
| Delete one module placement: count drops by two, nothing else recomputes | `counts::tests::deleting_a_module_placement_drops_two_and_recomputes_nothing_else` (ran exactly `Selected`, `Header`, the housing row and the shade row, the shade row `Unchanged`; no `Tally` and no `Measure` ran; at most 4 memos marked; undo recalls the earlier results without a fresh run) |
| An open mesh reports no volume | `counts::tests::the_cube_is_closed_and_the_box_is_open`, and the shade row in the first test |
| Unload the meshes, read again: unchanged | `counts::tests::unloading_the_meshes_leaves_the_counts` (count queries stay current, revision equal, no count ran; a takeoff that never loaded a mesh counts five) |
| Unknowns stay unknown | `counts::tests::an_unknown_definition_keeps_the_count_open` |
| Scale reaches measures, not counts | `counts::tests::scale_reaches_the_measures_not_the_counts` |
| Selection and cycle refusal | `counts::tests::a_picked_selection_counts_only_its_placements`, `counts::tests::a_document_with_a_cycle_is_refused` |
| Showcase: delete a module, one row changes | `driver::panel::quantities::tests::deleting_a_module_changes_one_row`, case `workspace_030a_quantities` |

## Not done, unverified, limits

- **Nothing compiled or run.** Least sure: the hand-edited Cargo.lock entries (CI runs
  `--locked`), the closure that calls `self.row` inside `Takeoff::sync`'s `map`, and the exact
  float equalities in the tests (areas are exact in binary; volumes are compared within 1e-12).
- The showcase counts fixture B49 in its own document. Counting the live stage 030 room
  (World model placements in the Topology panel) needs those placements in the one store's
  model document with their definitions; the `Takeoff` API takes any `Document` once they are.
- Meshes are given to the takeoff by the caller (`load_mesh`); a definition does not yet name
  its representation in the document. Frame units are not applied to measures; only uniform
  pose scale is.
- "Nothing else recomputes": every line of the edited selection re-runs its cheap fold (the
  unchanged ones cut off as `Unchanged`); no definition tally and no mesh measure runs.
- Exact measures (stage 063) are to come through the same `Row`.
- The card's handoff line and boxes are the owner's to fill in the `.lingua`.
