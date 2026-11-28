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

## Approved by the owner on 27 November: what round 6 wrote, and what is parked

Owner decision #42 (`05u-decisions-for-the-owner.md`), approved in full on 27 November: "I approve
the backend fixes, those you said and any others you might find" — the items below, plus others
of the same kind (memory or idle threads the desktop does not need at rest). Round 5 read the
code and left notes here without changing anything. **Round 6 (28 November) wrote the code**,
under the owner's directive of that day: "Wrap things up as quick as possible on the interface
related work, and its dependencies that also need fixing. Dont test, just write the best code
possible for all things needed then stop."

**Nothing below was run or measured.** Each change was compiled with `cargo check --tests` on
the shared tree (the engine, the store, fiote, and lince-next with the Simulation crate and the
Cell as its dependencies) and read again. The tests written with them have never run. Whoever
continues runs them first ("What to run first"), then measures ("What to measure").

| # | Item | State | Commit |
| --- | --- | --- | --- |
| 1 | SQLite's idle connections and memory | written, compiled, not run | `3ad4c459` |
| 2 | The speech engine's thread pools | written, compiled, not run | `0890ec97` |
| 3 | The blob store's eight runtime threads | **parked**: no way is clearly safe without a run | — |
| 4 | Machine-learning and network crates behind features | parked (not for round 6) | — |
| 5 | The engine's command runner | written, compiled, not run | `25b06612` |
| 6 | Other idle threads and bounded caches | parked (not for round 6) | — |
| 7 | lingua's build script | done on 28 November by the Program, measured | see 7 |
| — | A Simulation's progress (not part of #42; found on 27 and 28 November) | written, compiled, not run | `869f9396` |

Also parked, from the round's brief: a signal for live call presence.

1. **SQLite** (`crates/store/src/trim.rs`, `database.rs`, `lib.rs`; `3ad4c459`).
   - **What changed.**
     - The pool of `Store::open`, `open_durable` and `open_existing_durable` (`connect_file`) has
       sqlx's reaper off: `idle_timeout(None)`, `max_lifetime(None)`, `min_connections` 0 as
       before. sqlx starts no maintenance task for such a pool.
     - `trim.rs` is the Store's own trimmer. The pool's `after_release` stamps and counts each
       release. One task per pool rests on a `Notify`. A release wakes it; it waits until 30 s
       have passed since the last release, closes idle connections while `size() > 1`
       (`try_acquire`, then `close()`), then runs `PRAGMA shrink_memory` on the connection that
       stays, if it is idle. Then it rests again, with no timer.
     - The trimmer's own release of the connection it shrank is passed over by `after_release`
       (a count of releases to pass over), so the trimmer does not wake itself. If a user's
       release takes the pass, the trimmer's own release is counted in its place: one of the two
       always is, so a use is never missed.
     - The task holds the pool only weakly. `Store` has one private field more,
       `_idle_trim: Option<Arc<trim::Trim>>`, shared by the handles that come from the three
       openers; the task holds a `Weak` of it and the pool's `CloseEvent`. The task ends when the
       pool is closed, when the pool's last handle is dropped (sqlx marks the pool closed then)
       or, at its next wake, when the last handle from an opener is gone.
     - An in-memory database opened through `open` (`store/tests/seed.rs` does) gets no trimmer,
       and with the reaper off it keeps every connection for the pool's life: such a database
       lives only while a connection is open. For that, `open` now asks the pool whether it has a
       file (`file_backed_pool`, the query the durable openers already made). The durable
       openers refuse a database without a file with the same error as before.
     - Untouched: `synchronous`, WAL, `busy_timeout`, `write_tx` and every transaction,
       `FILE_CONNECTIONS = 4`, `open_readonly` and `open_memory` (one connection each, no
       trimmer), and pools made elsewhere and wrapped with `Store::from_pool`.
   - **What it means for behaviour** (by design; none of it measured).
     - After 30 idle seconds one connection is open instead of up to four: one
       `sqlx-sqlite-worker` thread, one page cache, and that cache given back.
     - The first read after a trim reads its pages again, from the system's file cache. A burst
       that needs a second connection after 30 idle seconds opens a cold one, whose first query
       reads the schema again (the first read after an open was about 9 ms in round 4).
     - A connection is no longer closed after 30 minutes of life or 10 idle minutes: the last
       one lives as long as the pool.
     - A Cell that uses the Store at least every 30 s is never trimmed: each release restarts
       the wait. "The Cell at rest" below says its workers wait for changes, so a resting Cell
       should reach the trim. Confirm that first.
     - A handle made with `Store::from_pool(store.pool.clone())` does not keep the trimmer
       working. Once every handle from an opener is gone, the pool keeps what connections it has.
     - Simulation worlds, the Simulation preview and the schedule projection's snapshot open
       file-backed Stores too. Each has its own resting task, which ends with its pool.
       lince-next's live test of a Simulation counts the runtime's alive tasks
       (`adapter::life::live_tests`, `tasks_until`): by reading, the trimmers do not disturb it,
       but that test has not run.
   - **Traps, from round 5's notes and still true.**
     - sqlx's reaper runs every min(`idle_timeout`, `max_lifetime`), closes *every* idle
       connection past the timeout, then reopens up to `min_connections`. With
       `min_connections(1)` and `idle_timeout(30 s)` it would close and reopen the last
       connection every minute, cold each time. Hence the reaper off and a task of the Store's.
     - The idle queue is a FIFO (`crossbeam` `ArrayQueue`): the trimmer closes the connections
       released longest ago and the one used last stays. The same FIFO rotates through the
       connections in use. In WAL mode a connection resets its cache when another connection has
       committed since its last read, so four caches were often cold anyway.
     - Dropping a `PoolConnection` spawns a task on the current tokio runtime. The trimmer runs
       on the runtime that opened the Store, like sqlx's own tasks.
     - `.cargo/config.toml` sets `SQLITE_DEFAULT_MEMSTATUS=0`, so `sqlite3_memory_used`, which
       the audit reads, stays at 0. SQLite is 3.54.1, bundled by libsqlite3-sys 0.40.0.
   - **Not done.**
     - The split of the memory per connection. `sqlite3_db_status` with
       `SQLITE_DBSTATUS_CACHE_USED`, `SCHEMA_USED` and `STMT_USED` works with memstatus off.
       Reach the handle through `PoolConnection` → `lock_handle().await` → `as_raw_handle()`,
       visit each idle connection once with `Pool::try_acquire` and keep them all until every
       one is read. Putting the figure in the audit needs a line in the Program's `memory.rs`: a
       one-off through `main`.
     - A smaller `cache_size` (none is set: SQLite's default of 2 MB per connection), fewer
       cached statements (sqlx keeps 100 per connection), and a read-only pool. Any connection
       both reads and writes (`write_tx` runs `BEGIN IMMEDIATE` on whichever it gets), so
       smaller caches for readers first need a choice of which connections read.
2. **The speech engine** (`crates/fiote/src/communication/speech/threads.rs`, `local.rs`,
   `recognition.rs`; `0890ec97`).
   - **What changed.**
     - Before, two pools were built at every Cell open, from
       `cell::speech::Host::open_with_credentials`: `recognition::Recognizer::selected` built
       `fiote-recognition` (min(cores, 4) threads) and, for the Phonon driver,
       `local::Recognizer::with_threads` built `fiote-speech`.
     - `threads.rs`: `Threads` holds a `Mutex` over `Option<Arc<rayon::ThreadPool>>` and the
       time of the last use. `lease()` builds the pool when there is none and gives a `Lease`, a
       second handle to it. Dropping the lease ends the use and arms the idle timer.
       `release()` drops the pool.
     - `recognition::Recognizer` leases inside `submit`'s blocking closure, so the threads are
       never started on an async thread. `local::Recognizer` leases in `run`, after the checks
       that can refuse the audio or the model: once for the load, once for the recognition.
       Both release in `unload`.
     - The idle timer is a tokio `sleep` of 30 s, armed when a lease is dropped, at most one
       pending per pool. It runs on the runtime of the thread where the use ended, else on the
       runtime the recognizer was made on: a Phonon recognition ends on a rayon thread, which
       belongs to no runtime. When it wakes, a pool in use gets another 30 s, a pool used since
       gets the rest of its 30 s, and otherwise the pool is dropped and the timer ends. Nothing
       is timed at rest.
     - A recognizer made and used outside a runtime (plain tests, the evaluation's worker) arms
       no timer and keeps its pool until `unload` or its own drop, as before.
   - **Decision: only the threads go.** The model's own unloading is as it was: `unload()` runs
     at shutdown and after a panic. Unloading the model when idle (Phonon's container is about
     177 MB) would make the next use pay the cold load again; that is a separate choice, left to
     the owner. A loaded model does not depend on which threads run it, so a new pool can run a
     model that an older pool loaded.
   - **What it means for behaviour** (by design; none of it measured). No `fiote-recognition` or
     `fiote-speech` thread exists until the first local recognition, and they go 30 s after the
     last one. The first recognition, and each one after 30 idle seconds, starts its threads
     first. A thread the system refuses is now that recognition's error, where it was the
     recognizer's at Cell open.
   - **Known limit.** If a timer's runtime ends while the timer is pending, no later timer is
     armed for that pool, which then stays until `unload`. Only a recognizer that outlives its
     runtime sees this.
   - **Not checked:** the Cell's `speech::` local and wake tests, and the ignored real-model
     test, which needs `LINCE_SPEECH_TEST_CACHE` and `LINCE_SPEECH_TEST_WAV`.
3. **The blob store's eight runtime threads: parked** (`crates/engine/src/blob_sync.rs`,
   `BlobSync::open`).
   - iroh-blobs 0.105.0's `FsStore::load_with_opts` builds its own `new_multi_thread` tokio
     runtime without a worker count, so it gets one worker per logical CPU (8 here), named
     `iroh-blob-store-N`. Its `Options` have no thread setting. Its own collection of unused
     data also wakes that runtime every 60 s (`options.gc`).
   - Round 6 took none of the three ways, because none is clearly safe without a run:
     - **`TOKIO_WORKER_THREADS`, set in lince-next's start-up.** In lince-next's process every
       runtime of the workspace's own sets its worker count (the Cell's, the Simulation
       worker's, the editor's), so in our code the variable would reach only this one. Two
       things stop it from being one safe line:
       - The variable is in the process environment, so every program started from lince-next
         inherits it, and a user's own tokio program would then run with that many workers.
         Each launcher would have to remove it, as they do the Stage's driver settings. The
         launchers are in four crates (the list is under 5), two of the files the Program's.
       - It reaches every runtime built later without a count, in dependencies too:
         `async-compat`'s fallback runtime and `zbus`'s blocking runtime are in `Cargo.lock`.
     - **Opening the store on first use** (the engine only). `BlobSync` would keep its channels
       and open `blobs` through an async getter (a `tokio::sync::OnceCell`): about 15 call
       sites in `blob_sync.rs` and `blob_sync/{files,worker,network}.rs`, and 8 in its tests.
       Three things move to the first blob operation:
       - the sweep of stale tags (`initialize_blob_sync`), which must still finish before the
         first tag is made, so it belongs inside the getter's initialiser;
       - the store's own collection of unused data: what a transfer left when it ended just
         before a shutdown would stay on disk until blob sync is next used;
       - a failed open: today the Cell refuses to start, then the first operation would fail.

       A guard keeps today's behaviour for every Cell that ever had a transfer: open at start
       when the `blob_sync` table has any row (no code deletes its rows).
     - **A worker count in iroh-blobs.** One line (`.worker_threads(n)` on the builder in its
       `store/fs.rs`), but it needs a vendored copy under `crates/vendor` and the root
       `[patch.crates-io]`, which is the coordinator's. It is the only way that changes
       nothing else.
   - Recommended order: the vendored patch, with `main`; else the first-use open with the
     guard. Check transfer speed before and after (the engine's `blob_sync` tests).
4. **Machine-learning and network crates behind features: parked** (not for round 6).
   - ML is all in `fiote`: `tract-onnx`, `phonon-rs`, `candle-core`, `candle-nn`,
     `candle-transformers` and `tokenizers`. They are used by
     `communication/speech/{local,moonshine,wake/features}.rs` and
     `communication/decision/{laya,nli,nli/modern,qwen}.rs`.
   - Network crates:
     - `engine`: `iroh`, `iroh-blobs`, `iroh-mdns-address-lookup`, `iroh-relay` with `server`,
       and `reqwest`;
     - `transport`: `rmcp` client and server, `axum` (already behind its `axum` feature),
       `reqwest` and `iroh`;
     - `fiote`: `openidconnect` and `reqwest`;
     - `cell` turns on `transport`'s `mcp` and `terminal`.
   - Features today: `cell` has `default = []` and `instinct`; `engine` has `instinct` and
     `trust-test-hooks`; `fiote` has only `test-agent`.
   - A speech/ML feature in `fiote`, on by default and forwarded through `cell`, would leave the
     ML code out of a build that turns it off. The peer network (iroh) is the Cell's sync, so the
     likely network candidates are only `iroh-relay`'s server, `rmcp`'s server and
     `openidconnect`.
   - Default features must keep the product's behaviour. Show which builds drop what by running
     `crates/next/scripts/memory-code.py` on each binary.
5. **The engine's command runner** (`crates/engine/src/commands/runner.rs`, `commands.rs`, and
   one line in `crates/next/src/main.rs`; `25b06612`).
   - **What changed.** `engine::commands::set_child_env(fn(&mut std::process::Command)) -> bool`
     keeps a hook in a `OnceLock`; the first one stays. `run_with_timeout` applies it to every
     child right after the command is built, through `command.as_std_mut()`, and before the
     runner's own settings (the working directory, `LINCE_COMMAND_UNLIMITED`, the pipes), which
     therefore win. With no hook nothing changes, and today's program installs none.
   - lince-next installs `lince_stage::gpu::driver_env::remove_from` in `main`, right after the
     Stage's settings are written (under `main`'s one-off; the Program was told the exact
     line). A command a user runs no longer inherits `ANV_DEBUG=no-slab`; a value the user set
     is inherited as before.
   - There is no test of the installed line in `crates/next`. `tests/driver_env.rs` shows the
     shape: a process of its own with one thread, where `set_for_process` runs.
   - **Found and not changed: other backend spawners pass the process environment on**, and
     so, inside lince-next, the Stage's driver variable:
     - fiote's cub (`cub.rs`) and its command tool (`tools/command.rs`);
     - the ACP agents and their terminals (`communication/acp.rs`, `acp/terminal.rs`);
     - transport's own terminal sessions (`terminal.rs`, `terminal/commands.rs`); lince-next's
       sessions go through the adapter's `PtyCommand` and already drop it;
     - the Cell's `xdg-open` (`cell/src/fiote/laboratory.rs`).

     fiote's provider driver clears the environment (`communication/driver.rs`). One hook for
     all of them belongs below the three crates, in `utils`: fiote does not depend on the
     engine.
6. **Others of the same kind: parked** (not for round 6), still to measure:
   - `backend` ×3, the Cell's runtime workers;
   - `lince-edit-journal`, the journal's one writer thread (needed);
   - `async-io`, the `async-io` crate's reactor thread, and `blocking-1`: which dependency
     starts them is not found yet;
   - bounded caches to check: the adapter's 32 joined documents and SQLite's 100 statements per
     connection.
7. **Done early, 28 November: lingua's build script made every build recompile the engine**
   (`crates/lingua/build.rs`; the Program, under `main`'s one-off).
   - **Why early:** it is build-only, nothing of the product changes, and every workstream paid
     for it on every `cargo` call: lingua was rebuilt, then nucleus, store, protein, the engine,
     transport, the Cell and whatever was on top.
   - **The cause.** The script keeps a stamp of what the compiled parser was made from
     (`compiled.inputs` in its output directory) and compiles again when the stamp differs. The
     stamp held cc's `Tool::to_command()` and the archiver's command in debug form, which list
     every variable of the calling shell. Some differ on every call (`INVOCATION_ID`, and the
     `TMPDIR` of each `nix develop` with its four siblings), so the stamp never matched. Every
     call compiled the parser and rewrote `liblingua.a`, which cargo watches.
   - **Now** the stamp holds the compiler's path, its arguments and the variables cc sets for
     it, and the archiver's program and arguments. The variables that do change a compilation
     were already in the stamp one by one (`PATH`, `NIX_CFLAGS_COMPILE` and the rest of the
     script's list). The archive's bytes are the same as before.
   - **Measured** in the Program's snapshot directory (check only, each call in a `nix develop`
     of its own, the machine loaded by the other workstreams' builds):
     - `cargo check -p lingua`: before, 4 calls of 4 compiled the parser and rewrote the
       archive; after, "Fresh" in about 1 s, the archive untouched;
     - a snapshot check of lince-next with nothing changed: before, 8 min 2 s (lingua and the 13 crates
       above it checked again); after, 1.3 to 1.5 s (nothing to do);
     - a changed `CFLAGS` and a changed `parser.c` still compile it again, and undoing either
       gives the first archive back, byte for byte.
   - **Still so:** after a real recompilation of the parser, the next call runs the script once
     more and builds lingua's dependents once more. The archive the script wrote is newer than
     cargo's record of that run. The script compiles nothing that time, and the call after is
     quiet. So each build directory paid twice more after this fix, then no more. Ending that
     too means not watching the archive, or giving it an older time: not done (the one-off was
     the stamp only).
   - A touched `parser.c` with the same text runs the script and compiles nothing: the stamp
     holds the text.

**A Simulation's progress** (`crates/engine/src/karma_preview.rs`,
`crates/simulation/src/karma_preview.rs`, `crates/next/src/adapter/life/karma_runs.rs`;
`869f9396`). Not part of decision #42.

- **Why.** Life's Simulation panel shows a bar and a text from a run's `Progress`, and the
  backend's runner reported none, so the bar never showed.
- **What changed.**
  - The engine: `karma_preview::Progress` (Rule evaluations so far and their limit, simulated
    time covered and the span asked for), `with_progress(observer, future)` and
    `report_progress(progress)`. The observer travels as a task-local. `Engine::act` awaits the
    Simulation service in the caller's own task (`act_at_with_authorship`,
    `preview_karma_proposal`, `Runner::run`, with no spawn between them), so the request (a
    serialised type that denies unknown fields), `Runner::run` and every other caller are
    unchanged. Without an observer a run reports nothing, as before.
  - The Simulation crate: `karma_preview::run` reports after each `session.step()`, beside its
    `yield_now`.
  - The adapter: a Simulation's run wraps its `act` in `with_progress`. Its observer makes at
    most one `Progress` per 16 ms (`runs::PROGRESS_EVERY`), since a run can take millions of
    steps: `done` is the evaluations, `total` the run's evaluation limit (the unit
    `lince_tools_life::karma::sim::progress_text` writes) and `note` the simulated day reached
    ("day 12"). It carries no partial result, so Stop still returns none.
- **Known limits.**
  - If the engine ever runs the Simulation service in another task than the caller's, the
    task-local no longer reaches it and the bar stops showing. Nothing else breaks.
  - Nothing is reported before the first step: the copy of the Cell's data and the opening of
    the session.
  - The bar is evaluations of their limit, as the panel's text says. A run that reaches its
    chosen end early ends with a short bar. `elapsed_ms` and `horizon_ms` are there for a tool
    that wants simulated time instead.
- The live test `adapter::life::live_tests::a_simulation_runs_on_a_copy_and_stop_ends_its_work`
  has not run with it. It does not look at progress.

### What to run first

None of round 6's code has run. Through the guard (the command is under "Build, test, measure"):

| Command | What it covers |
| --- | --- |
| `test -p store --lib trim::` | the trimmer's own test (a 200 ms idle period) |
| `test -p store --tests` | `durable_open` closes and replaces every connection; `seed` opens an in-memory database through `open` |
| `test -p engine --lib commands::` | the runner's hook; it installs one hook for the whole test process, which adds a variable no other test reads |
| `test -p engine --tests` | the tests that close a Store and open it again (`record_edit_recovery`, `karma_schedule_recovery` and others) |
| `test -p lince-fiote --lib speech::` | the thread pools' two tests and the recognizers' |
| `test -p lince-cell --lib speech::` | the Cell's local and wake tests, and its shutdown |
| `test -p lince-simulation --test karma_preview` | the runner with its report in the loop |
| `test -p lince-next --bin lince-next -- adapter::` | the Simulation's step as progress; the Simulation on a Cell, which counts the runtime's alive tasks |

### What to measure

- **Baseline** (the Program's audit, `crates/next/HANDOFF.md` rounds 9–10, P-57 to P-64): about
  215 MB resident at rest in the 1,000-card session; SQLite about 30–41 MB of C heap (the arenas
  `sqlx-sqlite-worker` used first); the Cell runtime's arena about 7 MB of C; 55 threads at rest,
  the backend's about 25: `iroh-blob-store` ×8, `fiote-recognition` ×4, `fiote-speech-0…3`,
  `sqlx-sqlite-worker` ×4, `backend` ×3, `lince-edit-journal`, `blocking-1`, `async-io`.
- **Method:** `crates/next/scripts/memory-audit.sh` (three runs, under the lock: resident at
  rest, the C heap by thread with `memory-heaps.py`, threads at rest). The script takes the lock
  as `program`: run a copy that takes it as `backend`, or ask `main`. Never the owner's data or
  config.
- **The audit samples 10 s after start, and the trim comes 30 s after the last release.**
  Sample again after 40 s of rest, or it still shows four connections.
- **Expected at rest, to confirm:** `sqlx-sqlite-worker` ×1 (was ×4) and less SQLite heap; no
  `fiote-recognition` or `fiote-speech` thread (were 4 and 4); `iroh-blob-store` ×8 unchanged.
- **Latency, so nothing got slower:** a keystroke journaled (about 6 ms before), the first read
  after an open (about 9 ms), a query refresh; and two new cases: the first read after a trim,
  and four reads at once after 40 s of rest.

## Next steps, in order

**First (28 November, round 6):** run and then measure what round 6 wrote without running it:
"Approved by the owner on 27 November" above, "What to run first" and "What to measure". Then the
parked items there, in the order that section gives.

State at the hand-off (26 November, round 4): see "Round 4" below for what landed and how it was
checked. Then, in order (agreed with `main`):
1. **Wire Content's `Request::SaveFile` and `Receipt::Saved`** in the adapter as soon as Content
   adds them (the exact shapes are in "Round 4", sent to `main` on 26 November): one arm calling
   `Engine::save_file` on the Cell's runtime and answering `Receipt::Saved`, plus a live test
   with the engine's table pointed at a temporary data folder (`FileGrants::with_data_folder`,
   never the default, which is the owner's `~/.config/lince` when no override is set).
2. **The ontology's board queries** (Linguas, Concepts, AllAssertions, Terms, Definitions,
   History) in `crates/next/src/adapter/boards.rs`: field ids 36–45 are in the catalogue
   (`crates/next/src/fields.rs`, agreed with `main`); `boards::answered` still closes them with
   "not answered yet". Also `revise_definition` carrying the revision the user read.
3. **The peer endpoint at rest**: with local discovery off (the development Cell's setting has
   expired) the whole Cell rests at 1.3–1.4 wake-ups a second. Measure mDNS on: give the idle
   test's `LINCE_IDLE_LOCAL` a value that forces it on (`Wire::set_local_discovery(true)`) and
   run `measure-idle.sh` with it; its cadence is 700 ms. If it costs much, options for the owner:
   a slower cadence while nothing is being paired, or local discovery on only while pairing (the
   product's `local_until`). Then lince-next's whole process at rest with the Program.
4. Storing the history measurement with a document's snapshot would remove most of the first
   read's remaining 8–10 ms (DECISIONS-BUS D1.4).
5. The Stage's grants kept across restarts (`Grant::kept`): store them when the Stage's picker
   mints them; a file tree for a granted folder if the editor needs one.
6. `cargo check -p transport --features axum`; remeasure typing through the adapter after
   changes (DECISIONS-BUS "The adapter round" 6); coalesce body persistence, then D8, when the
   owner's priority allows.

## Round 4 (26 November)

Commits: 6d696620 (the sync runner gate), 5db1d61c (file grants and `Engine::save_file`),
bff89ed1 (transport: an unused `mut` without debug assertions, latent since d13378ff, which
stopped the Program's `--profile fast`), and the adapter's commit with this hand-off (the
allowlisted actions, Sand packages, the ontology's Linguas and concepts, `Request::SaveFile`,
field ids 36–54). Decisions: DECISIONS-BUS "File grants and saving files", "Content's
allowlisted actions", "Sand packages and the ontology's lists", and "The Cell at rest" (the
round-4 figures at its end).

- **The Cell at rest, measured** (DECISIONS-BUS "The Cell at rest, continued"): 20.4–20.9
  wake-ups a second before the gate, **1.3–1.4 after** (no statement, 0.3 ms CPU a second;
  target under 5). Local discovery is off in the development Cell (expired setting), so the
  bound endpoint and everything else share the 1.4; mDNS when on is not measured yet.
  Re-measure: build `test -p lince-cell --test idle --no-run`, copy the binary out of the target
  directory, then `crates/cell/scripts/measure-idle.sh <out> name=<binary>[:ENV=VALUE,…]…`
  inside the development shell (it takes and releases the lock itself).
- **The sync runner gate** (`cell::sync_runner`): its pass is gated on `Engine::social_has_work`
  like every peer worker; with nobody to sync with it waits for a change (at most
  `pace::IDLE_CEILING`). The loop is generic over the pass (`sync_runner::run`), so its rests
  are tested without a wire: `a_resting_runner_syncs_within_a_second_of_a_peer_arriving`,
  `a_runner_with_peers_keeps_its_catch_up_interval` (with `pace`'s two: `test -p lince-cell --lib
  -- sync_runner pace`, 6 pass).
- **File grants** (`engine::file_grants`, `Engine::save_file`, `Engine::fetch_bytes` for file
  sources): 10 tests (`test -p engine --lib file_grants`). Content's bus has `Request::SaveFile`,
  `Receipt::Saved` and `SaveOutcome` (Content, 26 November); the adapter answers them
  (`adapter::save_file`, live test `files_are_saved_whole_only_over_the_bytes_they_were_opened_with`).
  The Stage mints grants (`engine.file_grants.mint(path, Mode, Scope, Origin, kept)`) in its next
  round. **Tests must never use the default table** (no data-directory override means the owner's
  `~/.config/lince`): the adapter's live harness points it at its temporary directory.
  Round 5 (the Program, under `main`'s one-off while this workstream is paused): `FileGrants::restore(token,
  path, mode, scope, origin)` puts a kept grant back under its own token after a restart (checked
  again as `mint` does, `kept: true`, refused over a token in use; test
  `a_kept_grant_is_restored_under_its_own_token`); the Program stores the kept grants and restores
  those of requesters still pinned (lince-next P-39). The engine builds only with the compiler wrapper
  (`RUSTC_WORKSPACE_WRAPPER`, rust#110338).
- **Allowlisted actions** (`adapter/actions.rs`): `create-record` (kind `sand` → the engine's
  validated `CreateCustomComponent`, kind `plain` → `CreateRecord`), `sand-package` `receive`.
- **Sand packages** (`adapter/packages.rs`): catalogue and package queries, a row's id standing
  for the package; live test `this_organs_packages_are_listed_and_inspected_by_their_row`.
- **The ontology**: Linguas and Concepts answered (`boards::linguas`, `boards::all_concepts`,
  `store::linguas::counts`); live test `the_ontologys_linguas_and_concepts_are_answered_and_follow_its_actions`.
- **The wrapper-less check of the engine** (6dce6133's `directory.rs` fix) is not run: a build
  without `RUSTC_WORKSPACE_WRAPPER` in `target/next-backend` would overwrite the workspace
  crates' artifacts that every wrapper build (the Program's included) then rebuilds; run it as
  `check -p engine` (separate check artifacts), when the machine is free, or in a target
  directory of its own.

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
