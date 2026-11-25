# lince-next — hand-off

The program of the new interface core (`lince-next`): it opens the saved scene, starts the
Stage, Content, Dynamics and the backend in one process, connects them, and runs the workloads
that measure them. Design: `.agents/reports/interface-architecture/04-tuned-architecture.md`
(`05n` threads and queues, `05h` start-up, `05o` the workloads). Every choice that fills a gap
in the design is in [`DECISIONS.md`](DECISIONS.md) (J-* for the journal and scene, P-* for the
program); this file does not repeat them.

Owned paths: `crates/next` (except `src/adapter/**`, which moves to the Backend workstream with
its next round), `crates/journal`, `crates/scene`.

## State (24 November, evening)

| Part | Built | Tested | Measured |
| --- | --- | --- | --- |
| Saved scene (`crates/scene`) | yes, with Member overrides of derived cards (J-22) | 16 tests | — |
| Journal (`crates/journal`) | yes: framed ops, 50 ms durability, snapshots, recovery, undo receipts | 30 tests (+1 ignored); SIGKILL loses ≤ 0.12 ms of committed work (load 7–15) | fdatasync under build load: mean 26 ms, max 885 ms |
| Backend adapter (`src/adapter`) | yes: the Backend's revisioned rows translated for Content's bus; scalar edits journaled | adapter tests against the backend's own `Feed`; headless check: 6,012 fields equal to a fresh snapshot | headless, debug backend under load (not gate figures) |
| Tools (`src/tools.rs`) | yes: tools installed; relation cards from the Area's saved card definition | 2 tests | — |
| AccessKit thread (`src/access.rs`) | yes | 2 tests | tree of ~1,100–1,400 nodes |
| Program windows (`src/programs.rs`) | yes: Compositor as the Stage's extension; input; Xwayland; drops; capture; explicit sync | end-to-end test with a real Wayland client (frame offset) | ghostty smoke run |
| Fixtures (`src/fixtures.rs`) | yes: 1,300 Records, 2,000 links, the daily scene, the relation Area | 3 tests | 138 s through the engine (debug) |
| Window (`src/window.rs`) | yes: H3 through the Stage's pointer input; H1 on a stand-in physics world | 2 tests | smoke run; the measurement under the lock is running |

Figures so far (dev data dir, debug backend, frame path at opt-level 3, other builds running):
e2e on the null host — snapshot 265 ms after subscribe, first settled frame 865 ms, 40 live
cards; a window smoke run in Niri — pan 240 frames 1 late, drag 243 frames 0 late, Stage CPU p50
0.27–0.40 ms, GPU 0.2–2.0 ms. They are not gate figures: the gates are measured with
`scripts/measure-window.sh` under the measuring lock.

## Uncommitted or half-done

- `src/window.rs`, `src/e2e.rs`, `src/programs.rs`, `scripts/build-measure.sh`, `DECISIONS.md`
  (P-24…P-26): start-up without waiting for the Cell, local echo, zoom per wheel step, overrun
  timing, explicit sync, capture glue. Written, not yet compiled: the shared target was blocked
  and then partly deleted by the machine's disk-pressure cleanup. Next build compiles them.
- The relation view's cards are placed by a stand-in (P-22) and moved by a stand-in physics
  world (P-15). The Stage now places spawned cards with graph arrangements through Dynamics and
  saves user changes through a `BatchSink` (J-21): switch to it, drop the stand-ins.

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
crates/next/scripts/measure-window.sh <bin> <out-dir>     # takes the lock, waits for quiet, 3× H3 + 3× H1
```

Keep at least 35 GB free on /home/user/git (07 §3): below 25 GB a service deletes the oldest
files of `target/` and of the owner's Lince directories.

## Interfaces

- **Stage** (`lince-stage`): `Stage::new`, items, views, cameras, edges, `run_with(extension)`;
  the program's extension (`window.rs` `Placer`, `programs.rs` `Programs`) adds the cards on the
  Stage thread and runs the Compositor; `StageCtl` for scripted input and probes.
- **Content** (`lince-content`): `Content::new(grants)`, the field catalogue, `BusEnds` (bus
  ring, requests, acknowledgements, access sink and actions), `Content::run`.
- **Components** (`lince-components`): `Tools::install`, card templates.
- **Dynamics** (`lince-dynamics`): today a stand-in world for H1 (`physics.rs`).
- **Compositor** (`lince-compositor`): the Wayland server inside the Stage's loop.
- **Backend**: `cell::Cell` in process, one local `transport::Session` (the adapter).
- **Journal and scene**: `Journal::open`, `Sender` as `BatchSink`, `Scene`, `SceneOp`.

## Open questions and known issues

- The dev Cell takes 10 s to open under build load; start-up figures need the optimised backend.
- The 91 ms Stage compose overrun of the smoke run: at start-up or between phases (no phase
  counted it); the new records give its time.
- Clippy of lince-next must run with `--no-deps` (dependencies' lints are other workstreams').

## Next steps, in order

1. Measurement under the lock with the existing binary (H3, H1; running).
2. Rebuild with P-24…P-26, commit, measure start-up, local echo, zoom per step.
3. The relation view on the Stage's Spawn with graph arrangements through Dynamics and the J-21
   sink (journal sender wrapped to fill Member uids; `set_*_pid` on mapping); H1 on that path.
4. The owner's priority: the whole program on the workload suite (H1, H2, H3, the daily scene,
   text-heavy views, images, video windows, typing while the canvas moves, idle) and thread
   priorities (frontend threads above backend work).
5. Then: the scene's screen-pinned element properties (05u #38: Pin with anchor and offset,
   Visibility, Layer) and default elements; Stage · shell's new program-input variants and drags;
   World's typed scene additions; installs of new tool crates; the DRM host entry point.

## The backend adapter (`src/adapter/**`)

Owner until now: the Backend boundary workstream. Its decisions are in
[transport's DECISIONS-BUS.md](../transport/DECISIONS-BUS.md) (the adapter's are under "The
adapter round"); the backend side's hand-off is [crates/transport/HANDOFF.md](../transport/HANDOFF.md).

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

### Build and test

The adapter lives in the `lince-next` binary crate; through the guard (see transport's hand-off for
the full command, target `target/next-backend`):

```
cargo test -p lince-next --bin lince-next -- adapter:: fields::
```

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

1. A live test per board query (each against a Cell), and a finer re-run rule than "every fact
   batch" for completions and assertions. Remeasure typing (`adapter::live_tests::keystroke`,
   ignored; run in the development shell, it needs its libraries) after any change to the path.
2. The ontology's board queries (Boards' commit 4cdb1239). With them, append Boards' nine
   ontology field names (`visibility`, `concept_count`, `organ_count`, `permanent`, `parents`,
   `linguas`, `language`, `preferred`, `personal`) to `src/fields.rs` as ids 36–44 (the same
   one-off exception as ids 18–35, agreed with `main`) and extend its uniqueness and density
   test. Also `revise_definition` carrying the revision the user read, so a concurrent revision
   is refused rather than overwritten.
3. Concept and assignee changes (`Request::Change`), when the backend's change request has them.
