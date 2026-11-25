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
| Hit testing, presses by mode, implicit grabs, two hit maps per item (C12.3 "which map"); an item with no map, or drawn below Live, is its body; in edit mode a control keeps its press | `stage/input.rs`, `input/hits.rs`, `input/gesture.rs` | built, tested (`tests/input_null.rs`, `tests/elements_null.rs`); D-74, D-75, DS-28, DS-29 |
| The router: ordered input, Content hand-offs, the barrier (C12.2) | `input/route.rs` | built, model-tested |
| The wheel: native scrollers, `WHEEL` regions, zoom ×1.2 about the pointer, full scroll frames | `stage/input.rs`, `input/camera.rs` | built, tested; D-76, DS-4, DS-7 |
| Focus slide (camera-follow) centred in the work rectangle | `stage/input.rs`, `shell/screen.rs` | built, tested; D-77, DS-16 |
| Program input: drags, pointer lock and confinement, touch, touchpad gestures | `stage/input.rs`, `input/programs.rs` | built, tested (`tests/shell_null.rs`); DS-14 |
| Cards for owners: grid, groups, graph through Dynamics, Areas inside owners | `stage/cards.rs`, `shell/arrange.rs` | built, tested (`tests/cards_null.rs`, `tests/graph_null.rs`); D-80, DS-9–DS-13 |
| Saving the user's changes (J-21) | `shell/saved.rs` | built, tested; DS-8, DS-11 |
| Overlay views (the screen layer) | `stage/input.rs`, `shell/view.rs` | built, tested (`tests/overlay_null.rs`); DS-12 |
| Element properties of any placement (`05u` #38): pinned to the screen (anchor plus offset), fill, layer, visibility, reveal, popups anchored to a control, edit mode, modal and capture; the screen layer per output | `shell/screen.rs`, `lince_wire::screen` | built, tested (`tests/elements_null.rs`, `tests/shell_null.rs`); DS-15, DS-16, DS-18, DS-19 |
| Elements Content declares itself: `UiEvent::ItemBlock`, `ShellRequest::Declare` | `shell/declare.rs` | built, tested (`tests/shell_null.rs`); DS-17 |
| The physical session's host events (KMS host P-1 … P-10): presentable, output changed, session, touch, tablet, lid, cursor-only commits' Stage side, VT switch, LEDs, vblank time | `host/mod.rs`, `stage/input.rs` (`host_event`) | built, tested (`tests/host_null.rs`); DS-20; the clock side of cursor-only commits is render's |
| Held-back geometry: a press reads what its output shows (C12.3) | `input/held.rs`, `stage/input.rs` | built, tested (`tests/input_null.rs`); DS-21; Dynamics poses sampled in compose wait for render's hook |
| Demand during motion: nearest first, Live only at rest and inside the core; sent again when the scale moves at the same level; says whether it comes from motion | `shell/view.rs` | built, tested (unit); DS-22, DS-27, DS-31 |
| Input-to-frame latency traces, split by stage | `input/latency.rs`, `stage/input.rs` | built, tested (`tests/latency_null.rs`); measured on the null host; DS-23 |
| Watchdog: each overrun says where the thread's time went (CPU, run queue, blocked, major faults) and what it was doing at each look (running, or asleep in which kernel function and system call) | `watchdog.rs`, `lince_wire::watchdog` | built, tested (unit); D-78, DS-30 |
| The `Camera` request by element and the zoom report by canvas workspace | `stage/input.rs` | built, tested (`tests/shell_null.rs`); DS-25 |
| Tooltips: hover events for `TOOLTIP` regions, the tooltip element placed above its control and hidden by the Stage | `shell/screen.rs`, `lince_wire::screen::place_tooltip` | built, tested (`tests/elements_null.rs`); DS-32 |
| Value controls dragged by the Stage: the thumb moves in the frame, Content hears begin, moves and end | `stage/input.rs`, `lince_wire::hit::ValueTrack` | built, tested (`tests/input_null.rs`); DS-33 |
| Static colliders on the wire for Dynamics (`StaticShape`, `DynCmd::SetStatic`); the sender is render's | `lince_wire::dynamics` | types and unit test |
| Frame callbacks for Content's items (`ShellRequest::FrameRequest` → `UiEvent::Frame`): answered at once when the output has not answered the item for its newest vblank, else at its next presented vblank (a flip, or a vblank with nothing new); held while no output shows the item at Live; at most once per vblank; an idle output is armed for it, late-latched, and composes nothing | `shell/frames.rs`, `stage/input.rs` (`arm_idle_for_frame`); hooks in `stage/mod.rs` (`apply_txn`, `on_flip`) and `stage/compose.rs` (the idle path) | built, tested (`tests/frames_null.rs`, unit); DS-34 |
| A pinned element's gesture saves its `Pin` (J-23): a move `{ Pin }`, a resize `{ Natural }` then `{ Pin }`, never `pos` | `shell/saved.rs` | built, tested (`tests/cards_null.rs`); DS-18 |

### Building and testing

Inside the development shell, with the shared guard (`07` §3–4):

```
nix develop .#interface -c env CARGO_TARGET_DIR=/home/user/git/lince-social/lince/target/next-shell CARGO_BUILD_JOBS=2 \
  /home/user/git/lince-social/lince/.agents/reports/interface-architecture/tools/cargo-guarded.sh shell \
  test -p lince-stage --lib --test input_null --test shell_null --test elements_null --test host_null \
  --test cards_null --test graph_null --test overlay_null --test keyboard_null --test surfaces_null \
  --test images_null --test null_host --test latency_null --test frames_null
```

and `clippy -p lince-stage -p lince-wire --all-targets` the same way. The `*_null` tests run the
real Stage loop on the null host (no GPU, D-60); the `*_gpu` tests are render's. The latency
measurement is an ignored test, run under the measuring lock (07 §4):
`test -p lince-stage --test latency_null -- --ignored --nocapture`.

### Next steps, in order

1. Input-to-frame latency on the GPU hosts: the DS-23 split from render's proof on the headless
   and nested hosts (`stage-proof pan --pointer HZ`, `typing`; the JSON's `input_latency`), three
   runs under the lock, beside the null host's figures in DS-23.
2. The selection model (`05al`): selection flag and list, Ctrl+right rectangle, companions, the
   marks stream's outlines.
3. Touch panning and multi-touch shell gestures on the canvas; the nested host's touch, gestures,
   relative pointer and cursor shape.
4. `InAreas` for grid and groups owners; dormant cards' titles drawn without Content.
5. Placement rows recycled (known issue below); a recycled item must also `frames.forget` its
   frame callback (DS-34).
6. The Program's stalls (H3's zoom, the drag): read the overrun fields of DS-30 from a rerun. If
   the long units are blocked with major faults, the frontend's memory is being reclaimed; the
   remedy is at launch (its own cgroup with `memory.swap.max = 0` and `memory.low`, or
   `mlockall` with a memlock limit for the session), not in the frame code.

### Known issues

- Placement rows are never recycled (a hidden window or a despawned card keeps its row): declared
  elements are reused by declaring their id again.
- `tests/images_null.rs` (render's) timed out once under load while the suite ran.
- `tests/host_null.rs`'s cursor test fails with render's uncommitted cursor-only commits (DR-26,
  25 November): on a host without a cursor plane the first offer takes the cursor update, so the
  Program's `Cursor` query reads `Unchanged`. Render's to settle (give the update back when the
  host refuses it, or change the test with DR-26).
- The Program's smoke run of 24 November 22:12 (`target/next-runs/g-smoke/cards.json`) had
  compose units of 0.6–1.9 s whose frames used at most 18 ms of Stage CPU, with Content and
  Dynamics stalling in turn and the backend's SQLite taking 1–4 s per trivial statement: the
  machine was under IO pressure, and it swaps (35 M pages swapped in since boot). The suspicion
  is reclaimed memory faulted back in; not yet proven, DS-30's fields will tell.

## Stage · render

**Paths:** `src/gpu/**`, `src/present/**`, `src/text/**`, `src/scene/**`, `src/stage/compose.rs`,
`src/stage/windows.rs`, `src/stage/{gfx,images,capture,spatial}.rs`, `src/surfaces.rs`,
`shaders/**`, `src/proof/**`, `src/bin/**`, `src/measure/**`, `scripts/**`, the `*_gpu` tests,
`images_null`, `capture_null`, `held_null`, `explicit_sync_null`, `text_quiet_null`. Shared files
as above: exact-string edits only, commits through a private index (`07` §5).

### What is built

| Area | Where | State |
| --- | --- | --- |
| Vulkan core: one device and queue, bindless textures (4,096), staged tables, Prep-thread pipelines | `gpu/` | Done (earlier rounds) |
| Text: exact, ladder and curve paths | `text/`, `shaders/prim.wgsl` | Done; DR-19 fixed batches that name no placement |
| Content's pictures: worker-built mips in linear light, 4 MiB bands per frame, an atomic switch | `stage/images.rs` | Done (DR-1–DR-4) |
| Capture of outputs and windows: dmabuf direct, shm by readback, private by default | `stage/capture.rs`, `gpu/capture.rs` | Done |
| Explicit sync of program buffers (DRM syncobj) | `gpu/syncobj.rs`, `stage/windows.rs` | Done |
| Overlay views without a background (any pinned element, `05u` #38) | `stage/compose.rs` | Done (DR-16) |
| Colour pickers `PickerHsv`, `PickerHue` | `shaders/prim.wgsl` | Done (DR-17) |
| KMS host GPU API: device by DRM node, scan-out images, `Host::render_done` | `gpu/device.rs`, `gpu/scanout.rs` | Done (DR-18) |
| Package F: spatial ubershader (faces in 3D, world-depth test with W-20's tolerance), World's opaque and ground passes, per-view world layers, WorldBlit, spatial governor tiers and rest refinement, scripted fly-through | `stage/spatial.rs`, `gpu/world.rs`, `shaders/{prim,blit}.wgsl` | Foundation done (DR-12–DR-15, DR-21); splats, shadows, flat splats, camera input, picking not built |
| Proof scenarios: idle, h1-synthetic, pan, typing, **h2**, **zoom** (H3's 16 steps) | `proof/scenarios.rs`, `proof/h2.rs` | h2 and zoom new |

### Building, testing, measuring

```
G=/home/user/git/lince-social/lince/.agents/reports/interface-architecture/tools/cargo-guarded.sh
nix develop .#interface -c env CARGO_TARGET_DIR=/home/user/git/lince-social/lince/target/next-render CARGO_BUILD_JOBS=2 $G render \
  test -p lince-stage --test images_null --test capture_null --test text_quiet_null --test spatial_gpu --test images_gpu \
  --test capture_gpu --test overlay_gpu --test picker_gpu --test scanout_gpu --test surfaces_gpu --test partial_redraw --test text_paths
```

`clippy -p lince-stage --all-targets` the same way. The `*_gpu` tests skip themselves without a
Vulkan device; `spatial_gpu` writes its three images to `target/next-render/tmp/`. Measurements:
`build --release -p lince-stage --bin stage-proof`, then from the repository root inside the shell
`bash crates/stage/scripts/measure.sh <out dir> <batch>` (batches: headless, nested, variants,
text, round, h2). It takes the measuring lock as `workstream=render`, waits for a quiet machine,
runs each figure three times, and stores clocks and ambient conditions beside the JSON.

### Figures

**H2 with the GPU-aware latch (DR-23)** (`measure.sh h2full`, 25 November 18:22–18:26, three runs
of the whole 60 s path, median [spread]; headless 1920×1080 at 60 Hz; full scene, no splats or
shadows):
- **Conditions:** package 48–93 °C; CPU about 1.0–1.1 GHz; the GPU busy in about a third of the
  samples, at a median 350 MHz.
- **Paced:**
  - 99.5 % on time [0.5]: 99.7, 99.5 and 99.2;
  - 8 late [9], all GPU, **never two in a row in any run**;
  - GPU p50 3.69 ms [0.23], p95 6.41 [0.71], p99 9.27 [0.36], max 14.2 [2.5];
  - Stage compose p50 0.41 ms, p99 0.60;
  - lead p50 12.3 ms [0.8], up from about 8: the price of the tail margin.
- **Back to back:** 80 frames per second [5.5] at tier 4; GPU p50 1.86 ms, p99 6.34.
- **Without the tail margin**, with the prediction only (18:07, a warmer machine): 97.6 % [1.6],
  40 late, and two late in a row in two of three runs.
- No hang in any run.

H2 after the hang fix (DR-22) (`measure.sh h2full`, 24 November 22:50–22:52, one run of the whole
60 s path on the real GPU, headless 1920×1080 at 60 Hz):
- **Scene:** the full scene, World's opaque and ground passes plus 30 faces; no splats, no
  shadows.
- **Conditions:** package 84–100 °C; CPU about 3.3 GHz; the GPU busy in 76 of 251 samples, at a
  median 250 MHz of its 1,300 MHz, so its clock follows the light 60 Hz load.
- **Paced:**
  - 3,433 of 3,480 frames composed; 97.3 % on time (the gate is ≥ 97 %);
  - 47 late, all GPU, **never two in a row**; largest gap between shown frames 33.3 ms;
  - GPU per frame p50 4.35 ms, p95 7.73, p99 9.57, max 12.4;
  - by tier: tier 0 2,368 frames (p50 4.34 ms, p99 9.45), tier 1 957 (4.67, 9.60), tier 2 283
    (3.54, 8.89);
  - Stage compose p50 0.37 ms, p99 0.59; lead p50 10.2 ms;
  - 56–60 frames in every second of the path; no hang (a kernel-log watcher was armed).
- **Back to back (1000 Hz):** 95 frames per second; GPU p50 2.36 ms, p99 7.33. The governor sits
  at tier 4 at a 1 ms period.

Before the fix (21:15, three paced runs), every run hit a GPU hang at the doorway (i915: "context
reset due to GPU hang", "preemption time out"): a proxy run of depth-ordered faces had wrapped to
about four billion instances. Lavapipe with validation now runs the whole path clean.

Earlier rounds' figures (H1, text paths, a program window) are in `DECISIONS.md` and the reports.

### Uncommitted

Nothing of render's.

### Next steps, in order

1. **H2 after the hang fix (DR-22):** confirmed on the real GPU with no hang (figures above).
   - The GPU-aware latch is done (DR-23), and H2 meets its gate in three runs (figures above).
   - To do: H2 again with splats and shadows once they exist; a shorter lead for spatial frames,
     once the GPU clock follows the load less (or with variable refresh).
   - How to hunt such bugs without the GPU: `stage-proof h2 --small-scene --path-at T` or
     `--path-start T`, with `VK_DRIVER_FILES` set to the development shell's lavapipe and
     `VK_INSTANCE_LAYERS=VK_LAYER_KHRONOS_validation`, run through `tools/run-guarded.sh`.
2. The workload suite the owner asked for, paced and back to back:
   - scenarios: H1, H3 (`pan`, `zoom`), H2, the text paths, many images, several program windows
     (normal and slow), a splat cloud in the flat view, idle;
   - per scenario: percentiles, late runs, GPU busy share, CPU per thread, resident and GPU
     memory;
   - to add: an images scenario, N producers, the memory and GPU-busy fields. Energy is not
     readable: RAPL is root-only here.
3. H1's GPU p99 (10.5 ms on lince-next) down to 120 and 144 Hz budgets: profile edges, summary
   cards, overdraw and the ladder at small scale, and compare paced with back-to-back clocks.
4. Package F's remainder:
   - the splat `over` pass with residency, sort worker and OverBlit;
   - shadow passes;
   - FlatSplatLayer (C9.5);
   - camera input with collision, and picking;
   - layers remade on view resize (not handled yet).
5. P-11, the plane step.
6. P-6, cursor-only commits, on shell's split:
   - compose passes `take_cursor_update(o)` to present;
   - the clock makes a `present_cursor` commit at the late latch when `cursor_pending(o)` and
     there is no damage;
   - `cursor_pending` is a reason to arm.
7. The clock and start-up, from shell's and the Program's figures:
   - a pan's latch sits about 11.8 ms before its flip, where a drag's sits 4 ms; lead pans by
     their predicted GPU time;
   - seed a fresh output's per-class leads from the other classes or the last session;
   - start-up takes 1.33 s before the first frame: add a persisted VkPipelineCache, and create
     only the first frame's pipelines up front, the rest on a worker;
   - hold back Dynamics poses for presses (C12.3): a per-output snapshot of the last flipped
     frame's poses rather than a hash insert per row, recorded as a DR.
8. The open list:
   - the Unsupported-buffer notice (C7.4);
   - thumb chains below 0.5×;
   - 15 Hz callbacks below 0.25×;
   - window opaque regions;
   - cursor-plane commits;
   - watchdog stack capture (shell's file);
   - FB_DAMAGE_CLIPS from the frame's own damage;
   - the `round` batch again once CAP_SYS_NICE is granted.

### Known issues

- **Known cost of DR-23:** a spatial view's lead is about 12.3 ms in H2 (it was about 8), so camera
  input in 3D is latched earlier. Revisit when the tail gets cheaper (the splat compute pre-pass,
  the tier choices) or when variable refresh is available.
- A spatial view's layer is sized at first use and not remade when its view is resized.
- The floor proxy of the H2 room is coplanar with the ground plane (z = 0) and loses to it in some
  views (World's fixture or ground pass; seen on lavapipe).
