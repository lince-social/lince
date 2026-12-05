# Stage 005d — handoff note (agent, 2026-12-05)

Notes beside `005d-accept-two-edits-that-do-not-touch.lingua`, which agents do not edit. Branch
`stage-005d`, cut from `stage-005c` with `main` merged (stages 019, 032a, 044a). **Nothing here
was compiled or run by the agent**: the code, the tests and the case wait for CI and the manager's
run. The stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Fields | `crates/scene/src/doc/field.rs` | `Field` (a definition; a placement's existence, pose, frame parent, Record; one local override by path; the canvas link). `DocOp::reads` (what an op expects and refers to) and `DocOp::writes`; `field::reads`, `field::writes` for a unit |
| Acceptance | `crates/journal/src/model/accept.rs`, `store.rs` | `Read { field, seen }`, `Guard { reads, revision }` (`Guard::of(edit, seen)`; `Guard::whole(revision)` is the coarse form). The store keeps the log position that last wrote each field (`version`), rebuilt at open from the log after the recovery snapshot (a field not written since has that snapshot's position). `submit_guarded` / `accept_guarded` / `check`: an edit applies when no field it read was written after `seen`, else `Refusal::Conflict { changed }` (each changed field with the entry that wrote it); a whole-document revision that moved is `Refusal::Stale`. `submit` and `accept` are the unguarded forms, unchanged. A retry of an acknowledged request still returns its receipt whatever changed |
| Change sets | `accept.rs`, `store.rs` | `ChangeSet { seq, request, actor, revision, ops, writes }`, built when an edit is staged and sent to every `subscribe()` receiver when the commit acknowledges it (nothing for a refused or unsynced edit). `ChangeSet::slots` names the rows it changes. `receipt_at(seq)` finds the edit behind a conflict |
| Overlays and drafts | `crates/journal/src/model/overlay.rs` | `Overlay` of `Kind` Draft, Preview, Trial or Scenario: a held root (log position and revision) and a queue of unpublished edits (`Queued { edit, reads }`) applied to its own copy of the document. `push` (made in the overlay's actor's name; refused if an op does not apply), `discard`, `rehold`, `publish` (edit by edit through `submit_guarded`, one commit; a later edit reading what an earlier one of the same overlay wrote reads it at that edit's position; a conflict is kept as `Kept { edit, reads, why }` and the rest go on). `save` (temporary file, sync, rename; magic `LINCEDRF`, CRC-32C) and `load` (holds the store's current document with the queue over it, the edits keeping their read positions) |
| Codecs | `crates/journal/src/model/codec.rs` | `Field` (tags 1–7), `Read`, `Changed`, `Queued`, `Kept`, `Why`, `Kind`, all only in draft files. The log record is unchanged: the guard is checked at acceptance and not logged |
| Fiote's canvas edits | `crates/interface/src/canvas_host/history.rs`, `canvas_host.rs`; `crates/nucleus/src/canvas/state.rs` (`Head`, `KeptReceipt`, `State::restore`, `head`, `kept_receipts`, a `restored` flag on a receipt) | A canvas API edit was saved as the whole `api::State` JSON (the current canvas and a canvas state before and after each of sixteen receipts) in the setting `canvas.action-history`, rewritten on every edit. Now the edit is its planned scene ops in one undoable journal group (whose guarded inverses the journal keeps beside native edits: one undo order), plus one small binary setting per new receipt (`canvas.receipt.<request>`: digest, receipt and the head after it, about 100 bytes) and the removal of a receipt no longer retained; the placement id a placement is read by without its setting is no longer written. First CI run measured 12,045 bytes for ten edits with JSON receipts and a separate head; this layout targets about 7.5 KB. Recovery reads those (or, once, the old setting, which the next edit clears). After a restart a retry finds its receipt, the revision moves one past the recorded one so an edit captured before inspects again, and a restored receipt refuses undo instead of undoing nothing. The canvas states an in-process undo uses stay in memory only |
| Commands queue | `crates/interface/src/scene_doc.rs` | A Scene document command that arrives while another runs waits in a queue of at most 16 (`MAX_QUEUED`) and runs when the last one ends; a selection queued after a selection replaces it. Only a full queue says "Still working on the last request." (D02.7's last sentence, for the inspector) |
| Laboratory | `crates/workspace/src/scene/second_writer.rs`, `scene.rs`; `crates/interface/src/scene_doc/second_writer.rs` | "Second writer", under "Accepted edits and measurements" once it is open, Showoff only, same `look` controls. "Open two writers" (store `showoff-second-writer` in the Program's data directory, the bracket assembly, two drafts over one revision: this side and a second actor); "{side}: move Bracket assembly {1,2}" queues a 10 cm move; "Publish both sides"; "Disconnect / Reconnect the second writer" (the draft saved after every move, read back from its file and published on reconnecting); the "Conflict view" lists kept drafts with the entry that changed what they read and who wrote it; "Discard kept drafts". The store line shows both Brackets' X as a subscriber's rows hold them, and "Change sets received: N · rows updated: M" |
| Driver case | `crates/interface/cases/workspace-005d-second-writer.case`, in `BUNDLED`, tag `workspace` | The showcase end to end, after saving the bracket example to reach the accepted edits |

## Completion checks and what covers them

| Check | Covered by | Notes |
| --- | --- | --- |
| 1. Two writers, one revision, different placements: both accepted. Same field: one accepted, one conflict, both drafts kept | `lince_journal::model::tests::two_writers_from_one_revision_both_land_on_different_placements_and_one_conflicts_on_one_field`; `a_whole_document_revision_is_the_coarse_form`; `a_field_written_back_to_its_old_value_still_conflicts`; `scene_doc::second_writer::tests::two_writers_land_apart_conflict_together_and_reconnect`; the driver case | "Both drafts kept": the accepted one is in the log, the other stays in its draft's kept list with what changed |
| 2. Draft made with the authority unreachable, reconnect, it applies; one field it read changed, that edit alone conflicts | `a_draft_made_offline_survives_a_restart_and_applies_when_nothing_it_read_changed` (the draft saved, the store crashed and reopened, the draft loaded and published; then three queued edits, one of which reads a pose another writer moved: that one alone is kept, and the edit that reads its own draft's earlier write lands); the laboratory test and the case (disconnect, reconnect) | The case's "unreachable" is the second writer not publishing; its draft is read back from its file on reconnecting, the store is not restarted there |
| 3. A subscriber gets the change set of one move and updates one row; ten canvas edits by a local Fiote add under 10 KiB to the journal | `a_subscriber_receives_the_change_set_of_one_move_and_updates_one_row`; `canvas_host::history::tests::ten_fiote_canvas_edits_add_under_ten_kib_to_the_journal` (ten `Mutation::Move`s through `api::State`, planned with `apply::plan` and recorded with `history::record`, each op's encoded size plus 40 bytes of entry framing summed; then the history recovered from the scene and a retry answered); `nucleus` `a_state_restored_from_kept_receipts_finds_retries_and_refuses_their_undo` | The Fiote test drives the canvas host's planning and recording, not a live Fiote through the engine's broker; bytes are counted, not read off a journal file |

## Design items

- **D02.6 Acceptance** — in code on the one store: field versions, guards, conflicts with what
  changed, the coarse whole-document form kept. R0231–R0233: a stale edit is a conflict and its
  draft is kept; nothing merges a geometry edit beyond "different fields both apply".
- **D02.7 One command path** — partly. Every edit of the one store is a typed `Edit` with an actor
  and publishes a change set; a draft is a local queue of unpublished ops; the inspector's
  commands queue and coalesce. *Not done:* drawing, physics and sharing do not subscribe yet (the
  only subscribers are tests and the laboratory's rows); the first store's inspector edits and the
  desktop journal are not on this path.
- **D02.8 Undo and overlays** — overlays over a held root in code (draft, preview, trial,
  scenario share one type; only drafts are saved); undo applies a guarded inverse as a new edit
  (005c's assembly). Fiote's canvas edits are recorded as ops with inverses and small receipts,
  in the desktop journal's one undo order. *Not done:* a Fiote's own `Undo`/`UndoChanges` of a
  receipt still goes through `api::State`'s in-memory canvas states, so it works within a session
  and is refused after a restart.
- **M1.R2** — the read set with positions is now in code (as a guard, not in the log record).
  **M1.R3** — in code. **M1.R4** — in code for the one store.

02.T13 (retiring the first store) is assigned to 005c by the feature; neither the card nor the
feature gives it to 005d, so it stays open: the inspector's Save, Open, accepted edits and library
still run on the first store, and the 002–005 replays are untouched.

## Unverified

Everything compiles only in CI. Places I am least sure of:

- `crates/journal/src/model/store.rs`: `let versions = writes.iter().map(...).collect();` typed
  only by its later use in `Staged`; the closure capturing `self.versions` mutably inside `stage`.
- `crates/journal/src/model/overlay.rs`: `self.rehold(store)` with `store: &mut ModelStore`
  coerced to `&ModelStore`; `queue.drain(i..)` in a match arm after `queue[i]` was borrowed for
  the call.
- `crates/interface/src/scene_doc.rs`: the `start` busy branch moving `ask` and `folder` into the
  queue before returning.
- `crates/interface/src/canvas_host/history.rs` test: whether a native Square's capture validates
  against `factories::registry()` and whether `apply::plan` gives ops that apply to the bare test
  scene (runtime, not compile).
- The driver case has not been run: whether every control of the opened Accepted section and the
  Second writer section is on the 1920 × 2000 output, and the wording of the entry numbers.

## Open questions

- Field versions are memory only; after a reopen a field not written since the recovery snapshot
  has that snapshot's position, so a draft that read before a snapshot reads as changed
  (conservative). Writing versions into snapshot chunks would remove this.
- A draft holds a whole copy of the document as its preview; for 10,000 placements that is the
  document's size per overlay. Sharing the store's tree chunks would make a held root free.
- A conflicting edit is kept as is; a rebase (re-reading at the new position) is not offered.

## After the first CI run

- `crates/store/src/workspace_scene.rs`: `workspace_scene::tests::receipt_index_splits_without_losing_a_request`
  failed once with "lock acquisition failed because the operation would block". The test has
  its own temporary directory; other tests of the same library re-execute the test binary, and a
  child forked meanwhile holds a copy of the scene lock's descriptor until it executes. The lock
  now waits up to 250 ms for a lock that would block before refusing (a writer holding it longer
  is still refused).
