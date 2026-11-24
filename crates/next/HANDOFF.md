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
