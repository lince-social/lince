# Stage 013 — handoff note (agent, 2026-12-05)

Notes beside `013-keep-a-named-selection-through-a-source-edit.lingua`, which agents do not edit.
Branch `stage-013`, cut from `stage-009`, with `main` and `stage-009` merged again. **Nothing was
compiled or run by the agent.** The stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Stored data | `crates/scene/src/doc/support.rs`, `doc.rs`, `doc/field.rs` | `Placement::support: Option<Support>`: the source as edits (`SourceEdit::Reorder`, `Split`) over a base panel, and `NamedSelection`s (name, faces by stable id, `Cardinality` One/Many, revision it resolved at, last pose in the support's frame). `DocOp::Support { slot, from, to }` with its guarded inverse; `Field::Support(slot)` |
| Store | `crates/journal/src/model/codec.rs`, `tree.rs` | Op tag 34 (support edit); a placement with a support is a placement record (ops 40/41) with flag bit 4 (`WITH_SUPPORT`, after bits 0 and 1); Field tag 15; placement leaf column 17, written only by a leaf holding a support, so other leaves keep their bytes |
| Resolution and engine | `crates/journal/src/model/selections.rs` (+ `selections/tests.rs`) | Replays a source with `lince-incremental`'s mesh operators (each returns its `ElementMap`); resolves a selection through the maps composed from its revision (D04.3: correspondence from the map, no heuristic). Split of a one-face selection, removed, ambiguous or absent face: unresolved, record untouched, candidates sorted nearest the last pose; repair is an explicit edit (`repair`). `Selections` wraps `lince_incremental::Engine` (inputs: each support's edits and each selection's record, fed from store change sets with `follow`), so a source edit marks only that source and its selections. Fixture `panels()` |
| Dependency | `crates/journal/Cargo.toml`, `Cargo.lock` | `lince-journal` now depends on `lince-incremental` (hand-edited lock entry) |
| Laboratory | `crates/workspace/src/scene/named_selection.rs`, `scene.rs`; `crates/interface/src/scene_doc/named_selection.rs`, `scene_doc.rs` | "Named selection" in the Scene document inspector, Showoff only, collapsed by default, built with the same `look` controls as its neighbours. Store `showoff-panels` in the Program's data directory (`panels()`). Controls: "Open the two panels", "Reopen the panels", fields "Picked triangle of Panel A" (7) and "Selection name" (Handle face) with "Name the picked face", "Reorder the source of Panel A", one button per named selection, "Split the selected face in its source" (resolved selections only), "Repair onto face N (nearest the last pose)" per candidate, "Undo/Redo selection edit". Lines: "Panels: 2 supports · revision …", "Panel A source: revision r · n faces", "{name} on {panel}: {state}", "State: …", "Last pose (m) … in Panel A · … in the root frame", and "What recomputed: …" (the engine's log for the last command that recomputed anything, plus the selections kept without recomputing). The store's change sets feed the engine (`Selections::follow`) |
| Driver case | `crates/interface/cases/workspace-013-named-selection.case`, `BUNDLED` in `crates/interface/src/driver/suite.rs`, tag `workspace` | The showcase end to end, snapshot `workspace-013-repaired` |

Stage 022's `Fate`/`FaceId` is the same face-correspondence idea; nothing was copied from it — the
012a `ElementMap`/`Change` is used instead.

## Completion check → tests (`cargo test -p lince-journal model::selections`, `-p lince-scene doc::support`)

- Harmless reorder: `a_harmless_reorder_shows_the_same_selection_and_recomputes_only_its_support`
  (face 7 stays face 7, moves from triangle 7 to 9; log = Source(A) ran, both A selections ran
  unchanged; panel B not recomputed; 3 memos marked; same after reopen).
- Ambiguous split + repair from last pose:
  `an_ambiguous_split_is_detected_and_repair_is_offered_from_the_last_pose` (candidates 12, 13,
  14 with 12 first; record still face 7 / revision 0; the band follows into all pieces; reopened
  unresolved; repair onto 12 is one edit, undone by its inverse).
- Others: refusals, removed/newer records, codec round trips (tag 34, records 40/41 with bit 4, field 15); `model::codec::tests::placement_records_read_back` covers every combination of behaviors, unit and support.
- Through the Program's part: `scene_doc::named_selection::tests::a_named_face_outlasts_a_reorder_and_is_repaired_after_an_ambiguous_split`
  (`cargo test -p lince-interface scene_doc::named_selection`), with the exact lines the case
  expects; `lince_workspace::scene::named_selection::tests::the_named_selection_reads_plainly`.

## Showcase replay

Laboratory → **Showoff workspace** → Edit → **Workspaces** → **Scene document** → **Named
selection** → **Open the two panels** → **Name the picked face** (triangle 7, "Handle face") →
**Reorder the source of Panel A** (expected: "Handle face on Panel A: face 7 · triangle 9" and
"What recomputed: Source of Panel A ran · Handle face ran, unchanged · Upper band ran, unchanged ·
kept: Back face") → **Split the selected face in its source** (expected: needs repair, ambiguous
split, last pose -0.467, 0.267, 0 in Panel A; Upper band follows into 8 faces) → **Repair onto
face 12 (nearest the last pose)** → **Reopen the panels**. Replay:
`crates/interface/cases/workspace-013-named-selection.case` through
`cargo xtask workspace showcase <new-directory>`. **Not run.**

## Not done

- **Not compiled, not run, not measured.** The case has not been run: whether the opened section
  fits the 1920 × 2000 output, and the exact millimetre text of the last poses, are unchecked.
- The panels are model placements; nothing is drawn in the World, and a pick is a typed triangle
  index standing for what a viewport pick would return.
- Faces are triangles with stable ids; "supported sites" other than faces are not supported.
  Geometry is a generated base panel replayed from stored edits, not stored mesh content.
- One field per support: concurrent edits of two selections on one support conflict.
- Unsure to compile: `Content for Value` (`slot.0.0`, `encode` of `Vec<SourceEdit>`), the
  `match change` arms moving `targets` in `resolve`, the column-12 `placed.clone()` change in
  `tree.rs`, the hand-written `Cargo.lock` line, `Selections::feed`'s `unwrap_or_default()` on
  `Option<&[NamedSelection]>`; in `scene_doc/named_selection.rs`, the disjoint borrows of
  `s.store`, `s.selections`, `s.changes` and `s.recomputed` in `refresh`, and the `find`
  patterns over `&&(SlotId, Text, Resolution)`.
