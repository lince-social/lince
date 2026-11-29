# host-drm — hand-off

The physical-session host of Lince's interface core: package B5 of `05s-work-items.md`,
built by the Seat workstream (`07-workstreams.md`). It runs the Stage on the real displays from
a TTY, with no other compositor below it:
- libseat for devices without root and for VT switching;
- KMS atomic commits with one clock per output, taken from page-flip events;
- libinput for input, udev for hot-plug;
- all behind `lince_stage::host::Host`.

Design sources: `04-tuned-architecture.md` §2, `04c` C4 step 11, C7, C10, C12.4; `02a`
§1.1–1.2; `05c`; `05m` §6, §8. Every choice the design leaves open is in
[`DECISIONS.md`](DECISIONS.md) (H-01 … H-23) with the proposals for the Host trait (P-1 … P-11).
The owner's check on the displays is [`TRY-ON-A-TTY.md`](TRY-ON-A-TTY.md).

## Round of 27 November: park mode's GPU optimisations (Seat, with main's one-off)

The owner's decision of 27 November (`05u` #37, #41): GPU optimisations in park mode, as long as
they are almost free in GPU wear. What this round built:

| Item | Where | State |
| --- | --- | --- |
| Opaque buffers with alpha on planes (H-25; Seat's queued item, render's DR-42) | `kms/commit.rs` `plane_blend`, `PlaneProps::blend_none`; `kms/formats.rs` `has_alpha`; `host/planes.rs` | built; 3 mock tests. The Stage still offers only XRGB/XBGR candidates: render's side is to offer ARGB/ABGR ones whose opaque region covers what is shown |
| The GPU's clock floor, read only (H-26) | `floor.rs`; `gpu_floor` in `DrmHost`'s stats | built; 3 tests on fake sysfs trees and 1 host test. The floor itself is set by a unit bound to the park session (the park module's `gpu.efficientFloor`, or the owner's own NixOS file), never by the host or lince-interface |
| `lince-interface window --host drm` (the Program's P-68, under main's one-off) | `crates/interface` | wired; never run here. Built, mock tests and the nested and headless paths unchanged |
| `CAP_SYS_NICE` at start, never passed on; children at the base nice (P-66, P-67) | `crates/interface/src/caps.rs`, `launch.rs` | built; `tests/children.rs` |
| The park module's `gpu.priority`, `gpu.efficientFloor`, `gpu.floorGroup` | `institute/packaging/linux/park-module.nix` | evaluated (nothing built or switched) |
| The owner's TTY check of all of it | `scripts/try-on-a-tty.sh interface [N] [--priority]`, `TRY-ON-A-TTY.md` "The whole interface" | written; for the owner |

Tests: `cargo test -p lince-host-drm` 106 pass.

## State (25 November)

**Built** (`src/`):

| Part | Where | What |
| --- | --- | --- |
| KMS as data | `kms/model.rs`, `kms/formats.rs` | resources, properties, modes (exact periods from timings), `IN_FORMATS` parsing, connector names |
| Rules | `kms/modes.rs`, `kms/assign.rs` | mode choice (preferred unless configured); CRTC and planes per connector (keeps the current pipe; panels first) |
| Commits as data | `kms/commit.rs` | full output state, frames (`FB_ID`, `IN_FENCE_FD`, `FB_DAMAGE_CLIPS`), cursor plane, plane rectangles, disable; ioctl layout |
| Real device | `kms/real.rs` | drm-ffi: snapshot, blobs, PRIME, ADDFB2 with modifiers, atomic commits, events, vblank query, dumb buffers |
| Probe | `kms/probe.rs`, `bin/drm-probe.rs` | read-only, without master; run on the reference machine (fixture `fixtures/reference-laptop.json`) |
| Host | `host/mod.rs`, `host/slot.rs` | `DrmHost`: start (probe, assign, rings with modifier tiers tested by the kernel, one blocking mode set), frames, flips into the clock, busy and refused commits, VT pause and resume, hot-plug; the Stage's host events (`Presentable`, `OutputChanged`, `Session`, `Touch`, `TouchFrame`, `Tablet`, `Lid`) and trait methods (`present_cursor`, `switch_session`, `set_leds`, `vblank_time`) |
| Plane step | `host/planes.rs` | direct scan-out of a full-screen opaque program buffer; overlay planes in composed frames; kernel tests cached by shape; framebuffer cache of program buffers; release at the replacing flip |
| Scan-out rings | `scanout.rs` | `GpuScanout` (Stage · render's `ScanoutImage`, committed in a0e0defa / fa9c112c), `DumbScanout` (CPU, for the check) |
| Cursor | `cursor.rs` | two ARGB8888 images per output: the built-in arrow, then the Stage's images (`CursorUpdate::Image`) in the idle buffer, with larger buffers when needed |
| Input | `input/mod.rs`, `input/layout.rs`, `input/libinput.rs` | libinput as `RawInput`; keys by evdev code (deduplicated across keyboards); relative motion with deltas; scroll frames; gestures; the pointer's plane across outputs; the host's own keys (VT switching, emergency exit); touch points, tablet tools (pressure, tilt, rotation) and the lid as host events of their own; keyboard LEDs |
| Session | `session/` | libseat (logind or seatd) |
| Hot-plug | `hotplug.rs` | udev monitor; primary GPU (`boot_vga`) |
| Helper thread | `worker.rs` | forced probes and mode sets off the Stage thread |
| Config | `config.rs` | `LINCE_DRM_*` |
| TTY check | `bin/drm-check.rs`, `scripts/try-on-a-tty.sh` | the host without the Stage, on the real displays |

**Tested:** 96 unit tests (`cargo test -p lince-host-drm`, list below) run every rule against a
recording KMS device, a scripted session, input and hot-plug, and a fake allocator
(`src/testing.rs`). One test runs the start-up on this machine's real resource layout (the
fixture). Clippy is clean for all targets.

What the tests cover:
- mode choice and parsing;
- CRTC and plane assignment;
- `IN_FORMATS` and DRM event parsing;
- commit construction: mode set, frame, cursor, disable, damage clips, the ioctl layout;
- the tested start-up mode set and its exact periods and phase;
- the modifier tiers when compression is refused;
- frames with and without a fence;
- flips into the clock and buffer ages;
- a busy CRTC (held until the flip, retried after 1 ms) and a refused commit;
- VT pause and resume with `Session` and `Presentable`, and a target acquired before a pause;
- unplug (`Presentable { false }`), plug into a free slot (`OutputChanged` before `Presentable
  { true }`), and a plug with no slot;
- Ctrl+Alt+F switching;
- the host's interim cursor commits before the vblank, and its cursor moving between outputs;
- the Stage's cursor: `present_cursor` reported as `Flip`, refused while busy; images in the idle
  buffer and in larger buffers; `Hide`; updates per output; no host commits once the Stage
  drives;
- `set_leds`, `vblank_time`, `switch_session`;
- outputs turned off, configured modes and positions, VRR;
- the plane step: direct scan-out, refusal rules, overlays, paint order, release, destroyed
  buffers, pause;
- the input mapping (keys, motion, buttons, scroll frames, gestures, touch points, tablet tools,
  the lid), the layout, the configuration, the keymap.

**Measured:** nothing on the displays yet. That needs the owner on a TTY (`TRY-ON-A-TTY.md`):
nothing here may take DRM master while the desktop runs. The read-only probe ran (H-22,
`DECISIONS.md` "Probe of the reference machine").

**Wired (27 November):** `lince-interface window --host drm` calls `lince_host_drm::open` on the
raised Stage thread (the Program's P-68). Never run on this machine: the owner's TTY check
(`TRY-ON-A-TTY.md`, "The whole interface") is its first run.

## How to build, test, run

Inside the repository, with the shared guard (07 §3–4):

```
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-seat CARGO_BUILD_JOBS=2 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh seat test -p lince-host-drm
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-seat CARGO_BUILD_JOBS=2 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh seat clippy -p lince-host-drm --all-targets
crates/host-drm/scripts/try-on-a-tty.sh build     # optimised drm-check and drm-probe
crates/host-drm/scripts/try-on-a-tty.sh probe     # read-only, safe inside the desktop
crates/host-drm/scripts/try-on-a-tty.sh run       # on a free virtual terminal only
```

## Public API

For the Program, on the Stage's thread:

```rust
let cfg = lince_host_drm::DrmConfig::from_env()?;
let (gpu, host) = lince_host_drm::open(cfg, lince_stage::gpu::DeviceConfig::default())?;
let (stage, grants) = Stage::new(gpu, host, links, StageConfig::default(), stats, status)?;
```

`open` does the following in order:
- opens the seat, waiting up to 5 s for this terminal to be in front;
- finds the seat's primary GPU (or `LINCE_DRM_DEVICE`) and opens it through the seat;
- starts libinput and the udev monitor;
- spawns the helper thread;
- creates the Stage's GPU on the KMS device's node (`Gpu::new_on_node`, `wsi: false`);
- builds the host, which sets every mode.

Under it are `open_session(&cfg) -> Parts` and `DrmHost::new(parts, allocator, cfg)`. The
allocator is `GpuScanout::new(gpu)` for the Stage, or `DumbScanout::new()` for CPU frames.

`DrmHost` implements `Host`:
- `outputs`, `sources` (one epoll fd), `target_formats`, `acquire`;
- `render_done` (sync file to `IN_FENCE_FD`), `present` (with the Stage's cursor update),
  `frame_completed`;
- `present_cursor` (a cursor-only commit reported as `Flip`), `switch_session`, `set_leds`,
  `vblank_time`;
- `poll`, `take_keymap`, `describe`, `stats`.

It sends `Presentable`, `OutputChanged`, `Session`, `Touch`, `TouchFrame`, `Tablet` and `Lid`
besides the frame and input events.

Beyond the trait:
- `switch_vt(vt)`, `pointer()`, `presentable(o)`, `last_vblank(o)`, `snapshot()`;
- `acquired_pixels(o)`: CPU frames;
- the plane step: `plan_planes(o, &[PlaneCandidate])` returns a `PlanePlan`. Then
  `present_direct(o, serial, cursor)` when the plan is direct (nothing composed), else the
  normal `present`, which carries the planned overlays. `take_released(o)` returns the program
  buffers no plane shows any more; `forget_buffer(buffer)` is for a destroyed buffer.

Crates it talks to:
- `lince-stage`: the Host trait and `PointerCtl` / `AxisFrame` / `PadGesture` (Stage · shell);
  `gpu::scanout` and `Gpu::new_on_node` (Stage · render).
- `lince-interface` (Program) wires it.
- The Compositor's buffers reach the plane step only through the Stage.

## Open questions and known issues

1. **P-1 … P-10 landed** (7de205f0) and the host uses them. What still waits on another
   workstream:
   - P-6's Stage side (Stage · render): arming `present_cursor` from the clock and passing the
     cursor update with each frame. Until then H-08's interim (the host's own pointer moving the
     plane) is what moves the pointer, and it diverges from the Stage's point under pointer
     locks (H-12).
   - P-11 (Stage · render): the plane step in the trait and its Stage side.
2. **Outputs are fixed when the Stage is built** (H-05). Unpresentable outputs are announced now
   (`Presentable`), so they cost no wake-ups. A monitor plugged into a machine whose slots are
   all taken waits for the next start.
3. **Stylus buttons** have no route in the Stage yet (H-11): they are counted and dropped.
4. **On hardware, unverified:** CCS scan-out from Vulkan-made images; EBUSY behaviour beside the
   helper thread's mode sets; the 0.75 ms cursor lead; hot-plug through udev. The TTY check
   covers all but CCS, which needs `lince-interface --host drm`.
5. **The plane step's Stage side does not exist yet.** It needs: choosing candidates (opaque,
   axis-aligned, nothing composed above), skipping composition for a direct frame, leaving
   overlay surfaces out of the draw list and out of the damage, and giving buffers back from
   `take_released` (P-11).

## Interims, and the P-item that removed each

P-1 … P-10 landed in Stage · shell's 7de205f0 (DS-20), and this crate moved onto them on 25
November: the tests cover every row. P-11 is routed to Stage · render after H2.

| P-item | Status here | Where |
| --- | --- | --- |
| **P-1** `Presentable` | **Done.** `Presentable { false }` when a slot stops presenting (pause, unplug, mode set); `{ true }` when its mode set is done. `acquire`'s `None` stays only as a guard (H-05) | `host/mod.rs`: `pause`, `reconcile`, `modeset_done` |
| **P-2** `OutputChanged` | **Done.** Sent before `Presentable { true }` when a mode set changed the description; `Resized` is no longer sent (H-15) | `modeset_done`, `rebuild_descs` |
| **P-3** `Session` | **Done.** `Session { false }` first in `pause`, `{ true }` in `resume`; `KeyboardLeft` and button releases stay (H-24) | `pause`, `resume` |
| **P-4** `Touch`, `TouchFrame` | **Done.** The touch-as-mouse emulation and `LINCE_DRM_TOUCH_AS_POINTER` are gone (H-11) | `input/mod.rs` |
| **P-5** `Tablet` | **Done**, with tilt and rotation from libinput. The tablet-as-mouse emulation is gone; stylus buttons are counted (no route yet) | `input/mod.rs`, `input/libinput.rs` |
| **P-6** `present_cursor`, `Hide`, `Image` | **Host side done:** cursor-only commits reported as `Flip`; per-output `Move` / `Hide` / `Image`; images in the idle buffer; larger buffers when needed. **The interim stays** until Stage · render's side calls them (H-08): the host's own pointer still moves the plane, and stops at the first Stage update. When render's side lands, delete `update_cursors`' pointer branch, `schedule_cursor`, `commit_cursor`, `cursor_due`, `Pending::Cursor` and the 0.75 ms lead | `host/mod.rs` cursor path; `cursor.rs` |
| **P-7** `switch_session` | **Done.** It goes to libseat; Ctrl+Alt+F stays as the safety net (H-10) | `Host` impl |
| **P-8** `set_leds` | **Done.** Every keyboard is lit, and later keyboards take the current state (H-19) | `Host` impl; `input/libinput.rs` |
| **P-9** `vblank_time` | **Done.** The kernel's last vblank without waiting, only while presenting (H-24) | `Host` impl |
| **P-10** `Lid` | **Done** | `input/mod.rs` |
| **P-11** the plane step in the trait | **Waiting** for Stage · render. When it lands: make `plan_planes`, `present_direct` and `take_released` the trait's, and emit `HostEvent::BufferReleased` in `planes_flipped` | `host/planes.rs` |

## Next steps, in order

1. The owner runs `TRY-ON-A-TTY.md`: the check (`run`), then the whole interface (`interface`, without
   and with `--priority`). Read the logs and the run records: flip intervals, missed vblanks,
   stats; the GPU queue's priority, the threads' and the launched programs' nice values and
   capabilities; direct and overlay frames; the floor. Fix what they show.
2. Stage · render's side of H-25: offer ARGB and ABGR program buffers whose opaque region covers
   what is shown (DR-42); the host shows them with their alpha ignored. Then measure a windowed
   Vulkan program (vkcube) on an overlay against composed.
3. When Stage · render's side of P-6 lands (the clock arming `present_cursor`, the update with
   each frame), remove H-08's interim as its row says. Do the same for P-11's row when it lands.
4. An integration test of the real GPU-less Stage (`Stage::new_null`) on `DrmHost`. The mock
   device gets a kernel-like scheduler: a non-blocking commit flips at the next vblank of its
   CRTC's grid, and a second commit on a busy CRTC gets `EBUSY`. Drive frames with
   `StageCtl::Sweep`, then check: flips at the period, `frames ≈ flips`, no `EBUSY`, and a full
   redraw after a scripted pause and resume. It needs `lince-wire` as a dev-dependency (for
   `channels()`). Begun and set aside at the coordinator's stop: it is not in the tree.
5. Stage · render's side of the plane step (P-11). Measure a full-screen video and a windowed
   video: GPU time should drop to zero in the direct case.
6. Measure on the TTY under the workloads (`05-staged-plan.md` "Priority"): flip intervals, late
   frames in a row, input-to-light with the cursor plane, VRR on a capable monitor.
7. Later:
   - HDR and 10-bit scan-out (`XRGB2101010` is on the planes);
   - output control from the Stage (mode, scale, rotation; `05m` §6, with test and preview
     through the helper thread);
   - gamma and colour;
   - async page flips for a direct-scanned game that asks for tearing (the device reports atomic
     async flips);
   - leases for VR.

## Render's delegation, 25 November (one-off, approved by the coordinator; Seat stopped)

Stage · render added, in `src/host/mod.rs`'s `impl Host for DrmHost`, the trait items the Stage
grew for P-11 and P-6 (`lince_stage::host`, additive with defaults), each delegating to this
host's own methods with field-by-field conversions: `has_cursor_plane` (the slot's cursor
exists, as `present_cursor` requires), `plan_planes` (`DrmHost::plan_planes`), `present_direct`
(`DrmHost::present_direct`; the target vblank is not needed), `take_released` and
`forget_buffer`. Nothing else changed; the 96 mock tests pass. The Stage now calls them (render's
DR-26, DR-31): cursor-only commits on outputs with a cursor plane, and direct scan-out of a
fullscreen opaque program, with the released buffers taken at every flip. So next step 3 (remove
H-08's interim) and step 5 (measure full-screen video: no GPU time in the direct case) are
unblocked; overlay planes are not offered by the Stage yet. Never run the DRM host on this
machine: the live desktop owns the display.

### Render's second delegation, 25 November (the coordinator's one-off: tearing and scan-out tranches)

- `CommitFlags::async_flip` and `CommitFlags::FLIP_ASYNC` (`DRM_MODE_PAGE_FLIP_ASYNC`).
  `present_direct` flips asynchronously when the Stage's candidate says the program accepts
  tearing (`PlaneCandidate.tearing`, kept in `Planes::next_tearing` by the trait's
  `plan_planes`), the device has `DRM_CAP_ATOMIC_ASYNC_PAGE_FLIP`, the plane already shows the
  program's buffers (only `FB_ID` changes) and neither the cursor nor an overlay rides on the
  commit. A refused async commit is retried vsynced at once, and the plan stays vsynced
  (`Planes::async_refused`) until composition resumes.
- `Host::scanout_tranche`: the primary plane's `IN_FORMATS` (its formats in the implicit layout
  when it has none) on the node's `dev_t`, for the Stage's scan-out hint (dmabuf feedback).
- Mock tests only (the DRM host was never run on this machine):
  `a_program_that_accepts_tearing_gets_async_flips_where_the_driver_offers_them`,
  `the_scan_out_tranche_is_the_primary_planes_in_formats_on_the_device_node`, and a bit of
  `kms::commit`'s flag test.

## Never run

What the port of 28 November changed on the physical session's path. **None of it was compiled
or run**; each line is for the owner's check on a TTY (`TRY-ON-A-TTY.md`), one at a time.

1. **Ctrl+Alt+Backspace now ends the session.** The host's code is unchanged (it sent
   `HostEvent::Close` and printed a line, and nothing read the request). The Program now takes
   the request after every turn (`Stage::take_close_request`, `crates/interface/src/tray.rs`) and
   ends the main thread's wait, as "Log out of Park" does. To check: start the session, press
   the chord, and see the terminal come back with the session's record printed.
2. **Display magnification** (H-27; `src/host/magnify.rs`, new). Changes to existing code, each
   small:
   - `kms/commit.rs`: `AtomicRequest::plane_source` (the four `SRC_*` properties alone).
   - `host/slot.rs`: the field `Slot::magnify` (`None` until a factor is given).
   - `host/mod.rs`: `magnify: None` in `make_slot`; `commit_frame` calls
     `Slot::source_entries` after `flip`; the three places that wrote the cursor plane
     (`commit_frame`, `commit_cursor`, `present_cursor`) call `Slot::cursor_entries` instead,
     which writes exactly what they wrote while `magnify` is `None`; `plan_planes` passes no
     candidates for a magnified output; `Host::set_magnification` calls
     `DrmHost::magnify_output`.
   - **With no magnification ever asked, no commit differs from before.** A saved
     magnification is asked at start (`park.json`, `outputs.<name>.magnification`), so for
     the first TTY runs keep that key out of the file, or check it on purpose.
   - To check: in the session, run "Increase display magnification" (the palette:
     `/accessibility/magnification-increase`) with the pointer on a display. Expected: the
     picture enlarges by a quarter around the pointer and follows it; the cursor's tip points
     at what it clicks; "Reset display magnification to 1×" puts the whole picture back. If
     the driver cannot scale the plane, a notice says so and nothing changes. Watch for: a
     black or frozen display after the first magnified frame (then Ctrl+Alt+Backspace, or
     another VT), and `frame commit failed` lines on standard error.
3. **A display's mode changed while running** (H-28; `src/host/mode_change.rs`, new). Changes
   to existing code: `mod mode_change;` and two trait methods in `host/mod.rs`
   (`output_modes`, `set_output_mode`) that call it. The mode set itself is `reconcile`'s
   existing branch for a connector that wants another mode; it had only ever been reached by
   a monitor change, and never on this machine.
   - Nothing asks for a mode at start. Only the display editor's "Try" does, through the
     Stage's trial (`Stage::try_output_mode`), which puts the mode before back after 15 s
     unless "Keep" is chosen.
   - To check, with a second way in at hand (ssh, or another VT): edit panel, Customization,
     Displays, "Modes" (the status line lists them), type one that is not the shown one,
     "Try". Expected: the display goes dark for the mode set and comes back in the new mode;
     the interface is laid out for the new size; after 15 s without "Keep" the mode before
     comes back the same way. Then try again and choose "Keep", then "Try" the first mode
     and "Keep" to end where it started. Watch for: `a mode set failed` or `outputs could
     not be enabled` on standard error (the output then stays dark until the deadline brings
     the mode before back), and a display that stays dark after the deadline.
   - With display magnification on, a mode change keeps the factor; the part shown is
     recomputed for the new size at the next commit.
4. **A display turned off or on, placed, scaled, synced or turned while running** (H-29;
   `src/host/arrange.rs`, new). Changes to existing code, each small:
   - `host/slot.rs`: the field `Slot::asked` (nothing asked until a change comes).
   - `host/mod.rs`: `pub mod arrange;`; `asked: Asked::default()` in `make_slot`; two trait
     methods (`output_state`, `change_output`) that call the new file; in `reconcile`, a
     connector that comes back prefers the slot it had (one `filter` before the old `find`);
     `plan_planes` passes no candidates for a turned output.
   - `host/magnify.rs`: `Slot::source_entries` ends with `self.asked.entries(…)` and
     `Slot::cursor_entries` passes the plane's place through `self.asked.cursor(…)`. **With
     nothing asked, both write exactly what they wrote before.**
   - **Nothing here runs at start.** Scale, place and adaptive sync are taken from the
     configuration at start as before; while running they come from the display editor's
     "Save" and from a previewed arrangement. Off, on and the turn come only from "Preview
     arrangement", which puts everything back after 15 s unless "Keep arrangement" is chosen.
   - To check, one at a time, with a second way in at hand (ssh, or another VT) and two
     displays connected. Edit panel, Customization, Displays:
     1. **Scale and place:** type a scale (1.25) for a display, "Save display …". Expected:
        the interface on that display is laid out larger at once, nothing goes dark. Type a
        position for the second display ("0, 0" for it and "1920, 0" for the first), save
        both: the pointer crosses between them on the other side.
     2. **Adaptive sync:** switch it and save. Expected: either the status line says the
        display does not change it while it shows a picture (the kernel's test refused; the
        choice is taken at the next start), or nothing visible changes and
        `"vrr"` in the run record's host description follows. Watch for `frame commit
        failed` on standard error: then Ctrl+Alt+Backspace.
     3. **Off and on:** for the second display choose "Turn this display off: Yes", then
        "Preview arrangement". Expected: it goes dark, the pointer stays on the first; after
        15 s it comes back by itself (a mode set, as at a hot-plug). Preview again and "Keep
        arrangement": it stays off; choose "No" and preview and keep to bring it back. With
        one display connected, or both set to off, the status line refuses and nothing
        changes.
     4. **Half a turn:** "Upside down (half a turn): Yes", "Preview arrangement". Expected:
        the picture shows turned by 180°, the pointer's tip still points at what it clicks
        (seen upside down), and after 15 s it is upright again. If the driver refuses, the
        status line says the display cannot show its picture turned and nothing changes.
        Watch for a pointer that is upright or lands elsewhere than its picture, and for
        `frame commit failed`.
   - Touch and tablet points on a turned display are mapped back since item 5.
5. **A picture turned a quarter turn** (H-30; 28 November night; compiled with `cargo check`,
   never run). The editor's choice is now "Picture: upright / turned 90° clockwise / upside
   down (half a turn) / turned 270° clockwise", tried only in a previewed arrangement. Changes
   to existing code, each small:
   - `host/arrange.rs`: `Asked::quarter` and `quarter_next`, `Quarter`, `rotation_name`,
     `Asked::shown`, `wanted`, `turned`, `enable_entries`; `Asked::entries` also writes a
     quarter turn's `rotation`; `Asked::cursor` takes the image's size and places the plane
     on a quarter-turned picture; `Slot::adopt_quarter`; `change_turn` now decides between
     the old half-turn code (`change_half`, its body unchanged but for one `rebuild_layout`)
     and `change_quarter` with `test_quarter`; `state_of` reports `Asked::wanted`.
   - `host/slot.rs`: `Slot::picture` (the mode's size, sides exchanged for a quarter turn).
   - `host/mod.rs`: `make_ring`, `rebuild_descs`, `rebuild_layout` and `present`'s damage
     use `picture()` where they used `size()`; `enable_request` adds `enable_entries` and
     hides the cursor plane for a quarter turn; `reconcile` takes a quarter turn asked for
     (`adopt_quarter`) and sets that slot again; `modeset_done` forgets the cursor plane's
     state on a turned output; `plan_planes` passes no candidates for any turned output;
     `rebuild_layout` tells the pointer's layout each output's turn; `describe` says `"turn"`.
   - `host/magnify.rs`: the part and the cursor's place are computed in the picture's size.
   - `cursor.rs`: `Cursor` keeps the image last given and its size; `write_image` takes a
     turn; `Cursor::set_turn`; `arrow_image`.
   - `input/layout.rs`: `LayoutOutput::turn`, `upright`, `Layout::turn`; `at_normalized`
     turns a touch or tablet point back onto the picture.
   - **With no turn asked, every one of these writes and computes what it did:** `picture()`
     is `size()`, `enable_entries` adds nothing, the cursor is written and placed upright,
     `adopt_quarter` is one `Option::take` in `reconcile`, an output's turn is `Normal`.
   - **Nothing here runs at start and nothing is saved.** A turn comes only from "Preview
     arrangement", which puts everything back after 15 s unless "Keep arrangement" is chosen;
     kept, it lasts until the session ends.
   - To check, with a second way in at hand (ssh, or another VT). Edit panel, Customization,
     Displays; one display is enough:
     1. **A quarter turn tried:** press the display's "Picture: upright" once ("turned 90°
        clockwise"), then "Preview arrangement". Expected, either: the status line says the
        display cannot show its picture turned a quarter turn (the kernel's test refused:
        nothing changed, and that is the end of the check on this hardware), or the display
        goes dark for a mode set and comes back with the interface laid out for the
        exchanged sides and the picture's top at the display's right-hand edge; after 15 s
        it goes back the same way to upright.
     2. **Which way it turned:** with your head tilted to the right the picture must read
        upright. If it reads upright with your head tilted to the left, this driver counts
        rotation the other way: exchange the two names in `arrange::rotation_name`.
     3. **The pointer:** during the 15 s, move the mouse. Expected: the arrow shows turned
        with the picture, its tip on what it points at; pushing the mouse away from you
        moves it towards the picture's top (the display's right-hand edge). Watch for an
        arrow that is upright, turned twice, or away from what it clicks (a driver that
        turns its cursor plane with the primary plane would do that), and for `frame commit
        failed` on standard error.
     4. **Kept, then back:** preview again and "Keep arrangement"; the run record's host
        description says `"turn": "Clockwise90"` for the output. Then choose "Picture: upright", preview and keep. Then the same once for "turned
        270° clockwise".
     5. **From one to the other:** with a quarter turn kept, choose "upside down" and
        preview: the status line says to keep it upright first, and nothing changes.
     6. **Touch or tablet,** if one is connected and mapped to the turned display: a touch
        lands on what is shown under the finger, for a quarter turn and for half a turn.
     7. **With display magnification on** (item 2): the enlarged part follows the pointer on
        the turned picture.
   - Watch for, at every step: `a mode set failed` or `outputs could not be enabled` (the
     display then stays dark until the 15 s are over and comes back upright; if it does not,
     switch to another VT and back, which sets every display again), and a display that
     stays dark after the deadline.
