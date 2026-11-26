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

State at the hand-off (25 November, night): committed fd985485 (terminal), 8af1a45c (the Cell at
rest), 2573b287 (the first read), and with this hand-off the engine's check-mode fix and the
adapter's terminal handle. Not in the tree:
- **The sync runner gate** (the last polling worker at rest: its pass gated on
  `Engine::social_has_work` like the other peer workers) is saved, not applied, as
  `.agents/reports/interface-architecture/patches/backend-sync-runner-gate.patch` (`git apply`
  it). It was never compiled: apply, build `test -p lince-cell --lib` (the `pace` tests cover the
  wake-on-change mechanism it shares), measure with `crates/cell/tests/idle.rs`, commit.
- `crates/engine/src/file_sync/directory.rs` (committed): the file-sync tick boxed as a `Send`
  future so a build without the workspace's compiler wrapper (`cargo clippy`, a plain `cargo
  check`) compiles the engine (rust-lang/rust#110338 stopped it at line 350). The normal build
  compiles it; still to verify: `check -p engine` with `RUSTC_WORKSPACE_WRAPPER` unset (through
  the guard), then look for the next stop.
- `crates/next/src/adapter/terminal.rs` (committed): `start` returns the reader's
  `io::Result<JoinHandle<Option<i32>>>` (a `Running` wrapper would be dead code in the binary now
  that the Program removed the `allow`); the Program's lince-next builds have compiled it since
  22:16; run `test --bin lince-next -- adapter::terminal` to confirm.

Then, in order (agreed with `main`):
1. The Cell at rest: measure with the sync runner gated (`crates/cell/tests/idle.rs`, below;
   take the lock with `tools/take-lock.sh`, release with `tools/release-lock.sh`); target under
   5 wake-ups a second. What remains after it: the peer endpoint's timers (local discovery is on
   in the development Cell). Then lince-next's whole process at rest with the Program.
2. **The file grant table** (05u #40, adopted 25 November): no component names a path; access
   only inside a grant made by a gesture no component can fake (Lince's `files/` root now; the
   Stage's picker and drops mint grants in the next shell round: design the grant as an opaque
   handle with mode — read or read-write — and scope — file or subtree — kept in the backend).
   Every `file:` request canonicalised (symlinks resolved) and checked; `Fetch { source:
   "file:…" }` under the check; `Request::SaveFile { id, path, bytes, expect }`: temporary file
   beside the target, fsync, rename, fsync the directory; `expect` = xxh3-64 of the bytes opened,
   `None` = create only (refused if the file exists); 64 MiB; Refused("The file changed on disk
   since it was opened").
3. **`Request::Action` mapping `create-record`** (`{"action":"create-record","kind":"sand",
   "head":…,"body":…}` → `Action::CreateRecord`, kinds allowlisted: sand, plain if cheap), the
   receipt naming the uid. No arbitrary engine Action JSON.
4. **Sand packages**: list and inspect as board-style queries (`Action::SandPackage` with
   `{"operation":"list","organ":…,"offset":0}` and `inspect`), receive as a mapped action;
   licences are `manifest.licenses: [{name, text}]`, credits `manifest.credits`.
5. The ontology's board queries and fields 36–44 (crates/next/HANDOFF.md, the adapter's next
   steps); Boards also show `definition` (Definitions), which needs an id of its own.
6. Storing the history measurement with a document's snapshot would remove most of the first
   read's remaining 8–10 ms (DECISIONS-BUS D1.4).
7. `cargo check -p transport --features axum`; remeasure typing through the adapter after
   changes (DECISIONS-BUS "The adapter round" 6); coalesce body persistence, then D8, when the
   owner's priority allows.

## The Cell at rest (25 November)

Decisions and figures: DECISIONS-BUS "The Cell at rest". The Cell's polling workers keep their
periods while they have anything to act on and wait for a change otherwise (`cell::pace`); the
table there lists every worker whose timing changed and what bounds its delay. The measurement:
`crates/cell/tests/idle.rs` (ignored; build with `test -p lince-cell --test idle --no-run`, then
under the lock run it inside the development shell with `LINCE_DISCOVERY_INTERNET=0` and
`LINCE_IDLE_DATA=~/.local/share/lince-next/dev/cell`; it copies that Cell first). Tests:
`cell::pace` (a resting worker passes again within a second of a change; one with work keeps its
period) and `fiote::tests::a_resting_assignment_worker_reads_a_new_fact_within_a_second`.

## The terminal's backend side (25 November)

Built in this round; its decisions are DECISIONS-BUS "The terminal's backend side". It belongs to
the adapter (`crates/next/src/adapter/terminal.rs`) and to transport (`src/terminal/pty.rs`).

**What it is.** Content's terminal (`lince_components::terminal`) runs a VT/xterm emulator per
session that writes `lince_content::term`'s grid. This side gives each session its program: a
pseudo-terminal per session with the user's shell (or a command it runs), the program's output
to the emulator with backpressure, the keys to the program, size changes and close from the
session, and the exit status back. The meeting point is the session's `SessionIo` (Content,
07489d12); no bus message is involved.

**The Program's call** (in its registration of Content's on-open hook, on Content's thread;
`start` creates one thread and returns):

```rust
tools.sessions.set_on_open(Box::new(move |_key, def, io| {
    let program = crate::adapter::terminal::Program { cols: def.cols, rows: def.rows, nice, ..Default::default() };
    let _ = crate::adapter::terminal::start(io, program);
}));
```

`nice` is `plan.map(|p| p.nice(crate::priority::Class::Normal))` (`05n` §7 ranks the readers
normal; `None` inherits the caller's). `Program` also takes `command` (run by `$SHELL -c`),
`cwd` (default: home) and `env` (for example `WAYLAND_DISPLAY` naming Lince's own compositor).

**Pieces.**
- `transport::terminal::pty::{Pty, PtyCommand}`: the pseudo-terminal, started with
  `posix_spawn` (no fork of this process), non-blocking, waited on with `poll` (master, the
  program's pidfd, a cancel eventfd); `hang_up`, `kill`, `resize`, `try_wait`, `wait_exit`.
  The websocket sessions' `TerminalHost` (portable-pty, base64 messages) is unchanged.
- `adapter::terminal::{start, Program, Running}`: the reader thread (spawns the program, then
  hands output to `SessionIo::write_output`, at most 64 KiB per hand-over) and the writer thread
  (`SessionIo::wait_input`: keys, resize, close).

**State.** Built and tested: transport `terminal::pty` 8 tests (size and environment, the
controlling terminal checked through `/proc/<pid>/stat`, resize and input, hang-up, cancel, a
program that cannot start, the environment's rules); lince-next `adapter::terminal` 6 tests
(output and the exit notice after it, variables and directory, resize, keys, close hangs up,
a program that cannot start). Measured (DECISIONS-BUS "The terminal's backend side" 5, under the
lock, 25 November): key to echo in the grid p50 0.08 ms, p95 0.37–0.48 ms paced at 33 ms
(0.015–0.019 ms back to back); `seq 1 1000000` 23–26 MB/s with the process's peak resident
growth 0–124 KiB after the first round's 4 MiB of allocator warm-up; 10 idle terminals 0.00
wake-ups/s and no CPU; starting a program 0.99 ms with another thread stalled 0.018 ms, against
33.7 ms and a 30.7 ms stall for a fork with 1 GiB touched.

**Build, test, measure.**

```
# transport (target/next-backend, the guard; see "Build, test, measure" above)
test -p transport --features terminal --lib -- terminal::pty
# lince-next: the Program's profile overrides (crates/next/scripts/build-measure.sh), guard "backend"
test --bin lince-next -- adapter::terminal
```

Measurements (ignored tests; under the measuring lock, the binaries run directly inside the
development shell, one at a time): `adapter::terminal::tests::key_to_echo_latency`,
`flood_throughput_and_bounded_memory`, `idle_terminals_do_not_wake` (lince-next unit tests,
`--ignored --nocapture --test-threads=1`), and `terminal::pty::tests::spawn_cost_from_a_big_process`
(transport's library tests).

**Known issues.** A program that keeps running after its shell is hung up and still holds the
terminal keeps its reader thread until it ends. After the program ends, the session shows its
last screen and the notice; restarting a program in an ended session is not built (a new
session, by the Program's registry, is).
