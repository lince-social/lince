# Stage 062 — handoff note (agent, 2026-12-05)

Notes beside `062-finish-an-exact-part-inside-an-assembly.lingua`, which agents do not edit.
Branch `stage-062`, cut from `stage-034`; stage 060 (`origin/stage-060`) is already on main and in
that base, so its merge was empty. **Nothing here was compiled or run by the agent**; the stage is
not passed.

## The kernel question

Stage 059 chose no geometry kernel and no CAD worker runs on this base (stage 060's note says so).
This stage therefore brings its own small **exact adapter** for one class of part, behind stage
060's correspondence contract (`cad_history::trace` over per-operation face maps): a block, a
straight sweep of its section, one edge finish of its four vertical edges (fillet or chamfer), a
shell open at the top and a linear pattern of through holes. Every measure is a closed form, so it
is exact, not tessellated. A real B-rep kernel replaces `evaluate` later behind the same `Solid`
and face maps.

## What was built

| Part | Where | What |
| --- | --- | --- |
| The history on the store | `crates/scene/src/doc/finish.rs`; `doc.rs`, `doc/field.rs` | `Feature` (block, sweep, fillet, chamfer, shell, pattern), `Anchor` (a relation's port on a block face 1–6), `Shape`; `Placement::shape`; `DocOp::Shape { slot, from, to }` with its inverse; `Field::Shape`. Static bounds (one block first, positive finite lengths, counts) are checked by the store. |
| Codec | `crates/journal/src/model/codec.rs`, `tree.rs`, `delegation.rs` | **Numbers taken:** placement-record flag **bit 7** (shape; bit 6 is stage 034's relations, bit 5 stage 028's wall), op tag **51**, field tag **21**, placement leaf column **21**. A delegated copy carries the shape without anchors. |
| The exact adapter | `crates/world/src/exact_finish.rs` | `evaluate` → `Solid` (size, sweep, edge finish, shell, holes, faces, one face map per operation); exact `volume`, `centroid_height` (density unknown: no mass, D10.9), `face_centre`, `correspondence` (stage 060's `trace`); named `Failure`s (a round at least half the section, walls that leave no cavity, overlapping or escaping holes, a second edge finish, order rules). `reshape` makes the edit: one `Shape` op, and when an anchored face's centre moved, the relation's port moved and the part solved again (stage 034's `relation::edit`); a failed history or a mate whose face is not exact afterwards is refused before any op. `stack_up`: worst case and root-sum-square (D10.9). Fixture `finished_mechanism`: stage 034's arm mechanism, the arm a 400 × 50 × 30 mm bar with 5 mm rounds, its shoulder on the bottom face. |
| Interference (D10.7) | `crates/world/src/interference.rs` | Bodies from solids (upright, translated). Broad phase: a median-split BVH of the boxes grown by half the clearance. Narrow: the distance of the tessellations (rounds as inscribed chords) with both deflections as an interval that holds the exact distance; the kernel (`exact_distance`: convex cores grown by their rounds, exact) is asked only when the interval straddles the clearance, and counted. Fixture `two_hundred`: 200 rounded parts, 20 × 10, the first three columns and two rows touching. |
| Laboratory showcase | `crates/interface/src/driver/finish.rs` | The Castle "Exact finish" (store kind `workspace.finish`; a button on the Laboratory panel's assembly row), over stage 034's bench Castle, its store in `<data>/workspace-finish/<item id>`. Rows: the arm's measures; the mate's face, whether the joint holds and a tolerance stack; the interference result; the store. Field "Fillet radius (mm)"; "Apply fillet", "Apply an invalid fillet", "Reopen assembly", "Check 200 parts". |
| Driver case | `crates/interface/cases/workspace-062-exact-finish.case`, in `BUNDLED`, tag `workspace` | Pictures `workspace-062-finish`, `-reopened`, `-interference`. |

## Completion checks and what covers them

| Check | Covered by |
| --- | --- |
| 1. Edit one supported finish and reopen; its dimension and mate correspondence | `exact_finish::tests::a_finish_edit_keeps_its_mate_and_a_failure_changes_nothing` (8 mm round: one op, the shoulder's face exact, the joint still holding; a sweep moves the port and re-solves); `finishes_evaluate_to_exact_volumes` (closed forms checked against independent formulas); `faces_are_traced_through_the_history`; `journal::model::tests::an_edited_finish_reopens_with_its_history_and_its_mate` (log and snapshot); `finish::tests::a_finish_is_edited_reopened_and_a_failure_is_named`; case |
| 1. A failed operation on an independently specified invalid case | `exact_finish::tests::invalid_finishes_fail_with_their_measures` (30 mm round on a 50 mm bar, a 30 mm shell, overlapping holes, two edge finishes); the mate whose face a shell removes is refused; the store refuses a history with two blocks; Castle test and case (store unchanged) |
| 2. In 200 parts only straddling pairs reach the kernel | `interference::tests::only_straddling_pairs_reach_the_kernel` (BVH candidates 44 = brute force over all 19,900 pairs; kernel calls 4 = the brute-force count of straddling intervals; pairs outside the broad phase are farther than the clearance; a finer tessellation needs no kernel call); `the_interval_holds_the_exact_distance`; Castle test; case |

Also `finish::tests::a_history_starts_with_one_block_and_keeps_its_bounds` (scene) and the codec
round trip of every feature (`codec::tests::relations_read_back`, extended).

## Replay

```sh
cargo test --locked -p lince-scene finish
cargo test --locked -p lince-world exact_finish interference
cargo test --locked -p lince-journal an_edited_finish relations_read_back
cargo test --locked -p lince-interface driver::finish
lince-interface drive crates/interface/cases/workspace-062-exact-finish.case
```

Place **Exact finish**: "Arm: block 400 × 50 × 30 mm · fillet 5 mm · volume 599.356 cm³ · …".
8 in the field, **Apply fillet**: "Fillet 8 mm accepted · volume … · Shoulder on the bottom face,
exact". **Reopen assembly**: "Reopened: fillet 8 mm, its mate and its joint as accepted". **Apply an
invalid fillet**: "Failed before acceptance · Feature 2 (fillet) failed: 30 mm must be under half
the 50 mm section's narrower side, 25 mm · the accepted history stands". **Check 200 parts**: "200
parts · 44 candidate pairs from the BVH · 4 asked the kernel (their intervals straddle 20 mm) · 44
closer than the clearance". Observed: not run.

## Remaining limits

- Not a general kernel: one block-based class of part; sweeps are straight, the edge finish takes
  all four vertical edges at once, patterns are linear holes in the floor; no loft, no variable
  fillet, no STEP. Faces of later features are anchored only through their block faces.
- Interference treats bodies as upright and translated (no rotated parts); the jointed arm of the
  showcase is not itself in the 200-part check, which uses its own fixture.
- Tolerance stack-up is a function and one fixed chain on the Castle; ISO 286 presets are not built.
- No cancellation, worker or crash isolation: evaluation is closed-form and immediate; stage 060's
  feature-prefix cache is not needed by it and not used.
- No measured budgets. Completion boxes and the card's handoff are the owner's.

## Least sure to compile

- `crates/world/src/interference.rs`: `Tree::split`'s recursion over `&mut [usize]` with the
  `if let [only] = items` pattern before `items.sort_by`; `edges` (`zip` with `cycle().skip(1)`)
  returning `impl Iterator + '_`.
- `crates/world/src/exact_finish.rs`: the or-pattern `Feature::Fillet { radius: r } |
  Feature::Chamfer { distance: r }` on `*feature`; the let-chain in `reshape`.
- `crates/journal/src/model/tree.rs`: the five-way `zip` destructuring in `get_leaf`.
