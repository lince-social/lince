# `lince-compositor` — hand-off

The protocol side of Lince's interface core: other programs' windows (Wayland, and X11
through Xwayland), on Smithay 0.7, driven from the Stage thread. Read with
[`DECISIONS.md`](DECISIONS.md) (every gap, deviation and reading, numbered); this file says where
the crate stands and how to continue. Owner: the Compositor workstream (`compositor`), round 6
from 26 November evening (rounds 1–5 before). Shared rules:
`.agents/reports/interface-architecture/07-workstreams.md`. The glue in
`crates/interface/src/programs.rs` is this workstream's too, by `main`'s standing permission (the
Program edits that file as well: exact edits only, commits through 07 §5's guarded form).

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
- **Who calls it:** the Program's glue, `crates/interface/src/programs.rs` (`Programs`, a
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
| Data | `wl_data_device_manager` v3 (own, X-02: drops onto the canvas), `zwp_primary_selection_device_manager_v1`, XDND with X11 programs both ways (X-10) | selections never read here (X-01) |
| Scale | `wp_fractional_scale_manager_v1` (X-05) | `set_surface_scale` per tree |
| Capture | `ext_image_capture_source_v1` (output, toplevel), `ext_image_copy_capture_v1`, `zwlr_screencopy_v1` v3, `ext_foreign_toplevel_list_v1` (C-01..C-03) | private by default; capability-gated (X-04) |

Hot-path costs measured in round 2 (`fast` profile, under the lock, desktop in use, package
90–94 °C; `target/next-compositor/measure/`): a commit 7.6 µs, a commit among 30 windows
11.2 µs, a key with the Stage's masks 1.7 µs, idle dispatch 0.6 µs.

## 3. Rounds

**Round 7 (28 November; the port to completion: code and `cargo check` only, nothing run).** The
compositor lines of chunk 5b of `.agents/port-chunks.md`: dialogs and their parents, a program's
own move, resize, maximise and minimise, desktop automation for helpers, the display settings.
State of each in §7 "Round 7".

**Round 6 (26 November, evening), queue in order (`main`'s brief): the remaining correctness gaps
that real programs hit, in park mode.** A late `wl_pointer`'s enter (and the keyboard's and
selection devices' state for objects made late); a confinement activated mid-batch; a move, not
a copy, into a program end to end with Content removing what moved; X11 drag and drop (XDND);
cursor capture sessions and tablet pads if Smithay allows. State of each in §7 "Round 6".

**Round 5 (26 November, afternoon), queue in order (`main`'s brief): games and programs behaving
natively — input, drops, responsiveness.** Pointer-lock leaks (no absolute motion to a locked
surface across clicks, the wheel and a lock taken mid-batch); an end-to-end drop of a granted
file into a real program; "not responding" (pings on input, shown by the Program as an ordinary
element); canvas-drag feedback (`CanvasDragTarget`, a move's `CanvasDragFinished` to Content,
the Stage's API agreed with shell through `main`); later X11 drag-and-drop, cursor capture
sessions, tablet pads. State of each in §7 "Round 5".

**Round 4 (26 November), queue in order (`main`'s brief):** game input end to end in the glue;
per-output fractional scale; the classified rerun once render's DR-40 and DR-37 are in (mpv once
the nested host reports the parent's presentation); the ~4 µs of `bench_commits`' terminal among
30 windows; then drags from the canvas into programs, X11 drag-and-drop and ping, cursor capture,
tablet pads. State of each in §7 "Round 4".

**Round 3 (25 November):** this file; the commit path audited for constant time and no waits,
benchmarked at N = 1, 10, 50 windows; the protocols programs' performance needs (viewporter's
crop, fractional scale, relative pointer, tearing control, content type, scan-out tranches);
Xwayland without fork; a nested harness (a Vulkan client and mpv, idle and panning canvas, against
Niri). Recorded in §7 "Round 3".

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
  its XDND tests run a real X11 drop target (x11rb, a thread) and one waits out the 5 s
  patience of a drop that never finishes. `tests/late.rs` covers objects programs make late.
  `tests/capture.rs`'s grim test needs `grim` and skips without it. The harness's data source
  writes more than 32 KiB from a thread of its own (the reader runs on the test thread).
- **Benchmarks** (`tests/bench.rs`, ignored by default) time the compositor's side only. Run
  under the measuring lock (07 §4), `fast` profile, launched directly:

  ```sh
  nix develop .#interface -c env CARGO_TARGET_DIR=…/target/next-compositor CARGO_BUILD_JOBS=2 \
    $G/cargo-guarded.sh compositor test --profile fast -p lince-compositor --test bench --no-run
  # then, holding the lock, run the printed test binary directly:
  <binary> --ignored --nocapture --test-threads 1
  ```
- **Demo** (`--features demo`): `compositor-demo [--no-window] [--] PROGRAM [ARGS…]` hosts one
  program on its own socket and shows its shm frames in a Niri window (T-02). Also
  `pacing-probe` (§7, round 3), `lock-probe` (takes the pointer as a game does and reports what
  it got) and `virtual-pointer` (moves a *nested* compositor's pointer through
  `zwlr_virtual_pointer_v1`; never point it at the desktop's).
- **The glue's tests** live in lince-interface (`crates/interface/src/programs.rs`, module `tests`, the
  `end_to_end` ones run the real Stage on its null host with the Compositor in its loop and a
  real Wayland program). lince-interface is built in `target/next-backend` with
  `crates/interface/scripts/build-measure.sh`'s settings, as this workstream:
  `nix develop .#interface -c crates/compositor/scripts/interface-build.sh test --bin lince-interface --
  programs::` (or `build`; a backend rebuild there takes ~20 min when the engine changed).
- **Game input, nested** (`scripts/lock-check.sh <out> <lince-interface | --direct> [--confine |
  --mid-batch]`, run through `run-guarded.sh compositor hang-watch.sh`, ~45 s): a Niri of its own opens as a window of the
  desktop's (focused through Niri's IPC so frames flow), lince-interface runs inside it with
  `lock-probe` as its program, and `virtual-pointer` drives the inner Niri's pointer: onto the
  probe, a click, 200 relative motions of (3, 1) at 500 Hz; the probe releases its lock after
  100, as a game opening its menu does. `--direct` runs the probe in the inner Niri itself (the
  baseline). The probe's last line is the summary: activations, relative motions (all, and while
  held), their sums, absolute motions while held (must be 0: lince-interface locked the inner Niri's
  pointer) and after the release. Since round 5, five clicks and five wheel steps come between
  the bursts while the lock holds (`buttons_held`, `axes_held`: they must arrive with no motion),
  and `--mid-batch` makes the probe ask for its lock at start, so the click that gives it the
  keyboard activates it in the middle of one batch: `virtual-pointer click-burst` writes the
  press, 40 relative motions and the release at once. `--confine-mid-batch` (round 6) does the
  same with a confinement to the middle half of the probe and 200 relative motions in the
  click's write, which carry the pointer past the region's edge before lince-interface hears of the
  confinement; the probe's `held_outside` must be 0.

## 5. Public API in one screen

- `Compositor::new(Config)`; `poll_fd`, `dispatch`, `take_events`, `flush`; `insert_client`.
- Outputs: `add_output`, `update_output`, `remove_output`, `set_active_output`, `usable_area`.
- Windows: `configure_toplevel` (answers `ToplevelNeedsConfigure`), `close_toplevel`,
  `set_popup_constraint`, `dismiss_popup`, `window_tree`, `window_root` (a surface's window),
  `surface_under`, `set_surface_outputs`, `set_surface_scale` (subsurfaces and open popups too),
  `ping`/`check_pings`/`set_ping_timeout` (the deadline on the compositor's own timer, W-09)/
  `end_program` (a program the user closes while it does not answer)/`kill_client` (X11:
  `WindowUnresponsive`, `x11_pid`).
- Buffers and presentation: `Event::Commit` (`SurfaceCommit`: buffer, damage, sync points,
  timing, geometry), `release_buffer`, `frame_done`, `presented`, `discarded`,
  `set_dmabuf_feedback`, `set_surface_dmabuf_feedback`.
- Input: `set_keyboard_focus`, `set_keymap_string`, `set_modifier_masks`, `forward_key_masks`,
  `pointer_motion` (never to a locked surface, I-11), `pointer_to` (before a button or a scroll
  frame: nothing sent when the pointer is there already), `pointer_relative_motion`,
  `pointer_button`, `pointer_axis`,
  `pointer_gesture`, `touch_*`, `tablet_*`. Pointer constraints: `PointerConstraintChanged` /
  `PointerConstraintRemoved` (I-04: active only while the window has the keyboard).
  `CursorChanged { image, surface }` (the surface that had the pointer).
- Data, session, capture: `set_selection`/`request_selection`, `set_canvas_drop`/
  `read_canvas_drop`/`finish_canvas_drop`/`cancel_drag`; native content into programs:
  `start_canvas_drag` → `CanvasDragTarget`, `CanvasDragSend { mime_type, fd }`,
  `CanvasDragFinished` (X-09); `confirm_lock`,
  `create_activation_token`, `set_capture_allowed`, `capture_done`/`capture_failed`.
- Xwayland: `start_xwayland` → `XwaylandReady { display }`.
- A program's own gestures: `MoveRequested` / `ResizeRequested` → the caller's grab, then
  `pointer_taken` (W-10).
- Desktop automation (X-11): `ClientCaps::automation` at `insert_client`;
  `Event::AutomationSnapshot` / `AutomationInvoke` → `automation_reply`; `automation_changed`,
  `automation_revoke`, `automation_status`; `control::failed_json` and the limits.

## 6. Known issues and open questions

- **Upstreamable patches (the owner's call, as for V-02):** vendored Smithay's V-01 items 5–7
  (round 6): objects made late hear the seat's state (a pointer's enter, the keyboard's masks,
  the primary selection), an inactive constraint hears no `unlocked`/`unconfined` at a leave,
  and the window manager's two hooks for protocols it lacks (`X11Wm::connection`,
  `XwmHandler::xwm_event`). Each is marked `// lince:` and listed with what wlroots does in
  DECISIONS V-01.
- **The field's move through the real Stage** (queue item 3): **passes since shell's round 10**
  (main's one-off): the test's program never asked for a `wl_data_device`, so the drag had no device
  to enter it through — the Stage, Content (C-114), the glue and the Compositor were right all
  along (content's `null_stage` `a_fields_selection_is_dragged_out_through_the_real_stage` proves
  the Stage-and-Content half). The test now makes its data device, as the granted-file test does,
  and is no longer ignored (3 of 3).
- **A flaky glue test under load:** round 5's `a_granted_file_dragged_out_of_a_card_drops_into_a_program`
  failed once at "the drag entered the program" in a parallel `programs::` run at load 19
  (26 Nov 23:55), and passes alone and beside the move test. Its motion loop waits 30 s; under
  that load the parallel null Stages may need longer, or the drag mode may race the first motion.
- **The classified rerun after render's DR-37..DR-41** (26 Nov 01:24–01:33, the fast lince-interface
  of 00:55 frozen as `target/next-compositor/bench/lince-interface-r4-fast`, nested, high-weight
  scope, 8 s runs; run 1 whole and run 2 for probe and vkcube, cut to keep the hold under 20 min;
  not quiet: rustc at 1–7 cores, load 4.3–5.0, GPU 4–42 %, powersave 2.9–3.1 GHz;
  `target/next-compositor/measure/2026-11-26-round4-rerun/`). fps, late intervals per 8 s: probe
  Niri 60.06/0, idle 59.81/2, panning 59.88/1.5; vkcube 60.06/0, 59.96/1.5, 60.10/2; mpv
  60.06/0 (jitter 0.04), idle 59.92/2 (jitter 0.08; round 3: 75 late, 0.40), panning 59.87/3.
  Every probe miss is "in time, shown late" (DR-37 rule): callback 15–21 ms before the previous
  frame's parent-reported presentation, commit just after it, 8–13 ms before the latch; lince-
  interface's record shows 0–1 late frames per run, fewer than the misses, so part of them happen at
  the parent Niri (two compositors in a row), which the physical host does not have. Compositor
  CPU per program frame: probe 0.80 ms (Niri 0.83), vkcube 1.11 (0.81), mpv 1.62 (1.60).
  Commit-to-presented p50, now like for like (DR-41): 40.2 ms nested, 32.75 under Niri.
  The "25 ms/s at rest" of lince-interface alone was its start-up settle (Dynamics laying out the
  1,000 cards until ~4.1 s, inside the window from 2 s), not rest (the Program); the per-frame
  figures subtract baselines that overlap it the same way. The harness now counts CPU only after
  lince-interface's rest watch reports rest (`rest.changes`, plus 0.5 s) and records `rest_s`.
- **Synchronous X11 requests on the Stage thread:** Smithay's window manager reads window
  properties with round trips when a window maps or changes a property (and a selection target's
  name); a blocked Xwayland would stall the Stage there. The debug-only lookups are gone (V-01
  item 3); the rest would need an asynchronous window manager.
- Settled in round 3 with render (DR-33/34/35) and in the glue (one-off, `main`'s permission):
  the source rectangle and transform, commit timing and FIFO (`content_timing` on since
  1a301e5f), the hints, scan-out feedback from `SurfaceEvent::Scanout`, opaque regions, the
  configure bounds, the vblank `seq`.
- **FIFO check** (23:38–23:41, 2 × 8 s, `target/next-compositor/measure/2026-11-25-round3-fifo/`,
  frozen 23:06 lince-interface with fifo-v1 offered): mpv now starts inside lince-interface (X-08). With
  fifo-v1, Mesa commits twice per present (pairs 0.01–0.05 ms apart; the harness merges commits
  under 2 ms). vkcube nested 59.99 / 60.13 fps, 1 / 0 late — as under Niri (60.05, 0). mpv nested
  60.1 fps but 75 late intervals per run (p95 28 ms) and vsync jitter 0.40, against 0 and 0.00
  under Niri: its display-resample cannot lock to lince-interface's presentation times (nested, they
  are lince-interface's frame reaching Niri, not the parent's vblank) — render's.
- The pan misses (render's): the classified hold (23:26–23:31, probe nested, 3 × 8 s idle and
  3 × 8 s panning, frozen 22:51 lince-interface; `target/next-compositor/measure/
  2026-11-25-round3-classified/`, `scripts/summarize-harness.py --classify`) found 2/1/1 misses
  idle and 1/1/1 panning, every one "in time, shown late": the callback came 0.2–2.5 ms after the
  previous presentation and the commit ~0.1 ms later, ~14 ms before the next vblank, and the
  frame was still shown a refresh late. The Stage skipped the refresh or did not latch the ready
  shm commit (the upload worker's copy?). Sent to render through `main`.
- **The ~4 µs of a commit among 30 programs is wayland-backend's** (round 4, P-04): callgrind of
  `diag_commit_among_others` (only the measured loop's calls) gives 14,707 → 16,057 instructions
  per dispatch and 1,680 → 2,760 per presentation answer at 0 → 30 idle programs; strace shows
  the same system calls per commit (nothing is sent to the idle ones). The difference is
  `flush_clients` visiting every client (92 → 1,172 instructions per flush, two flushes per
  frame) and the dispatch's cleanup retaining every client's `wl_registry` (+400); each idle
  client's buffers are touched twice a frame, so under load cache misses add the rest. **Fixed by
  V-02** (DECISIONS): `crates/vendor/wayland-backend-patched/` (its `PATCHES.md` holds the exact
  diff), in the root `[patch.crates-io]` with `main`'s one-off permission; callgrind flat at
  0 → 30 idle programs (dispatch 14,805 → 14,721, the answer 1,738 → 1,738 instructions).
- Later: the Stage's side of native drags into programs (X-09: which drags carry data, the drag
  mode when one reaches a program window), X11 drag-and-drop (Smithay's window manager has no
  XDND), cursor capture sessions, tablet pads (Smithay 0.7 has none); in the glue, pinging
  windows with input and showing "not responding" (the Stage's clock); a `fast` lince-interface for
  gate figures (the Program builds it).

## 6b. Next steps, in order (end of round 6, 26 November)

Round 6's queue is done but for item 3's end-to-end test through the real Stage and item 5
(§7 "Round 6"). Round 5's list was done before it.

0. **Round 7's leftovers** (28 November):
   - Run round 7's tests and try it nested when testing is allowed again (the list above).
   - Tests still to write (round 7 has unit tests only: `control.rs`'s rate, flow, sealed
     reply and failure text; `automation.rs`'s pages, change bits, permissions, schema): in
     `tests/control.rs` here, a client without grants cannot see the global, a snapshot and an
     invocation go to the caller and its reply comes back sealed, the 33rd request of a burst
     is `rate-limited`, an unacknowledged helper is disconnected at 256 events, a revoke ends
     every binding; in the glue's `programs::tests::end_to_end`, a toplevel with `set_parent`
     maps over its parent and follows its move, `xdg_toplevel.move` during a press moves the
     window and the next click reaches what is under the pointer, `set_maximized` is answered
     with a maximised configure, `set_minimized` hides the window. `shell/program_asks.rs` in
     the Stage has no test of its own.
   - Automation: workspace names and the native item of a context need the Program to tell the
     glue (as `WindowList` goes the other way); the session programs' launcher should call
     `AutomationLink::helper` for helpers with capabilities, and `--helper` can go then.
   - `crates/host/src/display.rs` (display settings: modes, Test, Preview, Keep, Revert,
     Identify): see §6c.

1. ~~**The field's move, end to end**~~ (done in shell's round 10: the test's program had no data
   device; it passes now, not ignored).
2. **Recheck game input nested after changes**: `crates/compositor/scripts/interface-build.sh build`,
   freeze the binary with its tree, then `nix develop .#interface -c
   crates/compositor/scripts/lock-check-all.sh <out> <lince-interface>` (every variant through
   `run-guarded.sh` and `hang-watch.sh`). Expect under the lock: `motions_held` 0, `buttons_held`
   5 (6 with `--mid-batch`'s own press), `axes_held` 5, `relative_held` 100 with exact sums,
   `leaves_held` 0; confinements: `held_outside` 0. A Steam game only with the owner's go-ahead.
3. **XDND against real programs, nested**: the tests use x11rb clients; next, a real X11
   program (an X11 file manager or `xdnd`-capable editor in the inner Niri's lince-interface, never
   the owner's Firefox profile) dragged into and out of a Wayland program and the canvas.
4. **Cursor capture sessions** (C-01 refuses them): the Stage's cursor image and position per
   output, through `main` (render, shell); then `CreatePointerCursorSession` gets a capture
   session whose frames the Stage fills with the cursor, and enter, leave, position, hotspot.
5. **Tablet pads**: a vendored patch to Smithay 0.7's tablet seat (`zwp_tablet_pad_v2`), `main`'s
   call; the Stage would route pad buttons, rings and strips like the tools (I-10).
6. **Open since round 4**: Smithay's window manager still reads window properties with
   synchronous round trips when a window maps or changes (§6); XDND adds round trips only when a
   drag reaches or leaves an X11 window, never per motion.

## 6c. Display settings: what is there, and the design for the rest (round 7, not built)

`crates/host/src/display.rs` is the contract of the old display page: heads with their modes,
position, scale, rotation and adaptive sync; a request (`Test`, `Preview`, `Keep`, `Revert`,
`Identify`) and its response; a preview that reverts by itself after a timeout unless kept.

- **What the new hosts offer today.** The Stage's `Host` trait gives `OutputDesc` (name, size,
  period, scale) and nothing that changes a mode. `crates/host-drm` picks each connector's mode
  when it starts — the one its configuration names (`OutputConfig::mode`, `position`), else the
  preferred one, tried with a test-only modeset — and has no call to set another while it runs.
  The nested host's output is its window: its size is the parent compositor's, and there is
  nothing to set.
- **So nothing can be built through the existing interfaces** but a read-only list — which
  desktop automation's snapshot already gives (`Entry::Output`). A mode change needs a new call
  on the `Host` trait and its KMS implementation: host and GPU-path code (a modeset replaces the
  swapchain's buffers), which this round may not add and which only the owner can check, on a
  TTY.
- **The design, for when it may be built.** (1) `Host::output_modes(o) -> Vec<Mode>` and
  `Host::set_output(o, OutputSettings) -> Result<(), String>` (mode, scale, rotation, position,
  adaptive sync), atomic test-only first (`DRM_MODE_ATOMIC_TEST_ONLY`): `Test` is exactly that
  commit and changes nothing. (2) The Stage owns the Keep-or-Revert timer, not the page: a
  `Preview` applies the settings, records the previous ones and arms a deadline on the Stage's
  own timer (15 s, as the old page); `Keep` disarms it and saves; `Revert`, the deadline, a
  failed first flip, or the Stage's shutdown put the previous settings back. No path applies a
  mode without the deadline armed, so a mode the display cannot show can never stay. (3)
  `Identify` is ordinary content: a label pinned to each output's screen layer for a few
  seconds — no host call. (4) The page is a component on the content core (a view over the contract's
  `DisplaySnapshot`, copied as it is), reached from the edit panel; requests go to the Stage as
  `ShellRequest`s and the snapshot comes back as the window list does. (5) Nested, the page
  shows the one output read-only and says its size is the parent's.

## 7. Progress
## 7. Progress

### Round 7 (28 November; code only, never run)

Every line here was checked with `cargo check --tests` and nothing else: no test ran, on any
host. The tests written beside the code state what is expected.

- **Dialogs and their parents** (DECISIONS, the glue section; stage DS-96). Built: the glue's
  `Window::parent`, `Programs::adopt`; the Stage's `shell/program_asks.rs`
  (`set_window_parent`, the per-turn `window_children_tick`, the follow in `move_row`).
- **A program's own move, resize, maximise, minimise** (W-10 and the glue section). Built:
  `Compositor::pointer_taken`; the Stage's `program_move`, `program_resize`,
  `program_maximise`, `program_minimise`; the glue's four event arms and `maximised_first`.
- **Desktop automation** (X-11 and the glue section). Built: `src/control.rs` and
  `protocols/lince-park-control-v1.xml` here; `crates/interface/src/programs/automation.rs` (the
  contract, the snapshot, the permissions, the invocation, `AutomationLink`); the edit panel's
  Park page shows who is connected and "Revoke automation connections"
  (`lince_component_hosts::ParkAutomation`); `lince-interface window --helper GRANTS=CMD` starts a helper with
  grants.
- **Untested, in order of risk:** `pointer_taken` against Smithay's grab (a click after a
  program-asked move must reach the window under the pointer); a dialog over a fullscreen
  parent (pinned over it, back on the canvas when the parent leaves fullscreen); a dialog
  following a tiled parent to a new slot; the automation protocol end to end with a real client
  (the old runtime's client is `crates/park/src/control_client.rs`); the Park page's rows.
- **Not built, with why:** see "Next steps" below.

### Glue lines by Stage · shell under main's one-off (27 November, the Compositor paused)

- **Copy and paste** (stage DS-90; nothing changed in this crate). In `crates/interface/src/programs.rs`:
  `Event::SelectionChanged` → `Stage::programs_selection` and `Event::SelectionRequested` →
  `Stage::selection_requested` (the Stage asks Content for the data and one of its workers writes
  the program's pipe); `ProgramEv::Selection` → `set_selection` / `clear_selection`;
  `ProgramEv::SelectionRead` → `read_selection`: a pipe, `request_selection`, a worker
  (`lince_stage::shell::clipboard::read_within`: at most 64 MiB, 5 s idle, 60 s in all) that wakes
  the Stage's loop through the glue's wake pipe, then `Stage::selection_read`; `dispatch` calls
  `Stage::share_selections` (native selections are announced once a glue is there). Both
  selections, both ways; tests in `programs::tests::end_to_end`. Not built: the bridge to the
  parent compositor's clipboard when lince-interface runs nested.
- **Sizes asked of programs** (stage DS-91; nothing changed in this crate). In
  `crates/interface/src/programs.rs`: `ProgramEv::Configure { serial, size, states }` → `ask_window`:
  one `configure_toplevel` with the size and the states (`toplevel_configure`: activated,
  fullscreen, maximized, resizing, tiled on all four `Edges`), an X11 window through its window
  manager; the first configure and `fullscreen()` build theirs the same way. `Window` keeps
  `states`, `activated`, `configured` (the newest configure's serial), `acked` and `asked` (the
  Stage's serial for it); `commit()` answers the Stage (`Stage::window_configured`, at the end of
  `drain_events`, after the window's new tree) when the program acknowledged that configure — an
  X11 window at its next commit. `ProgramEv::Focus` tells the toplevel whether it is active
  (`set_activated`). The test client binds `xdg_wm_base` at version 2 and records each
  configure's states; test `a_tiled_program_is_configured_to_its_slot_and_shown_there`. Wanted
  from the Compositor one day: nothing — the calls existed.

### Round 6 (26 November, evening)

- **Objects a program makes late** (queue item 1; V-01 item 5, approved by `main`; 75ae0d6e). A
  `wl_pointer` made while its program already has the pointer heard nothing until the pointer
  left and came back (Smithay sent no `enter`; wlroots does). Now it hears `enter` at the
  pointer's point, with the serial of its program's last enter (Smithay checks `set_cursor`
  against it), then `frame`. The keyboard: Smithay already sent a late `wl_keyboard` its `enter`,
  but with Smithay's own modifier state, which under the Stage's masks (I-09) stayed all zero:
  Caps Lock, Num Lock and the layout wrong until the next change. `set_modifier_masks` now keeps
  Smithay's state equal to the masks (`KeyboardHandle::set_forwarded_modifier_state`). A late
  primary-selection device gets the current selection (the compositor's own `wl_data_device`
  already did; text inputs already got their `enter`). Tests: `tests/late.rs`, each case failing
  without its part.
- **A confinement activated mid-batch** (queue item 2; I-11 amended; 96c6dad5). A confined
  pointer is held as a locked one is: motion routed to the confining surface lands on the
  region's nearest point by the Stage's own rule (the glue's rectangles, half a unit inside the
  far edges), a clamped point where the pointer already is sends nothing, and a motion routed
  elsewhere or a leave is dropped. Found on the way and fixed (V-01 item 6, approved): Smithay
  sent `unlocked`/`unconfined` at every leave, even for a constraint already ended or never
  active (a waiting lock heard `unlocked` without `locked`; Chromium and Firefox drop their
  lock at it). The nested check gains `--confine-mid-batch`, and `lock-probe` counts held
  motions outside its region (`held_outside`). Tests:
  `a_confinement_activated_within_a_batch_keeps_the_rest_of_its_motion_inside`,
  `an_inactive_lock_hears_nothing_when_the_pointer_leaves`, the clamp's cases against the Stage's.
- **The nested check, round 6** (26 Nov 23:09–23:20, `scripts/lock-check-all.sh`; lince-interface
  built from the shared tree at 954d15d4, which contains 75ae0d6e, 96c6dad5 and 9f26ce8d, frozen
  as `target/next-compositor/bench/lince-interface-r6`, tree recorded beside it; builds running (load 12–20),
  desktop in use; `target/next-compositor/measure/2026-11-26-round6-lock/`). Under the
  constraint, absolute motions / presses and wheel steps / relative motions:
  - lock at the click: the inner Niri itself 0 / 5 and 5 / 100; lince-interface **0 / 5 and 5 / 101**
    (the probe lets go at 100; one more arrived in the same read), no leave while held.
  - lock mid-batch: Niri 1 (its own, at activation) / 6 and 5 / 100; lince-interface **0 / 6 and 5 /
    100, exact**, no leave while held.
  - confinement at the click: lince-interface 10 motions, all inside, 5 and 5, 100 relative.
  - **confinement mid-batch** (new, `-2` runs): Niri itself 306 motions inside, 6 and 5, 305;
    lince-interface **274 motions, `held_outside` 0** (clamped to 674.5, half a unit inside the
    region's 675 edge, as the Stage clamps), **6 and 5, 300 relative, held until the probe let
    go**. The first try with 200 motions in the click's write showed why the variant now comes
    back: nested, the inner Niri's own pointer escaped before lince-interface could ask it to confine
    (DS-39), went past lince-interface's window, and the next click there moved the keyboard away,
    ending the confinement (I-04) — a property of nesting, not of the physical host, where the
    Stage owns the pointer.
- **A move into a program, end to end** (queue item 3): the glue's
  `a_fields_text_moved_into_a_program_leaves_the_field` — the real Stage on its null host, the
  Program's extension with the Compositor, real Content with a field in an element, a real
  Wayland program. A click on the field and Ctrl+A select its text, a press on the selection
  should drag it out (Content's C-114 offers it as a move), the program accept it as a move,
  read it and finish, and Content, hearing `DragOutFinished` with `Move`, empty the field (its
  glyphs leave the screen; the field's text, handed back when the Stage stops, must be empty).
  It failed at the first step until shell's round 10 found why: the test's program had made no
  `wl_data_device`, so nothing could tell it a drag entered (the granted-file test makes one). It
  passes now (3 of 3), not ignored. The Compositor's half of a move is covered:
  `native_content_dragged_into_a_program` (X-09) and the glue's G-06 (a move's
  `CanvasDragFinished`). `open_window_full` gives the Stage the test's font database and hands
  back the Stage's grants for the Content a test runs.
- **X11 drag and drop, both ways** (queue item 4; X-10; V-01 item 7, approved; 9f26ce8d): `src/xdnd.rs`,
  on Smithay's window manager connection through its two new hooks. Into X11 programs: a
  Wayland program's or native content's drag over an X11 window makes the compositor the XDND
  source toward it (status, drop, finish, and the conversion of `XdndSelection` with `INCR` past
  256 KiB). Out of X11 programs: a press that makes an X11 program take `XdndSelection` maps an
  input-only `XdndAware` proxy over the X screen, the source's `XdndEnter` makes the drag the
  Stage's (`DragStarted`), and the target the Stage names is served — a Wayland program (offers,
  conversions into its pipe), the canvas (`CanvasDrop`, `read_canvas_drop`), or another X11
  window (entered as above; it reads from the source directly). A broken or hostile X11 program
  holds nothing (`main`'s conditions): a drop or conversion without progress ends after 5 s,
  transfers are bounded (4 at once, 64 MiB each). Tests in `tests/xwayland.rs` with real X11
  programs (x11rb source and target threads): `a_wayland_drag_drops_into_an_x11_program`,
  `a_large_drag_reaches_an_x11_program_in_pieces` (700 kB), `an_x11_program_that_never_finishes_a_drop_is_given_up`,
  `an_x11_drag_drops_into_a_wayland_program`, `an_x11_drag_drops_on_the_canvas`,
  `an_x11_drag_drops_into_another_x11_program`.
- **Cursor capture sessions and tablet pads** (queue item 5): not possible within this crate
  this round. Smithay 0.7's tablet manager has no `zwp_tablet_pad_v2` (pads would need a larger
  patch to its tablet seat: `pad_added`, groups, rings, strips, buttons, `main`'s call). A cursor
  capture session (`ext_image_copy_capture_cursor_session_v1`) needs the cursor's image and
  position per output from the Stage (a cursor frame the Stage fills, as for `CaptureFrame`, and
  enter, leave, position and hotspot), which the Stage does not give yet; C-01 still stops such
  sessions at once.

### Round 5 (26 November, afternoon)

- **Pointer-lock leaks fixed** (queue item 1, I-11; f0d1b4f8). `pointer_motion` sent
  `wl_pointer.motion` to a locked surface in two cases: the motion the glue sends before every
  button and scroll frame, and motion routed in the same batch after the motion (or the keyboard
  arriving with a click) that activated the lock, before the Stage heard of it. A game with a
  locked pointer saw the cursor jump at every click. Now the surface holding the active lock hears
  no motion whatever the caller sends it (one lookup in an almost always empty map); a motion to
  anything else still takes the pointer off it, which ends the lock (I-01). A click where the
  pointer already is sends no motion either: the glue puts the pointer with `pointer_to` (59b49169),
  which skips an unmoved one (the same `wl_fixed` point), while a routed `pointer_motion` is always
  sent (a first try deduplicated those too and broke a program that made its `wl_pointer` late). Tests: `a_locked_pointer_hears_no_motion_across_clicks_and_the_wheel`,
  `a_lock_activated_within_a_batch_stops_the_rest_of_its_motion`,
  `a_click_where_the_pointer_is_sends_no_motion` (both lock tests fail with the check disabled);
  the glue's `a_game_locks_the_pointer…` now clicks and scrolls three times under the lock with
  the host's pointer a pixel off, and asserts no motion.
- **The nested lock check, round 5** (26 Nov 16:20–16:25, `scripts/lock-check-all.sh`;
  lince-interface built from the shared tree at af2b0eb6, which contains ab24c6cf, frozen as
  `target/next-compositor/bench/lince-interface-r5`, tree recorded beside it; load 5.6–6.4, builds
  running, desktop in use; `target/next-compositor/measure/2026-11-26-round5-lock/`). Under the
  lock — absolute motions / presses and wheel steps / relative motions, sums:
  - lock at the first click: the inner Niri itself 0 / 5 and 5 / 100, exact; lince-interface **0** /
    **5 and 5** / **100, exact** (round 4: 1 absolute motion at the lock's first instant).
  - confinement, lince-interface: 74 motions, all inside the region; 5 and 5; 100, exact; no leave.
  - lock taken mid-batch (`--mid-batch`): the inner Niri 1 (its own, at activation) / 6 and 5 /
    100, exact; lince-interface 0 absolute motions, but the lock ended inside the batch. The Stage,
    not knowing of it yet, moved its pointer onto native content pinned over the window and sent
    `Leave`, and the Compositor let the leave end the lock. Fixed on the Compositor's side
    (I-11 amended: an active lock holds the pointer on its surface; it ends through the
    keyboard, its program, its surface's content, a session lock or a drag; tests
    `a_locked_pointer_gets_relative_motion_until_the_keyboard_leaves`,
    `a_lock_ends_when_its_window_unmaps`, 54d04e94), and on the Stage's under `main`'s one-off
    (DS-73, fd6f5a44: a lock gives its window the pointer, and presses, the wheel and a grab's
    release go to it whatever covers it, with no `Leave`).
  - **Rerun with both halves** (26 Nov 16:55–16:59; lince-interface from the shared tree at 83e0e484,
    which contains fd6f5a44 and 54d04e94, frozen again as `bench/lince-interface-r5`, tree beside it;
    `measure/2026-11-26-round5-lock-2/`): lock at the click 0 / 5 and 5 / 100, exact (Niri the
    same); **mid-batch 0 / 6 and 5 / 100, exact, no leave while held, the lock held until the
    probe let go** (Niri itself: 1 absolute motion at activation); confinement 104 motions, all
    inside the region, 5 and 5, 104 relative exact, no leave.
- **A granted file dropped into a real program, end to end** (queue item 2): the glue's
  `a_granted_file_dragged_out_of_a_card_drops_into_a_program` — the real Stage on its null host,
  the Program's own extension with its grants, Content played by the test: a press on a card
  with a drag region becomes `ShellRequest::DragOut` of a file grant (`DragBytes::Grant`);
  over the window the program is offered `text/uri-list` alone, accepts it as a copy; dropped
  there, it receives the granted file's `file://` URI from the glue's worker, reads the file
  through it, and finishes; Content hears `DragOutEnded { dropped: None }`. The test's setup
  fills `Programs::file_grants()` as `window.rs` does when the backend opens.
- **"Not responding"** (queue item 3, W-09 amended, G-05, agreed with the Program). Compositor:
  `set_ping_timeout` — each ping arms a one-shot timerfd in the pollable set for the earliest
  unanswered ping, and the dispatch it wakes reports the hang (before, a program that hung after
  the user's last click was reported only when something else woke the turn); a disconnected
  client's ping is dropped; `end_program` (SIGKILL by the connection's pid, or the X server's
  pid for an X11 window via XRes — never `_NET_WM_PID`, never the compositor or Xwayland; then
  the connection closed); `kill_client` closes the connection at once (wayland-backend cleaned
  up a killed client only after some client had input). Glue: a click, key, scroll or the
  keyboard arriving pings the window's program (at most once a second of input time per
  window); after 5 s without an answer its windows are not responding (Wayland by client, X11
  by window), published as sorted Stage ids through `WindowList::connect_not_responding` (the
  Program connects it beside `connect` in `window.rs`; Elements builds the signal and the
  ordinary element — a label with Wait and Close on the window — queued by `main`); a Close
  (`ProgramEv::Close`, the delete dialog's) on a not-responding window ends its program. Tests:
  `a_ping_timeout_reports_a_hung_program_on_the_compositors_own_timer`,
  `ending_a_hung_program_closes_its_connection_and_spares_the_compositor`; the glue's
  `a_program_that_stops_answering_is_not_responding_and_closing_ends_it` (a hung program
  named after the deadline, gone when it answers late, hung again and ended by
  `CloseWindows`, its windows leaving the set).
- **Canvas-drag feedback** (queue item 4): the Stage's API agreed through `main` and routed to
  shell (`Stage::canvas_drag_target(Option<DropAction>)` for the cursor — Copy: the theme's copy
  cursor or Grabbing, Move: Move, refused: NotAllowed — and
  `Stage::canvas_drag_finished(Option<DropAction>)` → `UiEvent::DragOutFinished { item,
  action }`, a move's end for Content; `lince_wire::DropAction`). The glue's two lines follow
  shell's commit (§6b).

### Round 4 (26 November)

- **Game input end to end** (queue item 1). Compositor: a constraint is active only while its
  window has the keyboard (I-04 amended: a binding that moves the keyboard frees a held pointer);
  a program destroying an active lock or confinement (a game opening its menu), its surface going
  away, the pointer taken by a session lock or a drag, are now reported (Smithay is silent about
  a destroyed constraint; the active ones, at most one, are looked at after each dispatch); a
  confinement's new region is reported again; pointer motion looks for a constraint to activate
  only on surfaces that made one (one set lookup); no relative motion during a drag.
  `Compositor::window_root` (new). Glue (G-01, G-02): `PointerConstraintChanged`/`Removed` →
  `Stage::set_pointer_constraint` (lock, or confinement in the window's space); `RelativeMotion`
  → `pointer_relative_motion`; a window that unmaps frees the pointer first; the Compositor's
  events are handled after input in the same turn. Tests: 4 new in `tests/seat.rs`; in the glue
  `a_game_locks_the_pointer_and_reads_relative_motion_until_the_keyboard_leaves` and
  `a_confined_pointer_stays_in_its_region` (the real Stage on its null host, a real program),
  `a_confinement_is_given_in_the_windows_space`. Nested check: `scripts/lock-check.sh` with
  `lock-probe` and `virtual-pointer` (demo bins): a Niri of its own as a window of the desktop's,
  driven through `zwlr_virtual_pointer_v1`, never the desktop's pointer.
- **Program drags in the glue** (found while wiring input): drags never reached another
  program's window — the glue ignored the Stage's drag mode. Now `DragStarted` turns it on,
  `DragEnded` off, `DragMotion`/`DragRelease` target the window under the pointer, `DragCancel`
  cancels. Test: `a_programs_drag_drops_on_the_canvas`.
- **Cursor and leave** (after shell's ad884747, DS-40): `CursorChanged { image, surface }` →
  `Stage::set_program_cursor` for the window of `surface` (`Hidden`, `Shape(from_css_name)`,
  `Surface`); `ProgramEv::Leave` → `pointer_motion(None)` only while the pointer is still on one of
  that window's surfaces (`Compositor::pointer_focus`, new). Test
  `a_program_hears_the_pointer_leave_for_the_canvas`.
- **The classified rerun** after render's DR-37..DR-41: §6 (mpv 75 → 2 late intervals per 8 s,
  the round-3 GPU-late misses gone as a class).
- **Game input, nested** (26 Nov 02:03–02:13, `scripts/lock-check.sh`, lince-interface built after
  shell's ad884747 with the glue, frozen as `target/next-compositor/bench/lince-interface-r4-leave`;
  `target/next-compositor/measure/2026-11-26-round4-lock/`). Direct baseline (the probe in the inner
  Niri): lock 0.2 ms after the click, 201 relative motions (100 while locked) with exact sums, 0
  absolute motions while locked, 101 after; cursor pixels at the pointer 401 → 0 while held.
  lince-interface nested (the check searches for a point where fixture cards do not cover the probe):
  exactly 100 relative motions while locked, exact sums, 1 absolute motion at the lock's first
  instant (to shell), motion again after the release, the leave for the canvas heard, the hidden
  cursor hidden in the parent (401 → 0 pixels). Confinement to the middle half: every confined
  motion inside, clamped half a unit inside the edge; one leave while confined where native
  content covers the window (to shell: motion inside a confinement stays the window's).
- **Native content into programs, the glue** (DS-43): `CanvasDrag` → `start_canvas_drag` (or the
  drag mode off when refused); `CanvasDragSend` → a worker writes the bytes, or a grant's
  `file://` URI (`grant_uri`: the granted file, or a path of named components still inside a
  granted folder). `Programs::file_grants()` is the slot the Program fills with
  `engine.file_grants` when the backend opens (asked of the Program through `main`); until then
  grant entries are not offered. Unit test `native_content_offers_its_bytes_and_a_granted_files_uri`.
- **Fullscreen before the first configure** (found by the nested check): a game's
  `set_fullscreen` before its first commit was dropped by the glue; now kept, the window
  configured fullscreen and filling the output from its first map.
- **Scale**: `set_surface_scale` reaches the window's open popups too (test
  `an_open_popup_follows_its_windows_scale`). Per-output scale waits for render's
  `WindowOutputs` (§6).
- **Native content dragged into programs** (X-09, from the later items): the compositor side —
  `start_canvas_drag`, offers to the program under the pointer, `CanvasDragTarget`,
  `CanvasDragSend`, `CanvasDragFinished`; tests `native_content_dragged_into_a_program` and
  `native_content_dragged_back_to_the_canvas`. The Stage's side is shell's and Content's.
- **No synchronous X round trips for log lines** (V-01 item 3): every X11 client message asked
  the X server for its atom's name on the Stage thread, only for a debug line.
- **X11 programs are pinged** (W-09, V-01 item 4, from the later items): `_NET_WM_PING` through
  a small Smithay patch; reported by window (`WindowUnresponsive`/`WindowResponsive`, X11 programs
  share Xwayland's client), `x11_pid` to end one. Test `x11_programs_are_pinged` (a real X11
  program that answers, then stops, then answers late).

### Round 3 (25 November)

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
  and inside lince-interface nested with the canvas idle or panning; WAYLAND_DEBUG commit intervals
  for vkcube and mpv; compositor CPU per program frame over a baseline without the program),
  `scripts/measure-harness.sh` (the lock, quiet, ambient, the run). Build the probe with
  `cargo-guarded.sh compositor build --profile fast -p lince-compositor --features demo --bin
  pacing-probe`; generate the video with ffmpeg's `testsrc2=size=1920x1080:rate=60` into
  `/tmp/lince-compositor-harness/testsrc-1080p60.mp4`; make the data directory with
  `lince-interface --data /tmp/lince-compositor-harness/next-data fixtures`; then
  `nix develop .#interface -c crates/compositor/scripts/measure-harness.sh <out> <lince-interface>
  --runs 3 --seconds 8 [--scope]` (`--scope`: lince-interface in the high-weight systemd scope `main`
  asks for measured runs, round 4). `summarize-harness.py --classify <out>` judges a callback
  late by render's DR-37 rule (after the presentation of the frame it belongs to);
  `--callbacks-after` for runs before DR-37.

- **The glue's program-side fixes** (one-off, `main`'s permission, 25 Nov): in
  `crates/interface/src/programs.rs` routed input finds its window through a map from the Stage's
  window id (no search, no allocation per event); no implicit read fence is exported when the
  commit carries an explicit acquire point; new windows are told the first output's scale
  (`Config::default_scale`). `crates/interface/scripts/build-measure.sh` optimises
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
  normal priority; the dev lince-interface of 22:02 with the frame path and the Compositor at
  opt-level 3, backend unoptimised — not yet the `fast` build; machine quiet of compiles, load
  3.3–3.5, but a Firefox playing video kept the GPU 50–54 % busy, package 79–83 °C;
  `target/next-compositor/measure/2026-11-25-round3-harness/`, `summarize-harness.py`).
  Program fps, median [range]; late intervals (> 1.5 periods) per 8 s:

  | program | under Niri | lince-interface, canvas idle | lince-interface, canvas panning |
  | --- | --- | --- | --- |
  | probe (shm 900 × 600) | 60.00, 0 late | 59.88 [59.50–60.00], 1 [1–4] | 59.50 [59.25–59.63], 4 [3–6] |
  | vkcube (900 × 600) | 60.00, 0 late | 59.74 [59.72–59.86], 1 [0–1] | 59.86 [59.30–60.04], 1 [0–3] |
  | mpv 1080p60 | 60.28 commits/s, 0 late, vsync jitter 0.05 | failed: closed on a protocol error (below) | same |

  Compositor CPU per program frame over its own baseline: Niri 0.72 ms (probe), 0.44 (vkcube),
  0.84 (mpv); lince-interface idle 1.30 (probe), 1.69 (vkcube) — its baseline at rest is 0 ms/s, so
  each program frame costs a whole Stage frame and its present to Niri; the Stage thread's share
  is 0.40–0.42 ms. While panning lince-interface spends 180–190 ms/s anyway and a program frame adds
  0.14–0.18 ms. Commit-to-presented p50: 33.0 ms under Niri, 16.3 ms nested — not like for like:
  nested, lince-interface reports its frame reaching Niri, without Niri's composition. Findings: the
  program misses refreshes while the canvas pans (render's side, per-frame logs to follow);
  lince-interface's presentation `seq` counts the Stage's flips, not vblanks; mpv inside lince-interface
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
  commit. S-10 (target time, FIFO) is not latched, so lince-interface runs `content_timing: false`.
  `TreeSurface` has no source rectangle: viewport crops show uncropped.
- Program (`crates/interface/src/programs.rs`): `program_input` searches every window and allocates
  per input event; `commit` exports the implicit read fence even under explicit sync;
  `PointerConstraintChanged`, the relative motion, `set_surface_scale` and the new hints are not
  forwarded yet. `scripts/build-measure.sh` leaves `lince-compositor` and Smithay unoptimised in
  the measured build.
