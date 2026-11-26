# lince-next — hand-off

The program of the new interface core (`lince-next`): it opens the saved scene, starts the
Stage, Content, Dynamics and the backend in one process, connects them, and runs the workloads
that measure them. Design: `.agents/reports/interface-architecture/04-tuned-architecture.md`
(`05n` threads and queues, `05h` start-up, `05o` the workloads). Every choice that fills a gap
in the design is in [`DECISIONS.md`](DECISIONS.md) (J-* for the journal and scene, P-* for the
program); this file does not repeat them.

Owned paths: `crates/next` (except `src/adapter/**`, the Backend workstream's since 24
November; its section is below), `crates/journal`, `crates/scene`.

## State (25 November)

| Part | Built | Tested | Measured |
| --- | --- | --- | --- |
| Saved scene (`crates/scene`) | yes, with Member overrides of derived cards (J-22), and pins with offsets, visibility rules and layers for any placement (J-23) | 17 tests | — |
| Journal (`crates/journal`) | yes: framed ops, 50 ms durability, snapshots, recovery, undo receipts; the placement's second layout under new tags (J-23) | 31 tests (+1 ignored); SIGKILL loses ≤ 0.12 ms of committed work (load 7–15) | fdatasync under build load: mean 26 ms, max 885 ms |
| Backend adapter (`src/adapter`) | yes: the Backend's revisioned rows translated for Content's bus; scalar edits journaled | adapter tests against the backend's own `Feed`; headless check: 6,012 fields equal to a fresh snapshot | headless, debug backend under load (not gate figures) |
| Tools (`src/tools.rs`) | yes: tools installed; the relation Area declared a Protein Area, its cards from the Area's saved card definition | 2 tests | — |
| AccessKit thread (`src/access.rs`) | yes | 2 tests | tree of ~1,100–1,400 nodes |
| Program windows (`src/programs.rs`) | yes: Compositor as the Stage's extension; input; Xwayland; drops; capture; explicit sync | end-to-end test with a real Wayland client (frame offset) | ghostty smoke run |
| Fixtures (`src/fixtures.rs`) | yes: 1,300 Records, 2,000 links, the daily scene, the relation Area | 3 tests | 138 s through the engine (debug) |
| Window (`src/window.rs`) | yes: the relation view through the Stage's graph path with the Dynamics thread (P-27); the journal as the Stage's sink (J-21); H3 and H1 through the Stage's pointer; time to rest; per-input latency; slow frames; Content and the Cell started with the window (P-32); void phases marked (P-34); `--terminal`, `--editor`, `--elements`, `--snapshot` scenarios | 7 tests | g1, g2 (below); round 3: see "Round 3" |
| Default elements (`src/elements.rs`) | yes (P-31): seeded once per workspace, restored on the Stage's thread before the first frame, declared in Content; moves saved as pins | 5 tests, one on the null Stage across a restart | `check-elements.sh` (round 3) |
| Terminal (`window.rs`, P-33) | yes: sessions start their program through the Backend's `adapter::terminal`; a monospace face | — | `VARIANTS=terminal` (round 3) |
| Programs' fullscreen (`src/programs.rs`) | yes: a program's fullscreen request fills the output above the pinned controls | — | — |
| Thread priorities (`src/priority.rs`, `src/backend.rs`) | yes (P-28): raised where granted, else the backend lowered by 10 from the process's own nice value | 2 tests | being measured with the backend busy |

Figures under the lock, g1 (25 November; `target/next-runs/g1`; lince-next @f1c46a03, the
graph path, debug backend, frame path at opt-level 3, in its own scope (P-29) at nice 5; Niri
window 1,920×1,052 at 60 Hz; load 1–5, package 88 °C; median of 3):

- H3: first frame showing the saved scene 428 ms, Cell open 1.32 s, cards shown 1.52 s, first
  live content 1.53 s; the layout rests 0.5 s after the cards show and 10.7–11.0 s after a drag;
  pan and drag 0 late (GPU p50 3.7 and 5.0 ms); zoom per step 32/32, p95 24.0 ms; local echo
  p95 19.2 ms (gate 33.4 ms); input device → flip p50: motion 16.2 ms, wheel 7.4 ms, key 2.6 ms;
  no input lost a period; no overrun but the start-up compose (9.2 ms).
- H1: the card picked up by the pointer at the overview; drag+pan and settling 0 late (GPU p50
  6.5 ms, p99 10–13 ms); rest 0.5 s after the cards show and 10.6–10.9 s after the drag (the last
  5 s: 30–60 bodies creeping at about 17 units/s); Dynamics steps max 2.4 ms, 0 late ticks.
- The smoke runs' compose stalls (0.6–1.9 s) did not recur under the lock in the scope: they
  were the machine (swap and IO pressure).
- Priorities with the backend busy (p1, p2): 6 busy tasks, no difference; 12 busy tasks (the
  backend tops out at its 4 SQLite workers), off → on: lost periods 0.26% → 0.10%, frame
  interval p99 28–31 ms → 20 ms, echo max 36 → 21 ms, overruns 2 → 0.

Session g2 (25 November evening; `target/next-runs/g2`; @d829e2f3 with Dynamics' local reheat,
21cecd57; same conditions): the layout rests about 2.4 s after a drag (H3 2.43–2.61 s, H1
2.25–2.55 s; 10.7 s before the reheat); at rest the frontend does no work: 10.7 ms of CPU and 318
wakeups a second in all, every one of them the backend's (the Cell's runtime threads 172/s, its
SQLite workers 137/s; the Stage, Content, Dynamics, raster, access and journal threads 0);
typing while the canvas moves: key → flip p50 15 ms, p95 22 ms, no period lost. One run's echo
phases ran while Niri was not showing the window (frames never presented, latch → flip 991 ms,
the host's timeout): left out.

### Round 3 (25 November, evening)

Tests at the round's commit: lince-next 65 pass, 4 ignored (23:54); the Stage's lib and null
tests 289 pass in 22 binaries (23:25, covering the Stage's `dyn_watch`).

- Default elements (P-31), `check-elements.sh` under the lock (21:44, debug backend, 1920 × 1052
  window at 60 Hz; `target/next-runs/r3-elements`): seeded once (8 placements), restored in every
  later run exactly where the saved pins put them (corner mark (11, 1041), toolbar (380, 1028));
  first frame 385–435 ms, elements live (the corner mark's hit map in a flipped frame) 418–479 ms,
  Cell open 0.96–1.17 s (1.32 s in g1: it now opens in parallel, P-32). The move and the removal
  of that run pressed the toolbar between its controls, where it is transparent: the presses
  reached a graph card under it (dragged, then removed; neither is saved). Fixed (the press is on
  the Edit toggle) and run again at 23:00 (`target/next-runs/r3-elements-2`, the window on the
  1366 × 768 laptop panel, 1366 × 740): the toolbar moved (one batch, its pin), came back where it
  was put after a restart, moved back (one batch), was removed by the user's path (Ctrl + right
  click, Delete, the dialog's Delete from the keyboard: one batch) and stayed removed after a
  restart (7 elements). First frame 355–599 ms, Cell open 0.81–0.97 s; elements live 841–1100 ms,
  later than at 21:44 (418–479 ms): Niri opened that window off screen on the narrow panel until
  `window.sh` focused it, and a window it does not show composes frames it never presents (the
  record now has `first_presented_ms`, and `window.sh` focuses the window as soon as it exists).
  To confirm with the next build.
- Programs natively under Niri (`programs.sh`, 22:02–22:08, the machine not quiet: builds
  running, see `not-quiet.txt`; `target/next-runs/r3-programs`): Firefox 160 with a fresh profile
  playing the local 1080p60 H.264 video, windowed (1920 × 967): 60.0 frames a second decoded,
  dropped 17 (13–99) of about 1,700 in 28 s, Firefox's process tree 0.69 cores (0.59–0.90);
  fullscreen: one run played (98 dropped of about 2,100, 0.23 cores), two stalled paused after the
  transition (the page now resumes playback); vkcube ran at the display's rate (its timing record
  was lost to a missing `bc`; fixed). The same inside lince-next is the next step.
- Terminal and editor (`VARIANTS="terminal editor"`): `target/next-runs/r3-te`.
- The graph path and H1 with the debug backend: `target/next-runs/r3-debug`.

Earlier, m2 (24 November, stand-in layout): first frame 515 ms, local echo p95 18.3 ms, H3 pan
GPU p50 3.4 ms, H1 GPU p50 5.0 ms. Gate figures still need the optimised backend
(`--profile fast`).

## Uncommitted or half-done

- Round 3 (25 November, evening) is committed: the default elements (P-31), Content and the Cell
  started with the window (P-32), the terminal's registration (P-33), void phases and the told rest
  watch (P-34, with the Stage's `dyn_watch`), programs' fullscreen, the workload scenarios (P-35)
  and their scripts. Measured so far: the restart check and the native programs (see "Round 3");
  not yet: the terminal, editor and images windows, the graph path and H1 again, the programs
  inside lince-next, and the optimised backend (`--profile fast` not built yet).
- Removing an element: the Program carries out the deletion dialog's `DeleteItems` at the end
  of each Content turn as `World::remove` (`elements::carry_out`, closing a removed terminal's
  session); the Stage saves the removal (DS-36). `lince_controls::screen::take()` (the tutorial's
  highlight) is not drained yet.
- Images through Fetch: the "many images" workload is written (`--images N` over
  `World::image_source`; `scripts/make-pictures.py N` writes the pictures under `cell/files/`);
  `VARIANTS=images` measures it.

## Build, test, measure

All cargo commands go through the shared guard (07 §4); the scripts do it.

```sh
# Inside the repository root:
nix develop .#interface -c crates/next/scripts/build-measure.sh build          # debug backend, frame path opt-level 3
nix develop .#interface -c crates/next/scripts/build-measure.sh test
nix develop .#interface -c crates/next/scripts/build-measure.sh clippy --all-targets --no-deps
nix develop .#interface -c crates/next/scripts/build-measure.sh build --profile fast   # backend optimised too (gate figures)
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-journal CARGO_BUILD_JOBS=2 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh program test -p lince-scene -p lince-journal

# Runs (inside the dev shell, for the libraries). The data directory defaults to
# ~/.local/share/lince-next/dev and is never the owner's Lince directory.
lince-next fixtures [--fresh-scene]
lince-next headless --record out.json
lince-next e2e --record out.json
crates/next/scripts/window.sh <bin> out.json -- [--physics] [--program CMD] [--xwayland]
#   [--elements] [--terminal --compositor] [--editor] [--snapshot] [--no-script] [--seconds N]
crates/next/scripts/measure-window.sh <bin> <out-dir>     # takes the lock, waits for quiet; 3 runs of each of $VARIANTS (default: cards h1 h1-b2b; also terminal, editor); a run with a void phase is run again (P-34)
crates/next/scripts/check-elements.sh <bin> <out-dir>     # the default elements across three restarts, with pictures
crates/next/scripts/programs.sh <bin> <out-dir>           # programs natively and inside lince-next ($VARIANTS, $RUNS, $SECONDS)
PKG=lince-stage crates/next/scripts/build-measure.sh test --lib --test graph_null   # another package with the same settings
```

Keep at least 35 GB free on /home/user/git (07 §3): below 25 GB a service deletes the oldest
files of `target/` and of the owner's Lince directories.

**Launching programs: never fork.** Forking a process of about 1 GB copies its page tables under
the mmap lock (about 10 ms per GB, stalling every thread that faults meanwhile) and write-protects
every page (the Stage takes minor faults afterwards). Every launch from lince-next uses
`std::process::Command` without `pre_exec` (posix_spawn) or `exec`: the start-up re-exec in
`main.rs` (`exec`, before any thread) and the `--program` children in `window.rs` do. Not yet:
Xwayland, started by the vendored smithay with a `pre_exec` that clears CLOEXEC on the passed
fds (`crates/vendor/smithay/src/xwayland/xserver.rs`, the Compositor's), so it forks.

`window.sh` runs lince-next in a scope of its own (P-29: no swap, 1 GB kept from reclaim,
CPUWeight 1000), recorded in `<out>.launch.json`; `LINCE_NEXT_SCOPE=0` runs it directly. The
same launch is a candidate for the product's session (the frontend's pages must not be swapped
out while idle). Our agent sessions run at nice 5, and so does the measured program; the
owner's desktop runs at 0.

## Interfaces

- **Stage** (`lince-stage`): `Stage::new`, items, views, cameras, `bind_member`, the saved
  scene's ids (`set_workspace_pid`, `set_item_pid`, `set_window_pid`) and sink
  (`set_batch_sink`), `run` or `run_with(extension)` (`programs.rs` `Programs` runs the
  Compositor); `StageCtl` for scripted input and probes (`Pointer`, `Sweep`, `Probe`, `ItemBox`,
  `Latency`: the per-input trace, DS-24); `StageStatus::dyn_awake` for time to rest.
- **Content** (`lince-content`): `Content::new(grants)`, the field catalogue, `BusEnds` (bus
  ring, requests, acknowledgements, access sink and actions), `Content::run`.
- **Components** (`lince-components`): `Tools::install`, `Tools::declare` (the Protein Area:
  query, graph arrangement, cards spawned `AfterPhysics`, arrows), card templates.
- **Dynamics** (`lince-dynamics`): `spawn(Config, Links::from_wire(ends))`; its worlds come
  from the Stage.
- **Compositor** (`lince-compositor`): the Wayland server inside the Stage's loop.
- **Backend**: `cell::Cell` in process, one local `transport::Session` (the adapter);
  `Backend::open_at` opens it with its threads lowered (P-28), `Backend::load` keeps it busy for
  measurements.
- **Journal and scene**: `Journal::open`, `Sender` as `BatchSink`, `Scene`, `SceneOp`.
- **Workspace tools** (`lince-tools-workspace`, the Elements workstream's): `Workspace::defaults`,
  `install`, `declare`, `model().take_ops()`; `elements.rs` is the Program's side: `seed`,
  `saved`, `place` (Stage thread), `declare` and `carry_out` (Content thread, through Content's
  `World::on_turn_end` and `World::remove`).
- **Stage status**: `StageStatus::dyn_watch` (a thread unparked when `dyn_awake` changes; the rest
  watch), `set_dyn_awake`.
- **Terminal**: `Tools::sessions.set_on_open` → `adapter::terminal::start` (the Backend's).

## Open questions and known issues

- The dev Cell opens in 1.3 s after a run without edits; the slow open after saved edits was
  fixed by the Backend (b9aaee4e).
- The backend wakes about 309 times a second at rest (Cell timers, periodic SQL: the Backend's).
- The corner mark lies under the toolbar it reveals (both pinned bottom-left, same layer, the
  toolbar above): once the toolbar shows, presses there reach the toolbar, so the corner mark
  can be moved only once the toolbar is off it (the Elements workstream's layout).
- The tutorial's card is a default shown always over the whole output (transparent where it has
  no region); `--snapshot` pictures show what it draws without a lesson.
- The measured terminal runs `bash --noprofile --norc` until terminals are saved placements with
  their own command (P-33).
- Clippy of lince-next must run with `--no-deps` (dependencies' lints are other workstreams').

## Next steps, in order

1. The real-program workload set, three runs each, with the debug backend and with the optimised
   one (`build-measure.sh build --profile fast`, binary in `target/next-backend/fast`):
   `VARIANTS="cards h1"`, `VARIANTS="terminal editor"` (`scripts/measure-window.sh`), and the
   programs' windows natively and inside lince-next (`scripts/programs.sh`: Firefox playing a
   local 1080p60 video windowed and fullscreen, vkcube, several programs while the canvas pans;
   at 60 Hz). Split each into sessions of at most 12 minutes under the lock.
2. The other operations of the workspace tools (`Op::CreateWorkspace`, settings, bindings, the
   tutorial) and the workspace model they read.
3. `VARIANTS=images` (100 pictures through Fetch), three runs.
4. Content's round-4 items for the Program (from `main`, 25 November, 23:40): `Kind::Composition`'s
   default placement, 1,000 × 900 (where the Program places a new item of a kind, with
   `Op::AddItem`); CC12, custom Castles: drain `components::castles::Castles::take_ops()` in the
   turn-end hook (`Save { name, items }`: capture the items, the Areas they link, layout children
   and group members, positions relative to the group's centre, written off the Content thread
   into a Custom Castles directory inside the dev data directory — at most 4 MiB a file, 256
   files, 32 MiB in all; `Add { file }`: place them at the camera's centre with new ids;
   `Delete`, `Refresh`), answering through `World::poster()` with `castles.set_list` and
   `castles.done`.
5. World's typed scene additions (MaterialSpec, LightSpec, TerrainEffectSpec, model and splat
   scale; codec tags as J-23 did; testkit): the exact fields are to come from the World
   workstream (its W-11, W-14, W-33, W-62 name the product types they follow).
6. The workspace model for the Elements' tools (`Model::workspaces`, settings, store catalogue,
   licences, command table, bindings, lesson, Overview's items) and translating its other `Op`s.
7. Later: raising the Stage's threads once the owner grants `05u` #37 (P-28); restoring the
   daily workspaces' native items through the tools; the DRM host entry point.

## The backend adapter (`src/adapter/**`)

Owner until now: the Backend boundary workstream. Its decisions are in
[transport's DECISIONS-BUS.md](../transport/DECISIONS-BUS.md) (the adapter's are under "The
adapter round"); the backend side's hand-off is [crates/transport/HANDOFF.md](../transport/HANDOFF.md).
Terminal sessions (25 November, fd985485): `adapter::terminal::start(io, Program { cols, rows, .. })`
gives a Content terminal session its program (the user's shell on a pseudo-terminal started without
a fork, two threads, no timer); the Program calls it from Content's on-open hook. Its hand-off and
measurements are in [crates/transport/HANDOFF.md](../transport/HANDOFF.md) ("The terminal's backend side").

### What it is

The adapter joins Content's store and the Cell: one task on the Cell's runtime with one local
`transport::Session`, so translation happens on Cell threads, never on Content's (`02b` §5.6).
`adapter::start(handle, cell, out, interner) -> AdapterLink` starts it. Content's requests arrive
on `AdapterLink::requests`; its acknowledgements on `AdapterLink::acks`; the adapter's messages go
to a `BusOut` (Content's wire mailbox, or a `RingOut` for checks). `AdapterLink::stats` counts what
it did (`AdapterStats`).

| File | Contents |
| --- | --- |
| `mod.rs` | the task: requests, the session's answers, receipts, the run loop |
| `rows.rs` | Record uids ↔ Content's ids (`Interner`: an id is the backend's row key of the uid); JSON values as Content's |
| `translate.rs` | the backend's snapshots and deltas as Content's; Content's demand as the backend's |
| `text.rs` | titles and bodies as collaborative text: rebasing byte splices, the per-document state |
| `boards.rs` | Boards' typed queries, computed by the adapter |
| `tests.rs` | the translation against the backend's own feed |
| `live_tests.rs` | the adapter against a Cell (a temporary database with its edit journal) |

What each request becomes:

- **Subscribe**: a Protein (with an optional `"arrange"`) becomes a `Watch`; snapshots and deltas
  are checked against a replica (`nucleus::rows::Mirror`) and translated; a gap asks for `Resync`.
  A query Boards' parser reads (`lince_tools_boards::queries::parse`) is a board query: notices,
  a Record's assertions, completions of concepts and Records (at most 12), a month of an Area
  (calendar), a Record's threads, a thread's messages. The adapter computes each on the Cell's
  runtime (off its loop), feeds the result to a `nucleus::rows::Feed` (so windows,
  acknowledgements and resynchronisation work as for watches), and computes it again on the sync
  events that may change it; the notice log wakes it through `utils::diagnostics`. The ontology's
  queries (Linguas, Concepts, AllAssertions, Terms, Definitions, History) are closed with "not
  answered yet".
- **Mutate**: quantity, dates and slug go through the edit journal (`ClientMessage::Edit`):
  `MutationJournaled` when the journal's flush returns, `Mutation` when applied. A title or body
  is a write to the Record's document (below), with the same two receipts.
- **TextOps** (Content's byte splices, C-12): applied to a replica of the Record's document
  (`transport::text_replica::TextReplica`, joined with `CollabJoin`), as the replica's own Loro
  operations; once no request is queued, each changed document leaves as one journaled
  `Mutation::Text` (applied in place by the Cell, D6). Receipts: `Journaled { through }` when the
  journal's flush returns, `Synced { through }` when applied. The Cell's own changes
  (`CollabChange`) merge into the replica and reach Content as `Body::TextOps`; if Content's text
  was not the replica's when its operations arrived (a change it had not yet seen), the operations
  are rebased over the difference and Content gets the difference rebased over them
  (`text::transform_lists`). An update the Cell refuses makes the adapter join the document again
  and show Content the Cell's text. At most 32 documents stay joined; the least recently edited
  idle one is left first.
- **Action**: Boards' typed actions (`lince_tools_boards::outbox::Action::parse`): `assert`,
  `retract`, `number` through the edit journal; `create_thread`, `create_message` as engine actions
  whose receipt names what they made; `stop` to Fiote. The ontology's: `create_lingua` (a private
  Vocabulary owned by the Organ this Cell manages), `create_concept`, `set_identity`, `add_term`
  and `revise_definition` (against the newest version: the action does not carry the revision
  the user read), with what they made in the receipt. A variant Boards adds later, or other JSON,
  is refused.
- **Fetch / CancelFetch**: `engine::Engine::fetch_bytes`: a description asset (`asset:…`), a file
  under Lince's data directory (`files/<path>`, never outside it), or an http(s) address; at most
  64 MiB local and 4 MiB remote, and never more than asked; eight at once. A cancelled fetch is
  aborted and not answered.
- **Change**: the quantity is journaled; concept and assignee changes are refused (P-17).
- **Create**, **Delete**: engine actions. **Summaries**: titles already seen.

### State

Committed in 2cc92467 (24 November, evening). Tests: `adapter::` and `fields::` 24 pass, among
them live tests against a Cell with its edit journal (titles and bodies with both receipts, the
Cell's change reaching Content and typing merging with it, a rebase, Boards' thread and message
actions with created ids, fetch limits and containment); the board queries have unit tests only
(ranking, which changes re-run them, dates), no live test yet. `cargo check` of the binary is
clean. The field catalogue (`src/fields.rs`) names Boards' 18 fields as ids 18–35 (a one-off
exception agreed with the Program through `main`).

Measured (debug, quiet, under the lock; DECISIONS-BUS "The adapter round" 6): typing one
character into a 100 KB body, keystroke to journaled p50 about 6 ms (p95 7 ms), keystroke to
applied p50 18 ms (p95 25 ms). The apply is mostly SQLite writing the whole body per keystroke.

**Round 4 (26 November, 478874cf):** `Request::SaveFile` → `Engine::save_file` → `Receipt::Saved`
(file grants, `05u` #40); `Request::Action`'s allowlist (`actions.rs`: `create-record` of kind
sand → the engine's validated `CreateCustomComponent`, plain → `CreateRecord`; `sand-package`
receive by a catalogue row's id); Sand packages as board-style queries (`packages.rs`, a row's id
standing for the package); the ontology's Linguas and Concepts answered; field ids 36–54 (agreed
with `main`). `adapter::` and `fields::`: 39 pass (4 ignored measurements), with live tests for
each of these. The live harness points the engine's file grants at its temporary directory:
**never let a test use the default table**, which without a data-directory override is the
owner's `~/.config/lince`. Decisions and details: transport's DECISIONS-BUS and HANDOFF "Round 4".

### Build and test

The adapter lives in the `lince-next` binary crate; through the guard (see transport's hand-off for
the full command, target `target/next-backend`):

```
cargo test -p lince-next --bin lince-next -- adapter:: fields::
```

Build it with the Program's frame-path overrides (the list in `scripts/build-measure.sh`, with
`CARGO_INCREMENTAL=0`) so its artifacts are shared, through the guard as `backend`, and inside
the development shell: outside it the test binary does not link (`-lxkbcommon`).

`adapter::live_tests` opens a Cell database in a temporary directory; the fetch test points
Lince's data directory (a process-wide setting) at it.

### Known issues

- Content's text session is interim (C-12): it applies remote operations at their positions with
  no rebasing of its own. A remote change that reaches Content while it still holds operations it
  has not sent can land a few characters off; the adapter rebases what it can see. Content's
  session also starts from the value shown when the editor attached: a change between that moment
  and the first operation is only rebased when the adapter has already shown that value.
- Board queries: threads and messages are ordered by the Records' creation (the include orders
  by the link's); message authors are the message's own or its Organ's name; the calendar takes
  whole months (Boards ask the 1st to the 1st); completions and assertions are computed again on
  every fact batch while shown.

### Next steps, in order

1. The ontology's remaining board queries (`boards.rs`): Terms (`store::vocabulary` terms of a
   concept: `name`, `language`, `preferred`, `personal`), Definitions (`definition`, `revision`,
   `created_at`), AllAssertions (the assertion rows of every subject) and History (`head`, `body`,
   `amount`, `revision`, `created_at`); then the field writes the ontology's lists offer
   (renaming a Lingua or concept, `linguas` and `parents`, term fields) mapped in `edit`, and
   `revise_definition` carrying the revision the user read.
2. A live test per remaining board query, and a finer re-run rule than "every fact batch" for
   completions, assertions and the ontology's lists. Remeasure typing
   (`adapter::live_tests::keystroke`, ignored) after any change to the path.
3. Concept and assignee changes (`Request::Change`), when the backend's change request has them.
