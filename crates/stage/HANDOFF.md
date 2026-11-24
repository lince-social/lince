# `lince-stage` — hand-off

The Stage of the new interface core: the thread that owns the scene, the frame clocks and every
GPU submission, and routes all input (design: `.agents/reports/interface-architecture/04c-rendering-core.md`
C1–C7, C10, C12; `05n` for threads). Two workstreams share the crate (`07-workstreams.md` §2):
**Stage · shell** (input, the shell's world model, cards, element properties, hosts, the wire
contract) and **Stage · render** (GPU, presentation, text, scene encoding, capture, the 3D world).
Each keeps its own section here. Decisions are in [`DECISIONS.md`](DECISIONS.md) (`D-n` shared,
`DS-n` shell, `DR-n` render); the crate-root docs in `src/lib.rs` list the Program's API.

## Stage · shell

**Paths:** `src/host/**`, `src/input/**`, `src/shell/**`, `src/stage/input.rs`,
`src/stage/cards.rs`, `src/watchdog.rs`, and the whole of `crates/wire` (the contract between
threads). Shared with render, additive edits only: `src/lib.rs`, `src/stage/mod.rs`,
`src/stage/proto.rs`, `Cargo.toml`, `DECISIONS.md`, this file.

### What is built

| Area | Where | State |
| --- | --- | --- |
| Keyboard: the Stage's xkb state, compose, repeat; the nested host's own `wl_seat` | `input/keyboard.rs`, `host/seat.rs`, `stage/input.rs` | built, tested (`tests/keyboard_null.rs`); DS-1–DS-6 |
| Hit testing, presses by mode, implicit grabs, two hit maps per item (C12.3 "which map") | `stage/input.rs`, `input/hits.rs`, `input/gesture.rs` | built, tested (`tests/input_null.rs`); D-74, D-75 |
| The router: ordered input, Content hand-offs, the barrier (C12.2) | `input/route.rs` | built, model-tested |
| The wheel: native scrollers, `WHEEL` regions, zoom ×1.2 about the pointer, full scroll frames | `stage/input.rs`, `input/camera.rs` | built, tested; D-76, DS-4, DS-7 |
| Focus slide (camera-follow) centred in the work rectangle | `stage/input.rs`, `shell/screen.rs` | built, tested; D-77, DS-16 |
| Program input: drags, pointer lock and confinement, touch, touchpad gestures | `stage/input.rs`, `input/programs.rs` | built, tested (`tests/shell_null.rs`); DS-14 |
| Cards for owners: grid, groups, graph through Dynamics, Areas inside owners | `stage/cards.rs`, `shell/arrange.rs` | built, tested (`tests/cards_null.rs`, `tests/graph_null.rs`); D-80, DS-9–DS-13 |
| Saving the user's changes (J-21) | `shell/saved.rs` | built, tested; DS-8, DS-11 |
| Overlay views (the screen layer) | `stage/input.rs`, `shell/view.rs` | built, tested (`tests/overlay_null.rs`); DS-12 |
| Element rules: cover, visibility, stacking, popups, edit mode, modal and capture | `shell/screen.rs`, `lince_wire::screen` | built, tested (`tests/shell_null.rs`); DS-15; being generalised to properties of any element (`05u` #38) |
| Elements Content declares itself: `UiEvent::ItemBlock`, `ShellRequest::Declare` | `shell/declare.rs` | built, tested (`tests/shell_null.rs`) |
| Watchdog | `watchdog.rs` | built; D-78 |

### Building and testing

Inside the development shell, with the shared guard (`07` §3–4):

```
nix develop .#interface -c env CARGO_TARGET_DIR=/home/user/git/lince-social/lince/target/next-shell CARGO_BUILD_JOBS=2 \
  /home/user/git/lince-social/lince/.agents/reports/interface-architecture/tools/cargo-guarded.sh shell \
  test -p lince-stage --lib --test input_null --test shell_null --test cards_null --test graph_null \
  --test overlay_null --test keyboard_null --test surfaces_null --test images_null --test null_host
```

and `clippy -p lince-stage -p lince-wire --all-targets` the same way. The `*_null` tests run the
real Stage loop on the null host (no GPU, D-60); the `*_gpu` tests are render's.

### Next steps, in order

1. Element properties of any placement (`05u` #38): pinned to the screen (anchor plus offset),
   fill, layer, visibility and reveal, for items and windows; the Stage saves its own gestures
   once the scene's `Pin` has its offset (the Program's change).
2. Tooltip events, value dragging, the `Camera` request and the zoom report.
3. Held-back geometry (C12.3 "which geometry") and input-to-frame latency (the owner's priority).
4. The selection model (`05al`), touch panning and multi-touch gestures on the canvas, the nested
   host's touch, gestures, relative pointer and cursor shape.
5. `InAreas` for grid and groups owners; dormant cards' titles drawn without Content.
6. The KMS host's additions to the `Host` trait (Seat), whenever they arrive: before 3–5.

### Known issues

- Placement rows are never recycled (a hidden window or a despawned card keeps its row): declared
  elements are reused by declaring their id again.
- `tests/images_null.rs` (render's) timed out once under load while the suite ran.

## Stage · render

(Render's section.)
