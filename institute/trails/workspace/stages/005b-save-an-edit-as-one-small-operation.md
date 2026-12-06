# Stage 005b — handoff note (agent, 2026-12-05)

Notes beside `005b-save-an-edit-as-one-small-operation.lingua`, which agents do not edit. Branch
`stage-005b`, cut from `workspace-005a`. **Nothing here was compiled or run by the agent**: the
code, the tests and the cases wait for CI and the manager's run. The stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Model document and its ops | `crates/scene/src/doc.rs` | `Document` (identity, root, canvas link, definitions by key, placements by slot), `Definition`, `Placement`, `Coordinate` (an `f64` with the typed `Decimal` kept as provenance, D02.5), `DocOp` (Define, Undefine, Place, Remove, Move, Bind, Link), each carrying the state it expects; `apply` returns the guarded inverse; `apply_all` applies a unit all or nothing; `grid(count, definitions)` is the generated document of B45 |
| ULID text ids | `crates/scene/src/pid.rs` | `Pid::from_ulid`, `Pid::ulid`: a `prefix_ULID` id of the first format is the `Pid` its 26 digits spell |
| Encoding | `crates/journal/src/model/codec.rs` | the journal's explicit codec for the document types; `Edit` (request id, actor, ops) and its BLAKE3 digest; the log record (position, edit, revision) |
| Content-addressed tree | `crates/journal/src/model/tree.rs` | definitions and placements each a canonical hash-array-mapped trie (16-way, leaves of at most 64 keys), so the shape depends on the keys alone; leaves are columnar chunks with explicit field ids and versions and chunk-local dictionaries (16-byte id and 32-bit indices per row); every chunk is named by the BLAKE3 digest of its stored bytes; the header chunk's digest is the `Revision`; an edit clears one leaf and its branches |
| Chunk storage | `crates/journal/src/model/chunks.rs` | `Chunks`, `DirChunks`: one file per chunk named by its digest, written whole (temp, sync, rename) and never twice |
| The store | `crates/journal/src/model/store.rs` | `ModelStore`: `create` (a document as snapshot 0, how an import or a generated document comes in), `open` (newest readable snapshot, then the log after it; a record cut short is dropped whole), `submit` (apply, frame one record, append; no disk wait), `commit` (one sync acknowledges every appended edit: group commit), `accept` (both), receipts as log records with the request-id index rebuilt at open, `snapshot` (only the chunks not stored yet, a receipts chunk, a root file last; old snapshots and covered segments removed), `interrupt` (the laboratory's save cut between append and sync). Reuses the journal's frames, segment headers and `Storage`/`DirStorage` |
| Import of the first format | `crates/store/src/workspace_scene/import.rs` | `read(dir)` and `convert(scene)`: a folder of stages 002 to 005 (both profiles) becomes a `Document`; ids keep their identity, a definition revision is keyed by a digest of its pin, decimals are kept exactly; the folder is only read |
| Laboratory controls | `crates/workspace/src/scene/one_store.rs`, `crates/workspace/src/scene.rs` | the "One store" section of the Scene document inspector, Showoff only, built with the same `look` controls as its other sections: "Fill a grid of 10,000", the store line, "Move one placement", "Interrupt the next save", "Reopen the one store", and the "Last write: N bytes, acknowledged in T ms" line |
| The Program's part | `crates/interface/src/scene_doc/one_store.rs`, `crates/interface/src/scene_doc.rs` | runs those actions on the command's worker; Fill and Reopen ask for the store's folder through the file picker (Fill only takes an empty one), so a new process finds it; the store outlasts New and Open |
| Driver cases | `crates/interface/cases/workspace-005b-one-store.case`, `workspace-005b-one-store-reopened.case`, registered in `BUNDLED` (`crates/interface/src/driver/suite.rs`), tag `workspace` | the showcase: fill, move, the Last write line, interrupt, then a new process reopens |

Dependencies: `blake3 = "=1.8.7"` in `lince-journal` (already in the lock through `resources`);
`lince-scene` in `store`, `lince-journal` as a dev-dependency of `store`. `Cargo.lock` was edited by
hand for these three edges.

## Completion checks and what covers them

| Check | Covered by | Notes |
| --- | --- | --- |
| 1. Move one of 10,000: under 300 bytes | `model::tests::one_move_among_ten_thousand_placements_writes_one_small_record` (200 moves, the log grows by the record alone); `scene_doc::tests::the_one_store_fills_moves_interrupts_and_reopens_in_the_showoff` | Estimated record: about 140 to 170 bytes with the frame |
| 1. Acknowledged within 5 ms at p95 over 200 moves | `model::tests::measure_acknowledging_one_move_among_ten_thousand` (real directory, `--features measure`, `#[ignore]`, as the journal's other measurement) | Not measured. Acknowledgement includes the `fdatasync`; on the owner's disk this is the figure to take |
| 2. End the writer between append and sync, reopen | `model::tests::a_crash_between_append_and_sync_keeps_the_acknowledged_edit_and_no_half_edit` (64 simulated crashes of a disk that loses what was not synced, sometimes with a torn tail); `a_record_cut_short_is_dropped_whole`; the two driver cases | A real process kill (as the journal's `a_killed_process_loses_nothing_acknowledged`) is not written for the model store |
| 2. Retry after a lost reply: same receipt, nothing written | `model::tests::a_retry_returns_the_recorded_receipt_and_writes_nothing` (also after a restart, the index rebuilt at open; a reused request id with another edit is refused) | |
| 3. `two-screws.workspace` and the Showoff of stage 005: same content along two histories, same revision | `crates/store/tests/workspace_one_store.rs` (both folders imported; each saved along two histories in two stores; equal revisions; a reopened store agrees; the first-format folder's bytes are unchanged) | The Showoff of stage 005 is rebuilt in the test (a Bracket placed twice, a Record, a canvas link, both library revisions imported and placed), not read from a run of `workspace-definition-import.case` |
| History independence in general | `model::tests::the_same_content_gives_the_same_revision_along_two_histories`, `the_tree_does_not_depend_on_the_order_keys_came_in` | |
| Structural sharing | `model::tests::a_snapshot_writes_only_the_chunks_that_changed_and_reads_back` (a move then a snapshot adds at most six chunks to about 290) | |

## Design items

- **D02.1 One store** — in code for model documents of the inspector's laboratory. The inspector's
  ordinary Save, Open, accepted edits and library still use the first store: retiring it is task
  02.T13 at stage 005c. Import is in code and tested; the inspector has no import control yet.
- **D02.4 Snapshot form** — in code: canonical trie, columnar chunks with field ids and versions,
  BLAKE3 over stored bytes, the header digest is the revision. Unknown fields are skipped when read,
  not yet preserved on rewrite (M1.R6's last sentence).
- **D02.5 Numbers** — in code: binary `f64` with the typed decimal beside it; the first format's
  decimals are read on import only.
- **D02.9 Kept as written** — request-id receipts and retry in code. Generation checks for late
  results and pinned imports stay as stages 004 and 005 built them on the first store; on the one
  store, definitions keep their source document, so a pin survives an offline source, but no late
  result path runs against the one store yet. Collection from pinned roots (M1.R9) is not built:
  chunks are never removed.
- **D02.10 Budgets** — bytes asserted by a unit test; time measured only by the gated test.

M1 requirements touched: R1 (yes), R2 (actor, request id, writes, receipt as record, index rebuilt;
the read set with versions is 005d's), R5 (canonical HAMT, O(log n) rewrite), R6 (columns, ids,
indices; unknown fields not preserved), R7 (BLAKE3), R8 (directory form only), R10 (read and import).

## Unverified

Everything compiles only in CI. Places I am least sure of:

- `crates/journal/src/model/tree.rs`: closure inference for `each(&fields, 2, n, |c| c.pid())` and
  the `<Option<Pid> as Codec>::get` function paths passed as `impl Fn(&mut Reader<'_>) -> …`;
  the `matches!(&*self, …)` guards; `Option<&mut Vec<…>>::as_deref_mut()` in the recursive `hash`.
- `crates/journal/src/model/store.rs`: `load_snapshot(&storage, &get, seq)` coercing `&S` to
  `&dyn Storage` and the closure to `&dyn Fn(&Hash) -> io::Result<Vec<u8>>`.
- `crates/store/src/workspace_scene/import.rs`: `use super::*` brings the parent's private helpers
  (as `acceptance.rs` does); `&digest[..16]` on the sha2 0.11 output.
- The driver cases have not been run: the timeout (30 s) for writing about 290 chunk files with a
  sync each, and whether every control is on the 1920 × 2000 output.

## Open questions

- Ids: the one store uses `Pid` for placements, definitions and Records (M1.R6's 16-byte id), mapped
  losslessly from the first format's ULIDs. Stage 005c (D02.2) may want the kinds as distinct types.
- Definition keys of imported documents are a digest of their pin; definitions made on the one store
  take a fresh `Pid`. 005c's "a definition's revision is computed once" may replace both.
- Receipts of the first format are not imported: a request made before the import cannot be retried
  against the one store.
- Snapshots are written when the caller asks (`snapshot`, or `snapshot_due` after 1,024 edits), on
  the same thread as the edits; a snapshot writer thread, as the desktop journal has, is not built.
- The receipts chunk holds every receipt ever recorded; a bound or retention for it is not decided.

## Follow-up (2026-12-05, branch `stage-005b-reopen`)

On main's CI binary (45efa7693) the reopened case failed: each driver case has its own data
directory, so a store kept in the Program's data directory was never seen by the second process.
The store now lives in a folder chosen through the file picker: the first case makes
`scenes/one-store` in the run's scratch HOME (`folder` head line) and fills it, the second picks the
same folder to reopen it. Fill refuses a folder that holds anything, so nothing is deleted.
