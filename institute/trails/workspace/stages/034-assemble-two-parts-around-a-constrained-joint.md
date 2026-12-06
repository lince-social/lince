# Stage 034 — handoff note (agent, 2026-12-05)

Notes beside `034-assemble-two-parts-around-a-constrained-joint.lingua`, which agents do not edit.
Branch `stage-034`, cut from `origin/stage-030` (its stage checks passed), with `origin/main` and
`origin/stage-codec-placement` merged in: the placement record (ops 40/41) and the codec registry
come from that branch, which is not on main yet. **Nothing here was compiled or run by the agent**
(the swarm's rule): the code, its unit tests and the driver case wait for CI and the manager's
run. The stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| The one least-squares core (D10.5) | `crates/scene/src/lsq.rs` | Dense matrices; numeric rank by elimination with partial pivoting on rows scaled to their largest entry; a square solve; damped Gauss–Newton (Levenberg–Marquardt) with a central-difference Jacobian, box bounds clamped after each step, a bounded iteration count and a residual tolerance; structural analysis first (the Jacobian's pattern, a maximum matching by augmenting paths, the over-determined block of the Dulmage–Mendelsohn decomposition); the smallest dependent set of equation groups (by size, preferring the relation just added; reduced one by one past 4,096 subsets). Stage 037's inverse kinematics is meant to solve on it too. |
| Relations and joints (11.T01a, D11.6) | `crates/scene/src/doc/relation.rs` | A placement's `relations` to its frame parent: each a named `Relation` with a local port on the part, a port on the parent, a `Motion` (fixed, revolute, prismatic, coincident, concentric, parallel, distance, angle), a value (a joint's coordinate in radians or frame units, a distance, an angle), optional `Limits` (joints only) and its `Writer` (author, rig, simulation: one writer). `solve` gives a part's pose in its parent's frame from its relations on the core (six coordinates from where it stands); `freedom` is six less the rank; `residual` says whether they hold. `diagnose` names, before anything is accepted: incompatible relations (bad limits, values, ports, scale, units, names, a missing or own part), loops (a relation to a part other than the frame parent: the path through the frame tree), a coordinate past its limits, and over-constraint with the smallest conflicting set. `pose`, `add`, `edit` give the ops (one `Relate`, then the `Move` to the solved pose) or the diagnostic. Fixture: `arm_mechanism` (B41's small nonhuman chain: Base, Arm on the revolute Shoulder a quarter turn either way, Carriage held on the arm's rail by Rail, Stop, Key). |
| The document | `crates/scene/src/doc.rs`, `doc/field.rs` | `Placement::relations`; `DocOp::Relate { slot, from, to }` with its guarded inverse; `Field::Relations(slot)`. `Relate` and `Document::validate` refuse what `diagnose` refuses; a part held by relations keeps its frame parent (`Reparent` refused). A relate reads the part's relations, parent, pose and the parts its relations name. |
| The one store | `crates/journal/src/model/codec.rs`, `tree.rs`, `delegation.rs` | Codecs of `Motion`, the joint writer, `Limits`, `Relation`. **Numbers taken:** placement-record flag **bit 6** (relations; bit 5 is stage 028's wall), op tag **50** (`Relate`), field tag **20** (`Relations`), placement leaf column **20**. A delegated copy of a placement carries no relations. |
| Laboratory showcase | `crates/interface/src/driver/joint.rs`, `driver/bench_castle.rs` | The Castle "Constrained joint" (store kind `workspace.joint`; also a button on its own row of the Laboratory panel). Its store lives in `<data>/workspace-joint/<item id>` (`bench_castle::install` gives the data directory from `window.rs`). Rows: the joint's coordinate, motion, limits and writer; each part's relations and free motions; the store's revision and log length; the field "Shoulder angle (degrees)"; "Pose shoulder", "Pose shoulder to its upper limit", "Reopen assembly", "Close a loop", "Add an incompatible relation", "Add one relation too many"; the check line. `bench_castle` is a small reusable Castle over a bench on the one store, for the stages after this one. |
| Driver case | `crates/interface/cases/workspace-034-constrained-joint.case`, in `BUNDLED`, tag `workspace` | The replay below. Pictures `workspace-034-joint`, `workspace-034-at-limit`, `workspace-034-loop`, `workspace-034-too-many`. |

## Completion checks and what covers them

| Check | Covered by |
| --- | --- |
| 1. Pose the joint to a known limit and reopen the assembly | `relation::tests::a_joint_posed_to_its_limit_moves_its_part_and_past_it_is_refused`; `journal::model::tests::a_joint_posed_to_its_limit_reopens_at_it_and_refused_relations_change_nothing` (one edit, reopened from the log and from a snapshot: same document and revision, the coordinate exactly the limit, the writer the author, the carriage at (0, 0.2, 0.1) m); `joint::tests::the_shoulder_posed_to_its_limit_reopens_there`; case steps 2–3 |
| 1. A diagnostic for an unsupported loop or incompatible relation | `relation::tests::a_loop_and_an_incompatible_relation_are_named_before_acceptance` (the loop Carriage → Arm → Base → Carriage; limits that do not hold together; the store's own `Relate` check refuses the hand-made edit and leaves the document unchanged); the journal test (nothing reaches the log); `joint::tests`; case steps 4–5 |
| 2. One relation too many names the smallest conflicting set | `relation::tests::one_relation_too_many_names_the_smallest_conflicting_set` (a pin beside the rail, stop and key: "Rail, Pin", two repeated equations, of four relations; a weld beside the shoulder: two); `lsq::tests::the_smallest_dependent_set_prefers_the_focus`, `the_overdetermined_block_holds_the_redundant_equations`; `joint::tests::one_relation_too_many_names_the_smallest_set`; case step 6 |

Also: `relation::tests::mates_leave_their_free_motions_and_solve_from_afar` (a rail alone leaves two
motions; a part moved off its rail is solved back by its mates), `the_core_sees_a_joint_as_six_independent_equations`,
`lsq::tests` (rank, the square solve, Gauss–Newton with and without bounds, the matching),
`codec::tests::relations_read_back` (bit 6, tag 50, field tag 20, every motion and writer, an empty
bit 6 refused), and the codec-placement test now refuses bit 7 where it refused 5.

## Replay

```sh
cargo test --locked -p lince-scene lsq relation
cargo test --locked -p lince-journal relations a_joint_posed
cargo test --locked -p lince-interface driver::joint
lince-interface drive crates/interface/cases/workspace-034-constrained-joint.case
```

In the program: place **Constrained joint** (store, or the Laboratory panel). Expected:

1. "Opened the store." The coordinates line reads "Shoulder · revolute: turns about the port's z
   axis by its coordinate · at 0° · limits -90° to 90° · written by the author"; the parts line
   "Base: 0 relations, 6 free motions · Arm: 1 relation, 0 free motions · Carriage: 3 relations, 0
   free motions · every relation holds".
2. **Pose shoulder to its upper limit**: "Posed Shoulder to 90° (its upper limit) · the carriage
   stands at (0, 0.2, 0.1) m".
3. **Reopen assembly**: "Reopened from the store: Shoulder at 90° · the same revision and poses".
4. 120 in the field, **Pose shoulder**: "Refused before acceptance · Outside its limits: Shoulder on
   Arm takes -90° to 90°, not 120°."
5. **Close a loop**: "… Unsupported loop: Tie on Carriage closes Carriage → Arm → Base →
   Carriage." **Add an incompatible relation**: "… Incompatible relation: Hinge 2 on Arm: its
   lower limit is above its upper."
6. **Add one relation too many**: "… Over-constrained: Rail, Pin on Carriage repeat 2 equations;
   the smallest conflicting set of its 4 relations."

Observed: not run.

## Remaining limits

- **Loops.** Relations name the part's frame parent only, so an assembly is a tree solved parents
  first; any closed loop is diagnosed, not solved. 11.P02's declared closed-loop subset is later
  work.
- **Over-constraint is rank-based at the current pose**: a consistent redundancy (a pin that agrees
  with the rail) is refused like a conflicting one. A configuration where a mate degenerates (an
  angle about an axis perpendicular to it) can change the rank; the solve starts where the part
  stands and does not search for a global solution.
- **Smallest set**: the smallest by count among at most 4,096 subsets, preferring the relation just
  added; past that an irreducible set (none of its relations can be dropped), not always the
  smallest.
- **Units**: lengths are in the parent frame's unit; a related part whose own frame declares a unit
  other than its parent's is refused. Scaled related parts are refused.
- **No native relation editor yet**: the showcase proposes fixed relations; a general picker of
  ports and motions on the canvas, swing–twist limits and coupled joints (D11.4) are stages 037 and
  later. The mesh copy groups of stage 030 are not used by the joint (the parts are plain
  definitions).
- **Measured budgets**: none recorded; solves are a few 6×6 iterations per part.
- Completion boxes and the handoff line on the card are the owner's to fill in the `.lingua`.

## Least sure to compile

- `crates/scene/src/lsq.rs`: the combination enumeration in `smallest_dependent` (`find` with an
  `Option` comparison), the fold tuples in `rank` and `solve_linear`.
- `crates/scene/src/doc/relation.rs`: `path`'s `find(|(_, s)| other.contains(*s))`; the let-chains in
  `diagnose`; `Diagnostic::describe`'s `set.join(", ")` over `Arc<str>`.
- `crates/interface/src/driver/bench_castle.rs`: the closure handed to `w.add_item` (its argument
  types inferred as in `lab_form`), `Bench: Send` for `ModelStore` inside a job.
- `crates/journal/src/model/tree.rs`: the four-way `zip` destructuring in `get_leaf`.
