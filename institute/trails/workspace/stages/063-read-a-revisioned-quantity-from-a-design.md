# Stage 063 — handoff note (agent, 2026-12-05)

Notes beside `063-read-a-revisioned-quantity-from-a-design.lingua`, which agents do not edit.
Branch `stage-063`, cut from `stage-062` with `stage-030a` and main merged in (the two conflicts in
`canvas_host/topology.rs` and `topology/controls.rs` were order only; main's order kept).
**Nothing here was compiled or run by the agent**; the stage is not passed.

## What was built

D11.7 step two: exact measures from stage 062's kernel reach stage 030a's takeoff rows. There is
still one engine (stage 012a), one takeoff (`counts::Takeoff`) and one kernel (stage 062's
`exact_finish::evaluate`); nothing was duplicated.

| Part | Where | What |
| --- | --- | --- |
| Exact rows | `crates/incremental/src/counts.rs` | Input `Field::Exact(def)` → `Value::Exact(Exact)` (`Solid { history, solid }`, `Failed { history, why }`, `Ambiguous(histories)`). `Row` gains `length` (unit `m`, `LENGTH_UNIT`) and `provenance` (`Unmeasured`, `Mesh` = `mesh-measured`, `Exact(history digest)` = `exact`). A row with an exact measure reads no mesh. `Multiplicity` gains `length_factor` (Σ scale). `Missing` gains `NotExact` (a mesh gives no exact length), `Ambiguous`, `KernelFailed`. The header's revision now also binds the exact inputs of the lines it lists. |
| Kernel path | `Takeoff::sync_exact(doc, pick, kernel)` | The kernel is `Kernel<'_> = &dyn Fn(&Shape) -> Result<ExactSolid, String>`; `lince-incremental` does not depend on `lince-world`. A definition's history is the one its document placements carry (stage 062's `Placement::shape`); nested slot occurrences and shapeless placements share it. Each history is asked once (`history_digest` over the features; results cached, at most 256), so adding a placement of a measured history asks the kernel nothing (`take_kernel_calls`). `sync` (no kernel) removes the exact inputs again. |
| Repair | `counts::Repair`, `Table::repair` | `Gone(slot)` for a picked placement no longer in the document (before, it was skipped in silence); `Ambiguous { definition, placements }` when placements of one definition carry different histories; `Failed { definition, why }` with the kernel's reason. The line stays listed with its exact count; its measures are unknown with the reason. |
| Revisions | `crates/incremental/src/counts/exact.rs` | `Revisions` keeps takeoffs by revision (oldest first, at most 32): `keep`, `get(revision)`, `latest`, `previous`. `compare(old, new)` gives the lines that differ (`Delta`). |
| Fixture B50 | `counts::exact::door_set` | Contract 11's door/panel/mounting example: four door panels (exact block 900 × 40 × 2100 mm), eight mounting brackets (120 × 40 × 6 mm plate with two 8 mm holes at 60 mm), two on each panel as frame children, and two handle pairs of two handles with no history. `panel_shape`, `panel_of(thickness)`, `bracket_shape`, `panel_placement`. |
| Kernel area | `crates/world/src/exact_finish.rs` | `Solid::area()`: the exact area of every face (closed forms for rounds, chamfers, the shell's inner walls and the holes). `cavity` now shares `Solid::inner`. |
| Laboratory | `crates/interface/src/driver/panel/takeoff.rs`, `panel.rs` | "Exact takeoff", beside "Quantities" on its row. Summary first (recipe, revision, rows, kernel calls, mass unknown, earlier revision), the change since the earlier takeoff, the repair lines; then "Add a panel", "Undo add", "Make one panel 45 mm"/"Repair the panel"; then the lines and the earlier takeoff's lines ("Earlier · …"). Its kernel is `exact_finish::evaluate` with `area()` and `volume()`. |
| Driver case | `crates/interface/cases/workspace-063-exact-takeoff.case`, in `BUNDLED`, tag `workspace` | Pictures `workspace-063-takeoff`, `-added`, `-repair`. |

No codec entries were needed: the takeoff is a derived product; nothing new is stored.

## Completion check and what covers it

| Check | Covered by |
| --- | --- |
| Add one instance, verify the exact count change | `counts::exact::tests::adding_one_instance_changes_the_exact_count_and_keeps_both_takeoffs` (4 → 5 panels; length 3.6 → 4.5 m, area 16.08 → 20.1 m², volume 0.3024 → 0.378 m³ against an independent reference kernel; brackets and handles unchanged; no tally or measure ran; kernel asked 0 times; undo gives the old table back) |
| Inspect both old and new takeoffs | same test (`Revisions::get`, `previous`, `compare` gives the panel line alone); `revisions_keep_the_latest_thirty_two` |
| An ambiguous selection remains visible for repair | `an_ambiguous_selection_stays_listed_for_repair` (one panel 45 mm: count still exact, measures `Ambiguous`, `Repair::Ambiguous` names the four placements, no kernel call; repaired, the earlier table returns; a deleted picked panel is `Repair::Gone`); `a_history_the_kernel_refuses_is_named` |
| Exact measures through the same outputs, nothing double-counted | `scale_reaches_exact_lengths_areas_and_volumes`, `without_a_kernel_the_lines_fall_back_to_meshes`; stage 030a's tests unchanged |
| The kernel's area is exact | `exact_finish::tests::finishes_evaluate_to_exact_areas`; `driver::panel::takeoff::tests::the_kernel_measures_the_fixture_exactly` |
| Showcase | `driver::panel::takeoff::tests::adding_a_panel_keeps_the_earlier_takeoff_and_an_odd_panel_asks_repair`; case `workspace_063_exact_takeoff` |

## Replay

```sh
cargo test --locked -p lince-incremental counts
cargo test --locked -p lince-world exact_finish
cargo test --locked -p lince-interface takeoff quantities
lince-interface drive crates/interface/cases/workspace-063-exact-takeoff.case
```

Laboratory → **Exact takeoff**: "Door panel · 4 ea · length 3.600 m · area 16.080 m² · volume
0.302 m³ · exact". **Add a panel**: "Door panel · 5 ea · length 4.500 m · area 20.100 m² · volume
0.378 m³ · exact", "Changed since the earlier takeoff: Door panel 4 ea → 5 ea", and the earlier
lines below. **Make one panel 45 mm**: "Repair · Door panel: its 5 placements carry different
histories". Observed: not run.

## Remaining limits

- Kept takeoffs live in memory (`Revisions`), not in the store; a reopen starts with the current
  one. Draft output only: nothing becomes an accepted Record (stage 106 and stage 13's work).
- The history sits on placements (stage 062's choice), so a definition's exact measure comes
  from the placements that carry it; a definition placed only inside other definitions has none.
- Length is the overall x extent of an exact part; regions (one face's area) are not selectable
  in a recipe yet. Frame units are not applied to measures (as 030a).
- Mass stays unknown (no material); D10.9's moments are on the kernel's `Solid`, not on the row.
- No manual-input provenance yet; no measured budgets.

## Least sure to compile

- `counts.rs`: the `Row` arm's nested `match` on `cx.input(Field::Exact(..))` with
  `let unknown = Quantity::Unknown;` used as a function; `bring_exact`'s `(1, Some((_, shape)))`
  pattern giving `&&Shape` to `history_digest`; passing a `fn` item as `Kernel<'_>`.
- `panel/takeoff.rs`: the `text` closure `|c: Option<_>| c.map_or_else(|| "none".into(),
  count_text)`.
