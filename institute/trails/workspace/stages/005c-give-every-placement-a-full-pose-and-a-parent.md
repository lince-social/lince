# Stage 005c — handoff note (agent, 2026-12-05)

Notes beside `005c-give-every-placement-a-full-pose-and-a-parent.lingua`, which agents do not
edit. Branch `stage-005c`, cut from `stage-005b` with `main` merged (stages 005a, 012a, 018,
058a). **Nothing here was compiled or run by the agent**: the code, the tests and the case wait
for CI and the manager's run. The stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Kinds of identity | `crates/scene/src/ids.rs` | `DocumentId`, `ObjectId`, `RevisionId`, `SlotId`, `OccurrenceId`, `RecordId`, and the other kinds R0120 lists, each a distinct type over a `Pid`'s 16 bytes (D02.2, M2.R1) |
| Pose | `crates/scene/src/doc/pose.rs` | `Pose`: a `WorldPos` (64-bit cell, `f64` offset, in metres of the parent frame), the typed decimals as provenance, an `f64` unit quaternion and a uniform scale; composition, rotation helpers, degrees to and from a quaternion (D02.3, M3.R1, M3.R3) |
| Document | `crates/scene/src/doc.rs` | Every id typed. `Placement` has a `pose`, a frame `parent` (another placement), a Record and local `overrides` by slot path. `Definition` has `slots` (`Slot`: a definition, a pose, a parent slot): an assembly is a definition. Composition is acyclic, at most 16 levels and 65,536 occurrences; frame parents at most 16 levels, no cycle; a placement that is a frame parent cannot be removed. New ops `Reparent` and `Override`; `Move` carries poses. `DocOp::inverse` and `inverses` give the undo of an op from the op alone (no copy of the document) |
| Occurrences | `crates/scene/src/doc/nest.rs` | `Occurrence` (a placement and a slot path), `Document::resolve` (definition, own pose, pose in the root frame, overridden), `Document::frame`, `Document::occurrences`; `Occurrences` interns paths as dense 32-bit rows, a parent row and a slot giving a row (M2.R2, M2.R3) |
| The assembly | `crates/scene/src/doc/example.rs` | `bracket_assembly()`: "Bracket" and "Screw"; "Bracket assembly" holds the bracket and, parented to its slot, the screw 4 cm above it turned 90° about X; placed twice, 0.5 m apart |
| Store encoding | `crates/journal/src/model/codec.rs`, `tree.rs` | Codecs for the kinds, `Pose` (rotation and scale written only when not the identity's, so a translation stays small), `Slot`, `Override`. Ops are written with new tags 8 to 14; stage 005b's tags 1 to 5 are still read. Placement leaves gain columns 6 to 10 (cells, rotations, scales, parents, overrides), definition leaves column 8 (slots); a leaf without them reads as before |
| Import | `crates/store/src/workspace_scene/import.rs` | The first format's `prefix_ULID` ids become typed ids; every placement is posed in the root frame with no rotation |
| No copy of the desktop scene | `crates/scene/src/op.rs` (`BatchSink::query`, `Query`), `crates/journal/src/service.rs` (`Msg::Query`, `Sender::query`, `scene_copies`), `crates/interface/src/scene_doc/bridge.rs` (`Rows`, `extract`, `ask_rows`), `crates/interface/src/adding.rs` (`SceneFacts`), `crates/interface/src/window.rs` | A command of the Scene document inspector, a drag of a linked item included, no longer asks the journal for a clone of the whole saved scene: the journal runs a query on its thread that takes the rows of the selected and linked items, their Rooms and two of their settings. `scene_copies()` counts every whole-scene clone the journal makes for others (reads, versioned reads, conditional batches' trials). The draft of the first store uses the same rows |
| Laboratory | `crates/workspace/src/scene/assembly.rs`, `crates/workspace/src/scene.rs`, `crates/interface/src/scene_doc/assembly.rs`, `crates/interface/src/scene_doc.rs` | The "Bracket assembly" section of the Scene document inspector, Showoff only, collapsed by default, built with the same `look` controls as the inspector's other sections. "Try the bracket example" also opens the assembly (store `showoff-assembly` in the Program's data directory). Occurrences listed by slot path; the selected one's details, its turn in degrees ("Turn X/Y/Z (°)", "Apply turn to selected occurrence": a local override inside a placement, a move of a placement); "Undo/Redo assembly edit" (the inverse accepted as a new edit); "Reopen the bracket assembly"; "Link selected Room member to this placement" for a placement. Linked, the document names the canvas row and the canvas row gets the setting `scene-document.occurrence` (the document's and the placement's ids): each holds the other's id. Selecting the canvas item selects the placement; selecting the placement selects the canvas item; the lines "Linked canvas item: selected / not selected on the canvas" and "Desktop-scene copies since the link: N" show both. A drag of the item moves the placement as a binary position (not presented as exact) |
| Driver case | `crates/interface/cases/workspace-005c-assembly-pose-and-parent.case`, registered in `BUNDLED`, tag `workspace` | The showcase above, end to end |

## Completion checks and what covers them

| Check | Covered by | Notes |
| --- | --- | --- |
| 1. Assembly of two parts, one turned, placed twice; a local override of one inner part, undo, reopen; both occurrences resolve by slot path | `lince_scene::doc::tests::an_assembly_placed_twice_takes_a_local_override_and_its_undo`; `lince_journal::model::tests::an_assembly_placed_twice_is_overridden_undone_and_reopened` (built by edits on the store, the override reopened after a crash, undone as a new edit, reopened again); `a_snapshot_of_an_assembly_reads_back_with_its_slots_poses_and_overrides`; `scene_doc::assembly::tests::the_screw_of_one_occurrence_turns_locally_undoes_and_reopens`; the driver case | |
| 2. Select the linked canvas item → its placement selected; select the placement → the canvas item selected | `scene_doc::assembly::tests::a_link_takes_the_rows_of_the_selected_room_member_and_follows_its_drag` (the selection asked of the canvas); the driver case (both directions, through the Stage's selection events) | The case selects the Gravity note to clear the bracket's selection |
| 3. Drag the linked item for ten seconds: desktop-scene copies stay at zero, frames on time | The driver case (a drag back and forth, then "Desktop-scene copies since the link: 0") | The case's drag does not last ten seconds, and frames on time are not measured here: that is the manager's run on the Park session |

Other tests: `doc::tests::cycles_and_bounds_are_refused`, `occurrences_intern_as_rows_and_read_back`,
`every_op_returns_the_inverse_that_restores_the_document` (now with a turn and a frame parent),
`pose::tests::*`, `ids::tests::*`, the codec's round trips (including a stage-005b move read back),
and 005b's tests moved to the typed ids and poses.

## Design items

- **D02.2 Identity** — the kinds are distinct types over the 16 bytes; text ids only at the edges
  (the inspector's slot-path keys, the canvas binding of the first store). An occurrence is a
  placement and a slot path, interned as rows. *Not done:* a definition's revision computed once
  and pins stored by index (the first store still pins by text; the one store keys a definition by
  a digest of its pin on import).
- **D02.3 Pose and nesting** — in code on the one store: full rigid pose with a uniform scale and a
  frame parent for placements and slots; definitions with slots; local overrides by slot path.
  The first store has neither and is unchanged.
- **M2.R1, R2, R3, R6** — in code for model documents. **M3.R1** — poses only; a frame's unit
  (metres per unit) is fixed at one metre for model documents, and poses made here use cell zero.
  **M3.R4** — 16 levels enforced; the error budget per level is not measured.

## Not done (02.T13 remains open)

- The first store is not retired: the inspector's Save, Open, accepted edits, measurements and
  library still run on `nucleus::canvas::scene` and `store::workspace_scene`, so the stage 002 to
  005 replays (`workspace-scene-saved`, `-reopened`, `-bracket-example`, `-definition-import`)
  run as before. The bracket example keeps its first-store draft beside the assembly for that
  reason.
- The fixed caps of 64 parts and 128 placements of the first store stay.
- Scene placements are not drawn from the one store; the assembly has no picture on the canvas.
- The link follows translation only: the canvas item does not turn with the placement, and the
  assembly's link binds no Record.
- A link names one canvas item per document; when the draft and the assembly link different
  items, only the assembly's is watched for drags.

## Unverified

Everything compiles only in CI. Places I am least sure of:

- `crates/journal/src/model/tree.rs`: inference of `R` from `&BTreeMap<R::Key, R>` in
  `Node::hash` and `load_rows`; the `each_or` closures and `get_slots` passed as
  `impl Fn(&mut Reader<'_>) -> Decoded<T>`.
- `crates/scene/src/doc/nest.rs`: `binary_search_by(|o| o.path.as_slice().cmp(path))`.
- `crates/interface/src/scene_doc/bridge.rs`: `ask_rows` boxing the closure as
  `Box<dyn FnOnce(&Scene) + Send>`, and `&mut SharedSink` coerced to `&mut dyn BatchSink`.
- `crates/interface/src/scene_doc.rs`: borrows in `Command::Select` (the draft's link read while
  `accepted` is invalidated).
- The driver case has not been run: whether `click group "Bracket"` and `click group "Gravity"`
  select those notes in edit mode, and whether every control of the open section is on the
  1920 × 2000 output.
- `scene_doc::assembly` tests check that the copies line shows, not that it reads zero, since
  other tests of the process may read a journal meanwhile.
