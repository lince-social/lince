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
| Input-to-frame latency traces, split by stage | `input/latency.rs`, `stage/input.rs` | built, tested (`tests/latency_null.rs`); measured on the null host and, at 60 Hz, on the headless and nested GPU hosts (pan 15.4–15.7 ms, key 11.2 ms headless and 4.0 ms nested to the host's latch, wheel 16.0 / 4.2 ms; medians): DS-23 |
| Watchdog: each overrun says where the thread's time went (CPU, run queue, blocked, major faults) and what it was doing at each look (running, or asleep in which kernel function and system call) | `watchdog.rs`, `lince_wire::watchdog` | built, tested (unit); D-78, DS-30 |
| The `Camera` request by element and the zoom report by canvas workspace | `stage/input.rs` | built, tested (`tests/shell_null.rs`); DS-25 |
| Tooltips: hover events for `TOOLTIP` regions, the tooltip element placed above its control and hidden by the Stage | `shell/screen.rs`, `lince_wire::screen::place_tooltip` | built, tested (`tests/elements_null.rs`); DS-32 |
| Value controls dragged by the Stage: the thumb moves in the frame, Content hears begin, moves and end | `stage/input.rs`, `lince_wire::hit::ValueTrack` | built, tested (`tests/input_null.rs`); DS-33 |
| Static colliders on the wire for Dynamics (`StaticShape`, `DynCmd::SetStatic`); the sender is render's | `lince_wire::dynamics` | types and unit test |
| Frame callbacks for Content's items (`ShellRequest::FrameRequest` → `UiEvent::Frame`): answered at once when the output has not answered the item for its newest vblank, else at its next presented vblank (a flip, or a vblank with nothing new); held while no output shows the item at Live; at most once per vblank; an idle output is armed for it, late-latched, and composes nothing | `shell/frames.rs`, `stage/input.rs` (`arm_idle_for_frame`); hooks in `stage/mod.rs` (`apply_txn`, `on_flip`) and `stage/compose.rs` (the idle path) | built, tested (`tests/frames_null.rs`, unit); DS-34 |
| A pinned element's gesture saves its `Pin` (J-23): a move `{ Pin }`, a resize `{ Natural }` then `{ Pin }`, never `pos` | `shell/saved.rs` | built, tested (`tests/cards_null.rs`); DS-18 |
| The selection, its smallest part (`05al`): a press selects in edit mode, a background click clears; `Ctrl` + right click; normal mode's left press on the canvas clears; `UiEvent::Selection` to Content. The binding table of key step 4: `Delete` runs `DELETE_SELECTION` → `UiEvent::DeleteRequest`, `Escape` clears, only with no focus, capture or modal; `ShellRequest::Command` runs a Stage command | `shell/select.rs`, `input/bindings.rs`, `stage/input.rs` (press, release); hook in `stage/mod.rs` (`route_key`) | built, tested (`tests/select_null.rs`, unit); DS-35 |
| Removing elements (`ShellRequest::Remove`): hidden for good (`pl_flags::REMOVED`), never hit, out of focus, rules, popups, tooltips, selection, frame callbacks, arrows and Dynamics; a removed owner takes its cards; one saved batch of `RemovePlacement`, cards first, a revealed element's `Visibility::Always` before its trigger | `shell/remove.rs`, `shell/screen.rs` (`screen_forget`), `stage/cards.rs` (`cards_forget`), `shell/saved.rs` | built, tested (`tests/select_null.rs`); DS-36 |
| Input to programs at native rate: a motion over a program's window is a rectangle test however full the canvas (a cache valid until the output flips); the interface's hover once per turn; relative motion to a locked or confined window with no hit test; `ProgramEv::RelativeMotion { delta, unaccel, time_us }` in f64; the nested host's `zwp_relative_pointer_v1` and parent lock (`Host::set_pointer_lock`) | `stage/input.rs` (`hover_motion`, `PointerCache`), `host/seat.rs`, `host/nested.rs`, `host/mod.rs` | built, tested (`tests/program_input_null.rs`); 0.41–0.45 µs of Stage CPU per motion with 1,000 cards or none; the nested parts untried against Niri; DS-39 |
| `hit_flags::EDIT_BODY`: an element's body in edit mode only (a toolbar grabbed and selected between its controls), skipped like `PASS` outside it | `lince_wire::hit`, `stage/input.rs` (`region_at`) | built, tested (`tests/select_null.rs`); DS-38 |

**Content's one-off edit (round 4, routed by `main` while no shell agent runs; CC11 of
`crates/components/PARITY-compositions.md`):** `AreaDef` gained `immunity: Immunity` (`None` by
default; `AreaDef` now implements `Default`, and literals say `..Default::default()`), and
`Stage::inner_area` copies it into the `AreaSpec` it makes for a Content-declared Area, beside
`attract`. A placed composition declares one Area over its whole box with `Isolation`, attraction
off and no rules. Content's C-86 has the reasoning.

**The Program's one-off edit (round 4, granted by `main` while no shell agent runs):**
`Stage::view_camera(view) -> Option<(centre, zoom)>`, read-only, beside `set_camera` in
`stage/mod.rs`. The Program's Stage extension uses it to place what the user adds at runtime (a
store item, a custom Castle's items) at the view's centre (lince-next P-36).

### Building and testing

Inside the development shell, with the shared guard (`07` §3–4):

```
nix develop .#interface -c env CARGO_TARGET_DIR=/home/user/git/lince-social/lince/target/next-shell CARGO_BUILD_JOBS=2 \
  /home/user/git/lince-social/lince/.agents/reports/interface-architecture/tools/cargo-guarded.sh shell \
  test -p lince-stage --lib --test input_null --test shell_null --test elements_null --test host_null \
  --test cards_null --test graph_null --test overlay_null --test keyboard_null --test surfaces_null \
  --test images_null --test null_host --test latency_null --test frames_null --test select_null \
  --test program_input_null
```

and `clippy -p lince-stage -p lince-wire --all-targets` the same way. The `*_null` tests run the
real Stage loop on the null host (no GPU, D-60); the `*_gpu` tests are render's. They run under
load (agents, the owner's desktop): wait on a condition with the `PATIENCE` ceiling, and check that
something did not happen only after an ordering barrier (a probe round trip, the applied
transaction counter), never in a fixed window (DS-37). The latency
measurement is an ignored test, run under the measuring lock (07 §4):
`test -p lince-stage --test latency_null -- --ignored --nocapture`.

### Next steps, in order

1. Try the nested host's relative pointer and parent lock against Niri: a nested run with a
   program that locks the pointer (DS-39 builds and tests the Stage side only).
2. The rest of `05al`: companions and groups, the live rectangle (`Grab::Select` keeps its row
   already), outlines in the marks stream (render's stream encoding: ask), moving and resizing the
   selection together, windows in `Selection`/`DeleteRequest`, 3D.
3. Touch panning and multi-touch shell gestures on the canvas; the nested host's touch, gestures,
   relative pointer and cursor shape.
4. `InAreas` for grid and groups owners; dormant cards' titles drawn without Content.
5. Placement rows recycled (known issue below); a recycled item must also `frames.forget` its
   frame callback (DS-34) and clear `pl_flags::REMOVED` (DS-36).
6. The Program's stalls (H3's zoom, the drag): read the overrun fields of DS-30 from a rerun. If
   the long units are blocked with major faults, the frontend's memory is being reclaimed; the
   remedy is at launch (its own cgroup with `memory.swap.max = 0` and `memory.low`, or
   `mlockall` with a memlock limit for the session), not in the frame code.

### Known issues

- Placement rows are never recycled (a hidden window or a despawned card keeps its row): declared
  elements are reused by declaring their id again.
- `tests/images_null.rs` (render's) timed out once under load while the suite ran.
- The Program's smoke run of 24 November 22:12 (`target/next-runs/g-smoke/cards.json`) had
  compose units of 0.6–1.9 s whose frames used at most 18 ms of Stage CPU, with Content and
  Dynamics stalling in turn and the backend's SQLite taking 1–4 s per trivial statement: the
  machine was under IO pressure, and it swaps (35 M pages swapped in since boot). The suspicion
  is reclaimed memory faulted back in; not yet proven, DS-30's fields will tell.

## Stage · render

**Paths:** `src/gpu/**`, `src/present/**`, `src/text/**`, `src/scene/**`, `src/stage/compose.rs`,
`src/stage/windows.rs`, `src/stage/{gfx,images,capture,spatial}.rs`, `src/surfaces.rs`,
`shaders/**`, `src/proof/**`, `src/bin/**`, `src/measure/**`, `scripts/**`, the `*_gpu` tests,
`images_null`, `capture_null`, `held_null`, `explicit_sync_null`, `text_quiet_null`,
`cursor_null`. Shared files as above: exact-string edits only, commits through a private index
(`07` §5). Decisions DR-1–DR-30 in [`DECISIONS.md`](DECISIONS.md).

**Priorities (the owner, 25 November evening):** 60 Hz only for now (not 120 Hz and above);
programs' windows keep their native performance (`05-staged-plan.md`, "Programs' windows keep their
native performance"). Render's order now: P-11 (direct scan-out, overlay planes), the audit of the
program-surface path, program windows in the suite at 60 Hz, then start-up and the rest.

### What is built

| Area | Where | State |
| --- | --- | --- |
| Vulkan core: one device and queue, bindless textures (4,096), staged tables, Prep-thread pipelines | `gpu/` | Done (earlier rounds) |
| Text: exact, ladder and curve paths | `text/`, `shaders/prim.wgsl` | Done; DR-19 fixed batches that name no placement |
| Content's pictures: worker-built mips in linear light, 4 MiB bands per frame, an atomic switch | `stage/images.rs` | Done (DR-1–DR-4) |
| Capture of outputs and windows: dmabuf direct, shm by readback, private by default | `stage/capture.rs`, `gpu/capture.rs` | Done |
| Explicit sync of program buffers (DRM syncobj) | `gpu/syncobj.rs`, `stage/windows.rs` | Done |
| Overlay views without a background; colour pickers; KMS host GPU API | `stage/compose.rs`, `shaders/prim.wgsl`, `gpu/scanout.rs` | Done (DR-16–DR-18) |
| Package F foundation: spatial ubershader, World's opaque and ground passes, world layers, WorldBlit, spatial governor, the GPU-aware latch | `stage/spatial.rs`, `gpu/world.rs` | Done (DR-12–DR-15, DR-21–DR-23); splats, shadows, flat splats, camera input, picking not built |
| **Start-up:** persisted `VkPipelineCache`; the first frame's pipelines only before the first frame, the rest on a `prep-late` thread | `gpu/cache.rs`, `gpu/pipelines.rs`, `gpu/shaders.rs` | New (DR-24); cold and warm not measured yet (`measure.sh startup`) |
| **Fence deadlines:** each frame's sync file carries its vblank (`SYNC_IOC_SET_DEADLINE`) | `gpu/syncobj.rs`, `stage/compose.rs` | New (DR-25); a no-op on i915 (no `set_deadline` in Linux 6.18) |
| **Cursor-only commits (P-6):** the cursor plane alone when nothing else changed, at most once per refresh; a refused update is given back | `stage/compose.rs`, `present/clock.rs`, shared `stage/mod.rs` (arming) | New (DR-26); tests `cursor_null`, shell's `host_null` |
| **The workload suite's fields and scenarios** (frame time at the display, resident and GPU memory, GPU busy share, latency split per input class; images, several programs, pointer pans, wheel zoom, startup, unpaced) | `proof/`, `scripts/measure.sh`, `scripts/summarize.py` | New (DR-27, DR-29); the suite tables themselves not taken yet |
| **H1's GPU time:** arrows as shaft and head; glyphs culled before their path; pipelines specialised to the edge and proxy streams; the vertex stage's spills gone | `shaders/prim.wgsl`, `scene/drawlist.rs`, `scene/types.rs`, `gpu/frame.rs`, `gpu/pipelines.rs` | New (DR-28, DR-30), measured below |
| **The plane step (P-11): direct scan-out** of a fullscreen opaque program (nothing composed); buffers given back only after the display lets them go; the `Host` plane items and `has_cursor_plane` (additive, approved), host-drm's delegation | `stage/compose.rs` (`plane_step`, `direct_candidate`), `stage/windows.rs` (`Planes`), `scene/damage.rs` (`frame_scanned_out`), shared `host/mod.rs`, `crates/host-drm/src/host/mod.rs` | New (DR-31), tested on the null host (`planes_null`) and host-drm's mocks; overlay planes not built |
| **No per-frame work over every surface:** the `owing` list for frame callbacks and feedback, `copying` and `reading` for shared-memory copies, the foreign set in O(1), a free list for watches | `stage/windows.rs` | New (DR-36), null tests; not measured |
| **The scan-out hint and tearing:** `SurfaceEvent::Scanout` while a surface covers an output, `SurfaceCtl::ScanoutTranche`, `PlaneCandidate.tearing`, `Host::scanout_tranche`; host-drm's async flips and tranche (delegated) | `stage/compose.rs` (`covering_surface`, `scanout_hint`), `surfaces.rs`, shared `host/mod.rs`, `crates/host-drm` | New (DR-35); null-host and mock tests |
| **`fifo-v1` and `commit-timing-v1` in the latch:** a per-surface queue of held-back commits, one FIFO commit per refresh in order, timed commits admitted at their frame (outputs woken for it), a signalled fence ready at once; presentation feedback's `seq` the output's vblank count | `stage/windows.rs` (`Queued`, `admit`, `wake_for_timed`), `stage/compose.rs` | New (DR-34), tested on the null host (`fifo_null`) |
| **The commit's viewport, transform, timing and hints** (`surfaces::Commit`: `source`, `transform`, `target_time`, `fifo_*`, `presentation_hint`, `content_type`): crop and transform latched with the buffer and folded into `uv_xf`, damage mapped back through them, a cropped buffer scanned out with its crop | `surfaces.rs` (`SurfaceView`, `BufferTransform`), `stage/windows.rs`, `stage/compose.rs` | New (DR-33); hints carried, not yet honoured |
| **The program-surface path, audited:** damage per rectangle (up to four); opaque regions (`Stage::set_opaque_region`, double-buffered with the commit); opaque windows as occluders (each window's `occluder`, refreshed at latch, detach, tree and unmap, re-running the views' occlusion when it changes); plane buffers given back when a host lets them go without a flip; a scenario of programs at their own pace (`program`: frame callbacks, presentation feedback, commit-to-shown latency) | `stage/windows.rs`, `stage/compose.rs`, `proof/scenarios.rs` | New (DR-32), tested on the null host (`occlusion_null`, `planes_null`); `program` not yet run |

### Building, testing, measuring

```
G=/home/user/git/lince-social/lince/.agents/reports/interface-architecture/tools/cargo-guarded.sh
nix develop .#interface -c env CARGO_TARGET_DIR=/home/user/git/lince-social/lince/target/next-render CARGO_BUILD_JOBS=2 $G render \
  test -p lince-stage --lib --test cursor_null --test images_null --test capture_null --test text_quiet_null --test spatial_null \
  --test spatial_gpu --test images_gpu --test capture_gpu --test overlay_gpu --test picker_gpu --test scanout_gpu --test surfaces_gpu \
  --test partial_redraw --test text_paths
```

Run shell's null suites too before committing anything that touches the clock or the cursor
(`host_null`, `input_null`, … as in shell's section). `clippy -p lince-stage --all-targets` the same
way. **A new or changed GPU path:** first on lavapipe with validation and GPU-assisted validation
through `tools/run-guarded.sh` (`VK_DRIVER_FILES=/nix/store/…-mesa-26.1.2/share/vulkan/icd.d/lvp_icd.x86_64.json`,
`VK_LAYER_PATH=/nix/store/…-vulkan-validation-layers-1.4.341.0/share/vulkan/explicit_layer.d`,
`VK_INSTANCE_LAYERS=VK_LAYER_KHRONOS_validation`, `VK_LAYER_GPUAV_ENABLE=1`; the validation layer
prints to standard output, before the JSON), then on the GPU only with the kernel-log hang watcher
(`target/next-render/prof/run-watched.sh <prefix> <stage-proof arguments>`, or any `measure.sh`
suite batch). The only validation message expected is naga's `VUID-StandaloneSpirv-None-10684`.

Measurements: `build --release -p lince-stage --bin stage-proof`, then from the repository root
inside the shell `bash crates/stage/scripts/measure.sh <out dir> "<batch> [batch…]"` — batches
`suite-2d`, `suite-mix`, `hz`, `h1prof`, `h1ab` / `h1ab2` (before and after, `OLD_BIN=` the
binary before), `deadline`, `startup`, and the older `headless`, `nested`, `variants`, `text`,
`round`, `h2`, `h2full`. Several batches run under one hold of the lock. It waits at most 10
minutes for quiet, then measures anyway and writes what was running to `<batches>-busy.txt`.
`python3 crates/stage/scripts/summarize.py <out dir>` prints median, range and spread per
figure, and the GPU's clock while awake per run. Useful proof switches: `--unpaced` (frames back
to back on a 1 kHz output: the headroom), `--pointer HZ`, `--pictures N:SIDE`, `--producer
normal|slow --producers N`, `--no-grid`, `--items 0 --edges 0`; environment
`LINCE_STAGE_PROBE_VERTEX=1` (a one-pixel scissor: the vertex stage's share),
`LINCE_STAGE_FENCE_DEADLINE=off`, `LINCE_STAGE_PIPELINE_CACHE=<file>|off`; ANV's shader statistics
with `MESA_SHADER_CACHE_DISABLE=true LINCE_STAGE_PIPELINE_CACHE=off INTEL_DEBUG=vs,fs`.

### Figures

**H1 at 60 Hz, before and after DR-30** (`measure.sh h1ab2`, 25 November 20:12–20:16, quiet,
one output 1920×1080, three runs each interleaved, median [range]; CPU 3.0–3.4 GHz, package
87–100 °C, the GPU at 350–650 MHz when awake):

| | On time | Late (longest run) | GPU p50 ms | GPU p95 ms | Fragments | Unpaced fps | Unpaced GPU p50 ms |
| --- | --- | --- | --- | --- | --- | --- | --- |
| edge split (DR-28) | 98.3 % [98.0–98.7] | 5 (1) | 1.47 [1.43–1.67] | 3.50 | 5.10 M | 336 | 1.17 |
| + class pipelines, half-pixel shafts (DR-30) | 98.3 % [98.0–98.3] | 5 (1) | 1.43 [1.43–1.43] | 3.24 | 4.92 M | 339 | 1.10 |

The vertex stage alone (one-pixel scissor, unpaced): GPU p50 0.44 ms of 1.10. The background alone
(no cards, panned, unpaced): 0.36 ms, the same with or without the grid's lines — its fill is a
third of H1's frame.

**H1's profile and the first changes** (`measure.sh h1prof`, `h1ab`, 19:19 and 19:46, three runs;
the 19:19 batch was not quiet: another workstream's clippy at 100 % of a core): 5.95 M fragments per
frame on 2.07 Mpx before; arrows 1.9 M and 0.53 ms of 2.7 ms (at 350 MHz), labels 0.87 M and
0.5 ms. Arrows as shaft and head and glyphs culled first (DR-28): 5.10 M fragments, GPU p50
2.66 → 2.48 ms [2.45–2.49] at the same clock. ANV: the flat vertex stage went from 2,404
instructions with 38 spills and 79 fills to 1,991 with none; the edge pipeline's vertex stage is
509 instructions and its fragment stage 46; the proxies' 550 and 125.

**H1 by refresh rate** (`measure.sh hz`, 19:49–19:52, three runs, two outputs, edge-split binary):
60 Hz 97.5 % on time [96.8–97.5], never two late in a row; 120 Hz 89.3 % [86.0–90.8], at most 3 in a
row; 144 Hz 69.1 % [67.5–75.4]. Every late frame is the GPU's: the GPU runs at 350 MHz when awake
at these duties (H1's frame is 0.84 ms at its full clock in the best unpaced run), and the lead is
capped at the period less 1 ms. Unpaced 316 fps [275–384]. (The owner has set 120 Hz aside.)

**H2 with the GPU-aware latch (DR-23)** (25 November 18:22–18:26, three runs of the 60 s path,
headless 1920×1080 at 60 Hz, full scene without splats or shadows): 99.5 % on time [0.5], 8 late,
all GPU, never two in a row; GPU p50 3.69 ms, p99 9.27; Stage compose p50 0.41 ms; lead p50
12.3 ms. Earlier H2 figures (the hang fix, DR-22) and earlier rounds' are in `DECISIONS.md`.

### Uncommitted

Nothing of render's.

### Next steps, in order

1. **Programs miss refreshes while the canvas pans** (the Compositor's locked harness, 22:08–22:22:
   per 8 s, the probe misses 0 under Niri, about 1 nested with the canvas idle, 4 while it pans;
   vkcube 0, 1, 1). **Hypothesis:** a panning frame is full, so the GPU-aware latch is early (shell
   measured 6.4–6.8 ms before the flip at 60 Hz, against 3.3 ms for a partial frame); a program that
   draws on its frame callback (sent at the flip) commits 2–5 ms later and misses that latch, so its
   frame waits a refresh. **Confirm:** `measure.sh programs` — `pg-one-pan` against `pg-one-idle`:
   `commit_after_vblank_ms_shown_later` against `..._shown_next_refresh` (misses should be the
   commits after the latch), `callback_after_vblank_ms` (late callbacks would show here instead);
   and the Compositor's per-frame logs, which classify each miss. **Remedies, to measure:**
   (a) frame callbacks sent so a program gets the whole period — at the Stage's latch of the
   frame that will show its next commit rather than at the flip (one frame of latency more,
   steady pacing); (b) a late latch for program surfaces only: the canvas latched at its lead, the
   program's surface record (`SurfaceGpu`, one table entry) and its acquire barrier taken just
   before submission, so a buffer ready by then is in this frame.
2. **CPU per program frame with the canvas at rest** (the Compositor: 1.30–1.69 ms nested against
   Niri's 0.44–0.72 ms; the Stage thread 0.40–0.42 ms of it, the rest the present helper and the
   driver). Split it by thread (`program`'s `threads`), then a fast path for "only one surface's
   buffer changed": damage limited to that window (it is: DR-32), the frame's command buffers
   reused when the draw list and the target are unchanged, one submission, the acquire barrier for
   that texture only (not every foreign texture). Nested-only: presenting through the parent's
   Wayland WSI and the present helper; the physical host commits to KMS directly.
3. **Per-surface lists, measured** (DR-36 is committed, not measured): run `surfaces_gpu` on
   lavapipe, then `measure.sh statics` with OLD_BIN = a release build of 5535fcc6 (before DR-36):
   the Stage's CPU per program frame at 1, 10 and 50 windows must not grow. Left: explicit sync
   imports the timeline per commit (3 ioctls; cache it once the Compositor names timelines), and
   the acquire barriers name every shown dmabuf each frame.
4. **P-11, overlay planes for video** (direct scan-out is built, DR-31, with crops DR-33): offer
   the topmost windows with nothing above them (Video and Game first, `content_type`), leave a
   window on an overlay out of the composed frame, damage its rectangle when it goes on or off the
   plane; an overlay-only commit on the KMS host (host-drm's `present` carries overlays only with
   a composed frame) so a video frame needs no composition.
5. **The glue passes opaque regions** (`Stage::set_opaque_region`, DR-32) — the Compositor and the
   Program — and replaces lince-next's temporary `SurfaceEvent` wildcard with the `Scanout`
   handling (DR-35).
6. Program windows in the suite at 60 Hz (`measure.sh programs`, run `program` on lavapipe first:
   it is a new proof path); start-up cold and warm (`measure.sh startup`); the suite batches
   `suite-2d` and `suite-mix`; H1's background fill; Package F's remainder; the clock items; the
   open list (Unsupported-buffer notice, thumb chains below 0.5×, 15 Hz callbacks below 0.25×,
   FB_DAMAGE_CLIPS from the frame's damage, the `round` batch once CAP_SYS_NICE is granted).

### Known issues

- At 120 Hz and above, H1 misses 10–30 % on this GPU (figures above); cheaper frames, a raised GPU
  priority (CAP_SYS_NICE) or adaptive two-frame pipelining (+1 period of latency) are the options
  if the owner returns to it.
- **Known cost of DR-23:** a spatial view's lead is about 12.3 ms in H2 (it was about 8).
- A spatial view's layer is sized at first use and not remade when its view is resized.
- The floor proxy of the H2 room is coplanar with the ground plane (z = 0) (World's).
- `tools/wait-quiet.sh` counted only `rustc` until the coordinator's fix of 25 November evening.
