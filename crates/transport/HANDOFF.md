# transport, and package D of the backend boundary: hand-off

Owner until now: the Backend boundary workstream (package D of `05-staged-plan.md`). Its
decisions, with the reasons and the measured figures, are in [DECISIONS-BUS.md](DECISIONS-BUS.md);
this file says where things stand and how to continue. The workstream's paths are `crates/transport`,
`crates/engine`, `crates/protein`, `crates/cell`, `crates/store` and `crates/nucleus`, plus the
backend adapter in `crates/next/src/adapter/**`, whose hand-off is a section of
[crates/next/HANDOFF.md](../next/HANDOFF.md).

## What it is

`transport` is the Cell's session layer: `Session` takes `ClientMessage`s and answers
`ServerMessage`s for a local interface, a websocket client or an assistant. Package D made it the
new interface's data boundary (`02b` Part 5):

- **Revisioned rows (D3):** `ClientMessage::Watch { id, protein, demand, arrange }` answers a
  `RowSnapshot`, then `RowDelta`s chained by revision (list operations, rows entering the window,
  one patch per changed field). The types and the reference consumer are in `nucleus::rows`
  (`Feed`, `Mirror`, `ResultSet`, `Snapshot`, `Delta`, `Demand`, `Arrange`).
- **Dependency index (D4):** `protein::dependencies` (`Footprint`, `Change`, `Effect`) decides per
  fact batch which subscriptions run again, which only re-read rows, and which are untouched.
- **Demand (D5):** a window, a field mask, keys only, paused; `Demand` and `Arrange` messages
  change it. Groups on two axes and nearest-date order are computed by the backend (`Arrange`).
- **Backlog (D7):** at most 8 unacknowledged messages or 64 KiB per subscription; `Acknowledge`
  releases, a full backlog is caught up with one delta, a gap asks for `Resync`.
- **Edit journal (D1):** `ClientMessage::Edit { request }` (a `record_change::Request`) answers
  `Journaled` once the edit is on disk, then the applied result through `Session::completion()`.
  The journal is `engine::edit_journal` (`edits.journal` next to the Cell's keys, opened by
  `cell::Cell::open`, replayed on start).
- **Text edits as changes (D6):** a client's text delta is applied in place on the cached document
  (`engine::collab_guard::AcceptedDoc::apply_delta`) with an exact history size;
  `transport::text_replica::TextReplica` is a client's replica of a Record's document for clients
  that edit by byte splices (the new interface, through the adapter).

## State

Committed: d13378ff (D3, D4, D5, D7, D1), f47d6c53 (D6), 0292be9a (D6 figures, pre-existing
failures). The adapter round (2cc92467) added `src/text_replica.rs` and `engine/src/fetch.rs`
(`Engine::fetch_bytes`).

Tested: `nucleus` rows tests (randomised round trips, windows, masks, list operations, backlog,
gaps, groups, serde); `protein` dependencies tests; `transport` tests `revisioned_rows` (every view
compared with a fresh execution after every edit), `edit_journal` (save, repeat, latency, crash
replay), `backlog`, `arranged`, `subscription_batches`; `engine` edit-journal and collab-guard tests
(the exact history size through merged changes, the limit, the grants). Failures that predate
package D are listed at the end of DECISIONS-BUS.md (a recurrence test, four `record_edits` tests,
`supply_trail`); they fail identically on the parent of d13378ff.

Measured (DECISIONS-BUS D1, D4 and D6, debug builds, conditions there):
- opening the edit journal after a session of 20 title edits: 2.1 s → 7 ms (applied edits are
  skipped by their stored result; 25 November, the Program's slow Cell opens);
- query runs for 8 edits over 16 subscriptions of 1,000 Records: 60 before, 25 full runs and 9 row
  re-reads after;
- a keystroke on a 100 KB text: the guard's share 43.9 ms → 1.8 ms; the client-delta apply p50
  44.2 → 15.0 ms; the Cell's text write p50 46.6 → 23.9 ms. What remains per keystroke is the
  SQLite transaction and fsync writing the whole body (13 ms).

Not run yet in this checkout: `cargo test -p lince-cell` (the Cell opens the edit journal) and
`cargo check -p transport --features axum` (`ws.rs` polls `Session::completion()`).

**Pending check: today's interface through the adapter that rebuilds whole row sets.** Its
protocol tests (`cargo test -p lince-interface --features native-presentation --lib -- cell_bridge
protein_area record_binding todo:: kanban`) and `cargo xtask test-interface protein` have not run
since package D landed. A cold build of that interface (Bevy) takes tens of GB: run it only in
its own target directory (for example `target/next-backend-iface`), only when free space on
`/home/user/git` stays above 35 GB through the whole build, and delete that directory afterwards.
Deferred on 24 November by the coordinator: disk, and the owner's priority (the frontend first).

## Build, test, measure

Every cargo command goes through the shared guard (the measuring lock, `07` §4), inside the
development shell, with this workstream's target directory:

```
nix develop .#interface -c env CARGO_TARGET_DIR=/home/user/git/lince-social/lince/target/next-backend \
  CARGO_BUILD_JOBS=2 \
  RUSTC_WORKSPACE_WRAPPER=/home/user/git/lince-social/lince/.agents/reports/interface-architecture/tools/lince-rustc-wrapper.sh \
  /home/user/git/lince-social/lince/.agents/reports/interface-architecture/tools/cargo-guarded.sh backend \
  test -p transport --tests
```

The same with `-p nucleus --lib`, `-p protein --lib`, `-p engine --lib collab_guard edit_journal`.
D4's figures: `test -p transport --test revisioned_rows -- --nocapture`. D6's per-keystroke
benchmarks are ignored tests, run under the measuring lock:
`test -p transport --test text_edit_cost -- --ignored --nocapture`.

## Open questions and known issues

- Relation views (C13) need a key list in `Demand` beside the window (full rows for the live
  members by key); not built.
- Journaled edits are for the local session only (`edit_local_only`); signed journaled edits for
  remote sessions, and lanes (D2) as separate queues, are not built.
- The persistence of a text edit still writes the whole body per keystroke. The coordinator's
  follow-up, deferred by the owner's priority of 24 November: coalesce the SQLite write of a body
  to every few hundred milliseconds or idle, with recovery from the edit journal.
- D8 (remeasurement in an optimised build) is not done.

## Next steps, in order

1. Run `cargo test -p lince-cell` and `cargo check -p transport --features axum`; fix what fails.
2. Typing through the adapter is measured (DECISIONS-BUS "The adapter round" 6: keystroke to
   journaled p50 about 6 ms, to applied 18 ms on a 100 KB body, debug); remeasure after changes.
3. When the owner's priority allows: coalesce body persistence (above), then D8.
4. A document's first load measures its whole history (about 100 ms for 220 changes, debug): store
   the measurement with the snapshot so the first edit after an open does not pay it.

## Next: the terminal's backend side (not started)

Offered on 25 November and left for a fresh agent: this workstream's context was spent. It
belongs to the adapter (`crates/next/src/adapter/**`).

**What it is for.** Content's 1262cad4 built the terminal in the new core:
`lince_components::terminal::Session` runs a VT/xterm emulator on a thread of its own that writes
`lince_content::term`'s grid, and `Kind::Terminal` items show a session by its key
(`TerminalDef::session`; the session outlives the item). The backend side gives each session a
program: a PTY per session (spawn with the session's size, resize, close, exit status), the
program's output as a byte stream with backpressure, and the keys as input bytes.

**What exists.**
- The backend's command sessions: transport's `terminal` feature (on in lince-next builds, through
  `cell`'s dependency on transport). `ClientMessage::TerminalOpen { id, cols, rows, pixel_width,
  pixel_height }`, `TerminalInput`, `TerminalResize`, `TerminalClose`; answers `TerminalOpened`,
  `TerminalData { id, data_base64 }`, `TerminalExit { id, exit_code }`. The PTY code is
  `src/terminal.rs` and `src/terminal/linux/` (portable-pty). Read it for capability, not design:
  through the session, every chunk is base64-encoded and copied, a cost under a flood.
- Components' side (`crates/components/src/terminal.rs`, around line 590): `Session::new(cols,
  rows)`; `feeder() -> std::sync::mpsc::Sender<Vec<u8>>`, the program's output, parsed on the
  emulator thread (it coalesces what queued under one lock); `take_input() -> Vec<u8>`, keys and
  pastes (capped at `MAX_INPUT`), with no wake when input arrives.

**Plan.**
1. A terminal module in the adapter: per session key, a PTY (the user's shell), a reader thread
   (blocking reads of up to 64 KiB) handing chunks to the feeder, a writer draining the input,
   resize and close, and the exit status reported to Content (agree the message with Content).
   Using `transport::terminal` directly avoids the base64 of the session messages.
2. **Backpressure needs Components' side.** `feeder()` is unbounded: when the emulator falls behind
   a flood (`seq 1 1000000`), the channel grows without limit. With a bounded channel
   (`sync_channel`) or a count of bytes in flight that the emulator lowers after parsing, the
   reader thread blocks, the PTY's kernel buffer fills, and the program itself waits: real
   backpressure. Ask `main` and Content before changing `crates/components`.
3. **Input wake.** `take_input()` notifies nobody: polling once per frame adds up to a frame to
   every key's latency. A wake from Components (a callback or a channel) avoids that.
4. Who creates sessions and binds them to items: the Program installs `Kind::Terminal`; agree on
   who calls `Session::new` and how the feeder and input reach the adapter (a bus request, or an
   adapter call from the Program).

**Measure** (under the lock, both paced and back-to-back): the latency from a key to its echo in
the grid (write a byte through the input path, poll `TermShared` until the echoed character is
there); throughput on `seq 1 1000000` (6.9 MB) from the PTY to a parsed grid, with the most memory
the stream held at once.
