# `lince-compositor` — hand-off

The protocol side of Lince's new interface core: other programs' windows (Wayland, and X11
through Xwayland), on Smithay 0.7, driven from the Stage thread. Read with
[`DECISIONS.md`](DECISIONS.md) (every gap, deviation and reading, numbered); this file says where
the crate stands and how to continue. Owner: the Compositor workstream (`compositor`), round 3
from 25 November. Shared rules: `.agents/reports/interface-architecture/07-workstreams.md`.

## 1. What it is and where it sits

- **Design:** `04c-rendering-core.md` C7 (application windows), C10 (presentation) and C12
  (input targets); `02d-paint-compositing.md` Part 9; `02e-input-spatial.md` Part 10; examples
  `05c` (compositing), `05d` (input), `05m` (desktop). Park mode's rule (the owner, 25 November,
  `05-staged-plan.md` "Programs' windows keep their native performance"): a program inside Lince
  runs as well as under a good compositor, whatever the canvas does.
- **Shape (P-01, P-02):** a library, not a loop. `Compositor::poll_fd()` goes into the Stage's
  epoll; the Stage calls `dispatch()`, takes `Event`s with `take_events`, answers with calls
  (configure, focus, input in surface-local coordinates, frame done, presentation, release) and
  ends its turn with `flush()`. No thread of its own except Smithay's X11 reader while Xwayland
  runs. Nothing blocks; slow work (selections, drops, shm copies, capture fills) is handed to
  the caller as descriptors.
- **Plain types across (P-03):** `ClientId`, `SurfaceId`, `OutputId`, `BufferId`,
  `CommitSerial` are `u64` newtypes; no Smithay type crosses the API.
- **Who calls it:** the Program's glue, `crates/next/src/programs.rs` (`Programs`, a
  `lince_stage::surfaces::StageExtension`), translates events into the Stage's surface API
  (`crates/stage/src/surfaces.rs`, `src/stage/windows.rs`, render's) and the Stage's surface
  events and routed input back. The Stage never links this crate.

## 2. What is built

Globals offered (all on the Stage thread):

| Area | Protocols | Notes |
| --- | --- | --- |
| Core | `wl_compositor` v6, `wl_subcompositor`, `wl_shm` (own, B-01/B-02: never mapped, read with `pread`), `wl_output` + `xdg_output`, `wp_viewporter`, `wp_single_pixel_buffer_v1` | commit groups (S-01), damage in both spaces (S-05) |
| GPU buffers | `zwp_linux_dmabuf_v1` v5 with v4 feedback (B-03), per-surface scan-out feedback (B-06), `wp_linux_drm_syncobj_manager_v1` (B-05, `Config::explicit_sync`) | formats exactly the Stage's verified list |
| Timing | `wp_presentation` (CLOCK_MONOTONIC), `wp_commit_timing_manager_v1` + `wp_fifo_manager_v1` (S-10, `Config::content_timing`) | frame callbacks and feedback per commit serial (S-04) |
| Shells | `xdg_wm_base` v6 (toplevels, popups with grabs W-03/W-04), `zxdg_decoration_manager_v1` (W-05), `zwlr_layer_shell_v1` (W-07/W-08), `ext_session_lock_manager_v1` (X-03), `xdg_activation_v1` (I-06), `xwayland_shell_v1` + Xwayland (X-06) | the Stage sizes every window (W-01) |
| Seat | `wl_seat` (keyboard with the Stage's masks I-09, pointer, touch), `wp_cursor_shape_manager_v1`, `zwp_pointer_constraints_v1` (I-04), `zwp_relative_pointer_manager_v1`, `zwp_pointer_gestures_v1`, `zwp_tablet_manager_v2` (I-10), `zwp_keyboard_shortcuts_inhibit_manager_v1` (I-05), `zwp_idle_inhibit_manager_v1` | coordinates surface-local; the Stage hit-tests (I-01) |
| Text | `zwp_text_input_v3`, `zwp_input_method_v2` (+ popup, keyboard grab), `zwp_virtual_keyboard_v1` (I-07/I-08) | one input method for programs and native fields |
| Data | `wl_data_device_manager` v3 (own, X-02: drops onto the canvas), `zwp_primary_selection_device_manager_v1` | selections never read here (X-01) |
| Scale | `wp_fractional_scale_manager_v1` (X-05) | `set_surface_scale` per tree |
| Capture | `ext_image_capture_source_v1` (output, toplevel), `ext_image_copy_capture_v1`, `zwlr_screencopy_v1` v3, `ext_foreign_toplevel_list_v1` (C-01..C-03) | private by default; capability-gated (X-04) |

Hot-path costs measured in round 2 (`fast` profile, under the lock, desktop in use, package
90–94 °C; `target/next-compositor/measure/`): a commit 7.6 µs, a commit among 30 windows
11.2 µs, a key with the Stage's masks 1.7 µs, idle dispatch 0.6 µs.

## 3. Round 3 (25 November): programs' native performance

Queue, in order (from `main`'s brief): this file; the commit path audited for constant time and
no waits, benchmarked at N = 1, 10, 50 windows; the protocols programs' performance needs
(viewporter's crop to the Stage, fractional scale, relative pointer, tearing control, content
type, scan-out tranches); Xwayland without fork (`posix_spawn`); a nested harness (a Vulkan
client and mpv, idle and panning canvas, against Niri). Progress is recorded in §7.

## 4. Build, test, measure

All cargo runs go through the shared guard, two jobs, this workstream's own target directory
(07 §3–4). The crate does not depend on the engine, so no compiler wrapper is needed.

```sh
G=/home/user/git/lince-social/lince/.agents/reports/interface-architecture/tools
nix develop .#interface -c env CARGO_TARGET_DIR=/home/user/git/lince-social/lince/target/next-compositor \
  CARGO_BUILD_JOBS=2 $G/cargo-guarded.sh compositor test -p lince-compositor
# clippy, warnings are errors in the workspace
nix develop .#interface -c env CARGO_TARGET_DIR=/home/user/git/lince-social/lince/target/next-compositor \
  CARGO_BUILD_JOBS=2 $G/cargo-guarded.sh compositor clippy -p lince-compositor --all-targets
```

- Tests use real `wayland-client` connections over socket pairs on the test thread (T-01,
  `tests/common/mod.rs`). `tests/xwayland.rs` needs `Xwayland` (in the `.#interface` shell);
  `tests/capture.rs`'s grim test needs `grim` and skips without it.
- **Benchmarks** (`tests/bench.rs`, ignored by default) time the compositor's side only. Run
  under the measuring lock (07 §4), `fast` profile, launched directly:

  ```sh
  nix develop .#interface -c env CARGO_TARGET_DIR=…/target/next-compositor CARGO_BUILD_JOBS=2 \
    $G/cargo-guarded.sh compositor test --profile fast -p lince-compositor --test bench --no-run
  # then, holding the lock, run the printed test binary directly:
  <binary> --ignored --nocapture --test-threads 1
  ```
- **Demo** (`--features demo`): `compositor-demo [--no-window] [--] PROGRAM [ARGS…]` hosts one
  program on its own socket and shows its shm frames in a Niri window (T-02).

## 5. Public API in one screen

- `Compositor::new(Config)`; `poll_fd`, `dispatch`, `take_events`, `flush`; `insert_client`.
- Outputs: `add_output`, `update_output`, `remove_output`, `set_active_output`, `usable_area`.
- Windows: `configure_toplevel` (answers `ToplevelNeedsConfigure`), `close_toplevel`,
  `set_popup_constraint`, `dismiss_popup`, `window_tree`, `surface_under`, `set_surface_outputs`,
  `set_surface_scale`, `ping`/`check_pings`/`kill_client`.
- Buffers and presentation: `Event::Commit` (`SurfaceCommit`: buffer, damage, sync points,
  timing, geometry), `release_buffer`, `frame_done`, `presented`, `discarded`,
  `set_dmabuf_feedback`, `set_surface_dmabuf_feedback`.
- Input: `set_keyboard_focus`, `set_keymap_string`, `set_modifier_masks`, `forward_key_masks`,
  `pointer_motion`, `pointer_relative_motion`, `pointer_button`, `pointer_axis`,
  `pointer_gesture`, `touch_*`, `tablet_*`.
- Data, session, capture: `set_selection`/`request_selection`, `set_canvas_drop`/
  `read_canvas_drop`/`finish_canvas_drop`/`cancel_drag`, `confirm_lock`,
  `create_activation_token`, `set_capture_allowed`, `capture_done`/`capture_failed`.
- Xwayland: `start_xwayland` → `XwaylandReady { display }`.

## 6. Known issues and open questions

- Settled this round with render (DR-33/34/35) and in the glue (one-off, `main`'s permission):
  the source rectangle and transform, commit timing and FIFO (`content_timing` on since
  1a301e5f), the hints, scan-out feedback from `SurfaceEvent::Scanout`, opaque regions, the
  configure bounds, the vblank `seq`.
- **FIFO check** (23:38–23:41, 2 × 8 s, `target/next-compositor/measure/2026-11-25-round3-fifo/`,
  frozen 23:06 lince-next with fifo-v1 offered): mpv now starts inside lince-next (X-08). With
  fifo-v1, Mesa commits twice per present (pairs 0.01–0.05 ms apart; the harness merges commits
  under 2 ms). vkcube nested 59.99 / 60.13 fps, 1 / 0 late — as under Niri (60.05, 0). mpv nested
  60.1 fps but 75 late intervals per run (p95 28 ms) and vsync jitter 0.40, against 0 and 0.00
  under Niri: its display-resample cannot lock to lince-next's presentation times (nested, they
  are lince-next's frame reaching Niri, not the parent's vblank) — render's.
- The pan misses (render's): the classified hold (23:26–23:31, probe nested, 3 × 8 s idle and
  3 × 8 s panning, frozen 22:51 lince-next; `target/next-compositor/measure/
  2026-11-25-round3-classified/`, `scripts/summarize-harness.py --classify`) found 2/1/1 misses
  idle and 1/1/1 panning, every one "in time, shown late": the callback came 0.2–2.5 ms after the
  previous presentation and the commit ~0.1 ms later, ~14 ms before the next vblank, and the
  frame was still shown a refresh late. The Stage skipped the refresh or did not latch the ready
  shm commit (the upload worker's copy?). Sent to render through `main`.
- Still to forward in the glue when shell lands them: `PointerConstraintChanged` (hold the
  cursor) and `ProgramEv::RelativeMotion` → `pointer_relative_motion`; per-output
  `set_surface_scale`.
- `bench_commits`' "among 30 other windows" stays ~4 µs above the window alone (§7).
- Later: drags from native items into programs, X11 drag-and-drop and ping, cursor capture
  sessions, tablet pads; a `fast` lince-next for gate figures (the Program builds it).

## 7. Progress this round

- **25 Nov — this file** (`4d180de4`).
- **The commit path audited** (P-04, S-11). Followed from `wl_surface.commit` (wayland-backend →
  Smithay's transaction → `CompositorHandler::commit` → `build_commit` → `Event::Commit` →
  the glue → `Stage::commit_explicit` → latch → flip → `presented`/`release_buffer`). Fixed here:
  every commit recomputed its window's tree, scanning every popup of every program and
  allocating three vectors (now only on a structural change, from a per-window popup index);
  `surface_under`, called for every input event, recomputed the tree too (now the reported one);
  `set_popup_constraint` scanned every popup; the per-surface feedback scanned every surface;
  `dispatch()` made an `accept` and a client read each turn whether ready or not. In vendored
  Smithay (V-01): every pointer, key and touch event upgraded every program's
  `wl_pointer`/`wl_keyboard` (two backend locks each) before comparing clients. No waits:
  nothing in the compositor blocks; readiness is the Stage's (implicit fence as a sync file in
  its epoll; explicit acquire points as a DRM syncobj eventfd); release points are signalled,
  never waited on. Found outside this crate and sent to `main` (render's and the Program's): see
  "Outside this crate" below.
- **Protocols for programs' performance:** `wp_tearing_control_v1` (own module) and
  `wp_content_type_v1` (Smithay), double-buffered, delivered in `SurfaceCommit` (S-13);
  `SurfaceCommit::buffer_source()` for viewport crops and the `out_of_buffer` check (S-12);
  scan-out tranches intersected with the sampled formats (B-07). Already present before this
  round and tested: `wp_viewporter`, `wp_fractional_scale_v1`, `zwp_relative_pointer_v1`.
- **Xwayland without fork** (X-07): `posix_spawn` with `adddup2(fd, fd)` in vendored Smithay;
  strace shows `clone3(CLONE_VM|CLONE_VFORK|CLONE_CLEAR_SIGHAND)` and the X11 test passes.
- **Harness:** `src/bin/pacing-probe.rs` (feature `demo`: shm, frame-callback driven, feedback
  for every commit; prints intervals, missed refreshes, commit-to-presented latency),
  `scripts/programs-harness.py` (probe, vkcube, mpv on a local 1080p60 test pattern; under Niri,
  and inside lince-next nested with the canvas idle or panning; WAYLAND_DEBUG commit intervals
  for vkcube and mpv; compositor CPU per program frame over a baseline without the program),
  `scripts/measure-harness.sh` (the lock, quiet, ambient, the run). Build the probe with
  `cargo-guarded.sh compositor build --profile fast -p lince-compositor --features demo --bin
  pacing-probe`; generate the video with ffmpeg's `testsrc2=size=1920x1080:rate=60` into
  `/tmp/lince-compositor-harness/testsrc-1080p60.mp4`; make the data directory with
  `lince-next --data /tmp/lince-compositor-harness/next-data fixtures`; then
  `nix develop .#interface -c crates/compositor/scripts/measure-harness.sh <out> <lince-next>
  --runs 3 --seconds 8`.

- **The glue's program-side fixes** (one-off, `main`'s permission, 25 Nov): in
  `crates/next/src/programs.rs` routed input finds its window through a map from the Stage's
  window id (no search, no allocation per event); no implicit read fence is exported when the
  commit carries an explicit acquire point; new windows are told the first output's scale
  (`Config::default_scale`). `crates/next/scripts/build-measure.sh` optimises
  `lince-compositor`, Smithay, wayland-server and wayland-backend in the measured build. Still to
  forward there as the Stage's side lands: `PointerConstraintChanged` (shell holds the cursor),
  the relative motion (shell's `ProgramEv::RelativeMotion`), the hints and the source rectangle
  (render), per-output `set_surface_scale`.

- **Locked figures** (25 Nov 21:20–21:30, `fast`, under the lock but not quiet: other
  workstreams' compiles at 6 cores' worth, load 8.6–8.9, 2.9–3.3 GHz; medians of three
  round-robin runs; `target/next-compositor/measure/2026-11-25-round3-benches/summary.txt`).
  One program's commit at 1 / 10 / 50 programs (each with a window and an open menu): before
  11.8 / 11.8 / 15.3 µs, after 10.4 / 10.6 / 11.0 µs. Pointer motion before 2.3 / 6.5 / 25.2 µs,
  after 2.1 / 2.1 / 2.2 µs. `surface_under` before 0.62 / 1.21 / 3.78, after 0.14 / 0.14 /
  0.15 µs. Popup constraint before 0.24 / 0.88 / 3.60, after 0.20 µs. Presented + release + flush
  1.8–2.2 µs either way (wayland-backend's flush visits every client: +0.4 µs at 50). Xwayland
  start with 1 GiB resident: fork 40–164 ms (median 62) and a writing thread stalled 21–83 ms
  (median 37); posix_spawn 0.4–3.4 ms (median 0.6), stall 0.01–3 ms (median 0.02).
- Open: `bench_commits`' "terminal among 30 other windows" is still about 4 µs above the window
  alone (14.7 vs 10.8 µs; before 15.5 vs 11.6) while `bench_scaling` is flat at 50; its 30 other
  clients never read their sockets — find what is sent to them.

- **The programs' harness, first locked figures** (25 Nov 22:08–22:22; three runs of 8 s each;
  normal priority; the dev lince-next of 22:02 with the frame path and the Compositor at
  opt-level 3, backend unoptimised — not yet the `fast` build; machine quiet of compiles, load
  3.3–3.5, but a Firefox playing video kept the GPU 50–54 % busy, package 79–83 °C;
  `target/next-compositor/measure/2026-11-25-round3-harness/`, `summarize-harness.py`).
  Program fps, median [range]; late intervals (> 1.5 periods) per 8 s:

  | program | under Niri | lince-next, canvas idle | lince-next, canvas panning |
  | --- | --- | --- | --- |
  | probe (shm 900 × 600) | 60.00, 0 late | 59.88 [59.50–60.00], 1 [1–4] | 59.50 [59.25–59.63], 4 [3–6] |
  | vkcube (900 × 600) | 60.00, 0 late | 59.74 [59.72–59.86], 1 [0–1] | 59.86 [59.30–60.04], 1 [0–3] |
  | mpv 1080p60 | 60.28 commits/s, 0 late, vsync jitter 0.05 | failed: closed on a protocol error (below) | same |

  Compositor CPU per program frame over its own baseline: Niri 0.72 ms (probe), 0.44 (vkcube),
  0.84 (mpv); lince-next idle 1.30 (probe), 1.69 (vkcube) — its baseline at rest is 0 ms/s, so
  each program frame costs a whole Stage frame and its present to Niri; the Stage thread's share
  is 0.40–0.42 ms. While panning lince-next spends 180–190 ms/s anyway and a program frame adds
  0.14–0.18 ms. Commit-to-presented p50: 33.0 ms under Niri, 16.3 ms nested — not like for like:
  nested, lince-next reports its frame reaching Niri, without Niri's composition. Findings: the
  program misses refreshes while the canvas pans (render's side, per-frame logs to follow);
  lince-next's presentation `seq` counts the Stage's flips, not vblanks; mpv inside lince-next
  sent `wp_viewport.set_destination(0, 0)` after configure_bounds(0, 0) — the glue now gives the
  output's usable area as bounds (to be confirmed).

- **Explicit sync's timeline identity** is the `Arc<OwnedFd>` of each timeline object (B-05's
  contract): keep one per object, made at import, cloned into each point — render's Stage caches
  its syncobj handle by the Arc's address and evicts at strong count 1.
- **wl_surface.enter only with content** (X-08): `set_surface_outputs` records a window's
  outputs; surfaces enter them when they have a buffer. mpv sized its window to nothing when
  told its output before its first buffer.

### Outside this crate (sent to `main`)

- Stage (render), `crates/stage/src/stage/windows.rs`, work proportional to every surface:
  `surfaces_shown` per flip per output, `surfaces_want_frame` per clock decision,
  `surfaces_completed` per completed frame, `refresh_foreign` (rebuild and sort) per latch;
  `watch` searches its slots linearly; explicit sync imports the timeline (three ioctls) per
  commit. S-10 (target time, FIFO) is not latched, so lince-next runs `content_timing: false`.
  `TreeSurface` has no source rectangle: viewport crops show uncropped.
- Program (`crates/next/src/programs.rs`): `program_input` searches every window and allocates
  per input event; `commit` exports the implicit read fence even under explicit sync;
  `PointerConstraintChanged`, the relative motion, `set_surface_scale` and the new hints are not
  forwarded yet. `scripts/build-measure.sh` leaves `lince-compositor` and Smithay unoptimised in
  the measured build.
