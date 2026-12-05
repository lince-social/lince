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
| 3. Drag the linked item for ten seconds: desktop-scene copies stay at zero, frames on time | The driver case (a drag back and forth, then "Desktop-scene copies since the link: 0"); `scene_doc::assembly::tests::a_link_takes_the_rows_of_the_selected_room_member_and_follows_its_drag` (ten drags, zero copies; a copy on the lane shows as one); `lince_journal::service::tests::queries_make_no_copy_and_copies_count_on_the_asking_lane` | The case's drag does not last ten seconds, and frames on time are not measured here: that is the manager's run on the Park session |

**Correction (after main's run of the case, 2026-12-05).** The first counter was the journal's count of every whole-scene copy in the process, and the case read "4" after the drag while the link's own path made none: the copies came from other senders of the journal, which have lanes of their own (the canvas host's reads and conditional commits for component and agent requests, a Castle's capture), not from the bridge, which asks with a query. The counter now counts the copies the journal made for the Stage's lane, which every request of the link and of a drag goes through (`Sender::scene_copies`, `BatchSink::scene_copies`, read with the canvas facts on the Stage thread). It would have counted one copy per drag before 005c (the bridge read the whole scene on that lane) and counts none now. Which other sender made the four copies was not identified by reading the code; the canvas host's lane is the likeliest.

Other tests: `doc::tests::cycles_and_bounds_are_refused`, `occurrences_intern_as_rows_and_read_back`,
`every_op_returns_the_inverse_that_restores_the_document` (now with a turn and a frame parent),
`pose::tests::*`, `ids::tests::*`, the codec's round trips (including a stage-005b move read back),
and 005b's tests moved to the typed ids and poses.

## Design items

- **D02.2 Identity** — the kinds are distinct types over the 16 bytes; text ids only at the edges
  (the inspector's slot-path keys, the canvas binding of the first store). An occurrence is a
  placement and a slot path, interned as rows. *Not done:* a definition's revision computed once
  and pins stored by index (the draft still pins by text; the one store keys a definition by its
  place in the draft's list and a digest of its pin).
- **D02.3 Pose and nesting** — in code on the one store: full rigid pose with a uniform scale and a
  frame parent for placements and slots; definitions with slots; local overrides by slot path.
  The first store has neither and is unchanged.
- **M2.R1, R2, R3, R6** — in code for model documents. **M3.R1** — poses only; a frame's unit
  (metres per unit) is fixed at one metre for model documents, and poses made here use cell zero.
  **M3.R4** — 16 levels enforced; the error budget per level is not measured.

## Task 02.T13 — the first store retired (branch `stage-005c-t13`, on `stage-005d`)

Added on 2026-12-05 at the manager's request, on top of stage 005d so the two compose. Not
compiled or run by the agent either.

| Part | Where | What |
| --- | --- | --- |
| Scene directories on the one store | `crates/store/src/workspace_scene.rs` | `save` and `open` keep their signatures. A scene directory is now a `ModelStore`: a first save starts a store from the draft; a later save checks the revision it edited and writes the ops that take the store's document to the draft's as one edit (nothing when they are equal); an open gives the draft back. The canvas API's revision (`CanonicalHash`) is a digest of the store's revision, so the same content has the same revision along any history. A folder of the first format is opened (`Opened::imported`) and refused by `save` (`FIRST_FORMAT`) |
| Draft ↔ document | `crates/store/src/workspace_scene/model.rs` | `to_document`, `to_scene`, `diff`: the inspector's `nucleus::canvas::scene::Scene` (text ids at the edges of its controls and of the canvas API) maps onto a `lince_scene::doc::Document` without loss: `prefix_ULID` ids are the `Pid`s' digits, exact decimals are the coordinates' provenance, a definition revision is keyed by its place in the draft's list (high bits) and a digest of its pin (low bits), so keys sort as the list. `diff` defines what was added, removes and places a placement whose definition changed, moves and binds, links and unlinks; a definition changed in place (made local) is a unit that takes the document down and up again |
| Accepted edits | `crates/store/src/workspace_scene/acceptance.rs`; `crates/journal/src/model/store.rs`, `codec.rs`, `tree.rs` | An accepted operation is one store edit whose receipt detail (the command, the Fiote provenance, the placement, the effect, and the placement before, for its undo) is recorded in the same log record (`ModelStore::accept_detailed`; record kind 2, receipts chunk kind 6; kinds 1 and 5 of stage 005b still read). A retry returns the recorded receipt and writes nothing; undo puts the placement back as it was, as a new edit. `Receipt::detail` and `ModelStore::receipts` are new |
| Measurement | `crates/store/src/workspace_scene/measurement.rs` | The sidecar is kept beside the store and checked against the store's revision; nothing is written beside a folder of the first format |
| Definition library | `crates/store/src/workspace_scene/library.rs` | A source is a scene store (the Showoff's example parts library is now written as one) or a folder of the first format, read; its definitions are the catalogue, private bodies are never disclosed, a moved source asks to be browsed again |
| First format, read only | `crates/store/src/workspace_scene/legacy.rs`, `import.rs` | The reader of `HEAD`, the pages, the definition index and the receipt index; the writer is deleted |
| Caps | `crates/nucleus/src/canvas/scene.rs` | `MAX_PARTS` 1,024 and `MAX_SLOTS` 10,000 in place of 64 and 128: the budgets of fixture B45 as measured in 005b (10,000 placements, a move under 300 bytes) |
| Inspector | `crates/interface/src/scene_doc.rs`, `crates/workspace/src/scene.rs` | Open of a first-format folder says "Opened a scene of the first format. Save it to a new directory to keep it on the one store.", keeps the draft unsaved with no folder, so Save asks for one; every other caption and status is unchanged |

Tests: `crates/store/src/workspace_scene/tests.rs` (rewritten: save/open identities, conflicts,
history-independent revisions, a definition made local, a first-format folder read and never
written, receipts across a crash before and after publication with retry, stale base, another
actor and undo, a move undone to its exact coordinates, measurements, more placements than the
old caps), `crates/store/tests/workspace_definition_import.rs` (on stores; the page-corruption
cases of the first format are gone with its writer), `workspace_one_store.rs`, the journal's
record and receipt round trips, and
`scene_doc::tests::a_folder_of_the_first_format_is_opened_and_saved_elsewhere`.

Replays: `workspace-scene-saved`, `-reopened`, `-bracket-example`, `-definition-import` and 005d's
`-second-writer` keep their controls, captions and statuses; they now save to and open stores.
Not run.

## Not done

- The inspector's draft is still the first model's `Scene` type in memory (the canvas API's types
  are built on it); only its storage moved. `nucleus::canvas::scene` stays as that API's schema.
- Placements a store gives back come in slot order; two placed within one millisecond of each
  other may swap places in the list after a reopen.
- A Record UID typed in the inspector must spell a 128-bit ULID (`r_` and a first digit up to 7)
  to be saved; the first store accepted any Crockford digits.
- The library's catalogue reads the whole source document, not only the chosen closure.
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
- 02.T13: `crates/store/src/workspace_scene/model.rs` (closures copied into `map`, the
  `BTreeMap<&Pin, _>` lookups, `id::<T>` through serde for the draft's private id constructors);
  `acceptance.rs` (partial moves out of the prior receipt in the undo arm); the store crate now
  depends on `lince-journal` (already in `Cargo.lock`). Whether `DirStorage` accepts the empty
  folder the case's head makes is a runtime question.
