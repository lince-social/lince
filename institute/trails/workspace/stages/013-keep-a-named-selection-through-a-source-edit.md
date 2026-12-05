# Stage 013 — handoff note (agent, 2026-12-05)

Notes beside `013-keep-a-named-selection-through-a-source-edit.lingua`, which agents do not edit.
Branch `stage-013`, cut from `stage-009`, with `main` and `stage-009` merged again. **Nothing was
compiled or run by the agent.** The stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Stored data | `crates/scene/src/doc/support.rs`, `doc.rs`, `doc/field.rs` | `Placement::support: Option<Support>`: the source as edits (`SourceEdit::Reorder`, `Split`) over a base panel, and `NamedSelection`s (name, faces by stable id, `Cardinality` One/Many, revision it resolved at, last pose in the support's frame). `DocOp::Support { slot, from, to }` with its guarded inverse; `Field::Support(slot)` |
| Store | `crates/journal/src/model/codec.rs`, `tree.rs` | Op tag 34 (support edit), 35/36 (place/remove a placement with a support); Field tag 15; placement leaf column 17, written only by a leaf holding a support, so other leaves keep their bytes |
| Resolution and engine | `crates/journal/src/model/selections.rs` (+ `selections/tests.rs`) | Replays a source with `lince-incremental`'s mesh operators (each returns its `ElementMap`); resolves a selection through the maps composed from its revision (D04.3: correspondence from the map, no heuristic). Split of a one-face selection, removed, ambiguous or absent face: unresolved, record untouched, candidates sorted nearest the last pose; repair is an explicit edit (`repair`). `Selections` wraps `lince_incremental::Engine` (inputs: each support's edits and each selection's record, fed from store change sets with `follow`), so a source edit marks only that source and its selections. Fixture `panels()` |
| Dependency | `crates/journal/Cargo.toml`, `Cargo.lock` | `lince-journal` now depends on `lince-incremental` (hand-edited lock entry) |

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
- Others: refusals, removed/newer records, codec round trips (tags 34/35/36, field 15).

## Not done

- **No laboratory section, no Showoff entry, no driver case** (`workspace-013-named-selection.case`
  not written, nothing added to `BUNDLED`, no Session/Showcase field). Interrupted; next step.
- Faces are triangles with stable ids; "supported sites" other than faces are not supported.
  Geometry is a generated base panel replayed from stored edits, not stored mesh content.
- One field per support: concurrent edits of two selections on one support conflict.
- Unsure to compile: `Content for Value` (`slot.0.0`, `encode` of `Vec<SourceEdit>`), the
  `match change` arms moving `targets` in `resolve`, the column-12 `placed.clone()` change in
  `tree.rs`, the hand-written `Cargo.lock` line, `Selections::feed`'s `unwrap_or_default()` on
  `Option<&[NamedSelection]>`.
