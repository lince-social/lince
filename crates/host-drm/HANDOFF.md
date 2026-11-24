# host-drm — hand-off

The physical-session host of Lince's new interface core: package B5 of `05s-work-items.md`,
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

## State (24 November)

**Built** (`src/`):

| Part | Where | What |
| --- | --- | --- |
| KMS as data | `kms/model.rs`, `kms/formats.rs` | resources, properties, modes (exact periods from timings), `IN_FORMATS` parsing, connector names |
| Rules | `kms/modes.rs`, `kms/assign.rs` | mode choice (preferred unless configured); CRTC and planes per connector (keeps the current pipe; panels first) |
| Commits as data | `kms/commit.rs` | full output state, frames (`FB_ID`, `IN_FENCE_FD`, `FB_DAMAGE_CLIPS`), cursor plane, plane rectangles, disable; ioctl layout |
| Real device | `kms/real.rs` | drm-ffi: snapshot, blobs, PRIME, ADDFB2 with modifiers, atomic commits, events, vblank query, dumb buffers |
| Probe | `kms/probe.rs`, `bin/drm-probe.rs` | read-only, without master; run on the reference machine (fixture `fixtures/reference-laptop.json`) |
| Host | `host/mod.rs`, `host/slot.rs` | `DrmHost`: start (probe, assign, rings with modifier tiers tested by the kernel, one blocking mode set), frames, flips into the clock, busy and refused commits, VT pause and resume, hot-plug, cursor-only commits |
| Plane step | `host/planes.rs` | direct scan-out of a full-screen opaque program buffer; overlay planes in composed frames; kernel tests cached by shape; framebuffer cache of program buffers; release at the replacing flip |
| Scan-out rings | `scanout.rs` | `GpuScanout` (Stage · render's `ScanoutImage`, committed in a0e0defa / fa9c112c), `DumbScanout` (CPU, for the check) |
| Cursor | `cursor.rs` | two ARGB8888 images per output, the built-in arrow |
| Input | `input/mod.rs`, `input/layout.rs`, `input/libinput.rs` | libinput as `RawInput`; keys by evdev code (deduplicated across keyboards); relative motion with deltas; scroll frames; gestures; the pointer's plane across outputs; the host's own keys (VT switching, emergency exit); touch and tablet as the mouse (interim) |
| Session | `session/` | libseat (logind or seatd) |
| Hot-plug | `hotplug.rs` | udev monitor; primary GPU (`boot_vga`) |
| Helper thread | `worker.rs` | forced probes and mode sets off the Stage thread |
| Config | `config.rs` | `LINCE_DRM_*` |
| TTY check | `bin/drm-check.rs`, `scripts/try-on-a-tty.sh` | the host without the Stage, on the real displays |

**Tested:** the unit tests (`cargo test -p lince-host-drm`, list below) run every rule against a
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
- VT pause and resume, and a target acquired before a pause;
- unplug, plug into a free slot, and a plug with no slot;
- Ctrl+Alt+F switching;
- cursor-only commits before the vblank, and the cursor moving between outputs;
- the Stage taking the cursor over;
- outputs turned off, configured modes and positions, VRR;
- the plane step: direct scan-out, refusal rules, overlays, paint order, release, destroyed
  buffers, pause;
- the input mapping (keys, motion, buttons, scroll frames, gestures, touch and tablet), the
  layout, the configuration, the keymap.

**Measured:** nothing on the displays yet. That needs the owner on a TTY (`TRY-ON-A-TTY.md`):
nothing here may take DRM master while the desktop runs. The read-only probe ran (H-22,
`DECISIONS.md` "Probe of the reference machine").

**Not wired yet:** `lince-next --host drm`. The Program workstream calls `lince_host_drm::open`
(below).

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

`DrmHost` implements `Host`: `outputs`, `sources` (one epoll fd), `target_formats`, `acquire`,
`render_done` (sync file to `IN_FENCE_FD`), `present`, `frame_completed`, `poll`, `take_keymap`,
`describe`, `stats`. Beyond the trait, until the trait has them:
- `switch_vt(vt)`, `pointer()`, `presentable(o)`, `last_vblank(o)`, `snapshot()`;
- `acquired_pixels(o)`: CPU frames;
- the plane step: `plan_planes(o, &[PlaneCandidate])` returns a `PlanePlan`. Then
  `present_direct(o, serial, cursor)` when the plan is direct (nothing composed), else the
  normal `present`, which carries the planned overlays. `take_released(o)` returns the program
  buffers no plane shows any more; `forget_buffer(buffer)` is for a destroyed buffer.

Crates it talks to:
- `lince-stage`: the Host trait and `PointerCtl` / `AxisFrame` / `PadGesture` (Stage · shell);
  `gpu::scanout` and `Gpu::new_on_node` (Stage · render).
- `lince-next` (Program) wires it.
- The Compositor's buffers reach the plane step only through the Stage.

## Open questions and known issues

1. **The Host trait lacks what C10 and C12.4 need.** Proposals P-1 … P-11 (`DECISIONS.md`):
   presentable, output changed, session active, touch, tablet, Stage-driven cursor-only commits
   and cursor images, VT switch, LEDs, vblank time, lid, and the plane step. Each interim is
   recorded (H-05, H-08, H-11, H-12, H-15, H-19).
2. **Outputs are fixed when the Stage is built** (H-05). An output that cannot present makes
   today's Stage retry once per period while it has damage. P-1 fixes it.
3. **Pointer constraints:** the host's cursor follows the host's point while a program holds a
   lock (H-12), until the Stage drives the cursor (P-6).
4. **On hardware, unverified:** CCS scan-out from Vulkan-made images; EBUSY behaviour beside the
   helper thread's mode sets; the 0.75 ms cursor lead; hot-plug through udev. The TTY check
   covers all but CCS, which needs `lince-next --host drm`.
5. **The plane step's Stage side does not exist yet.** It needs: choosing candidates (opaque,
   axis-aligned, nothing composed above), skipping composition for a direct frame, leaving
   overlay surfaces out of the draw list and out of the damage, and giving buffers back from
   `take_released` (P-11).

## Interims, and the P-item that removes each

The coordinator routed P-1 … P-10 to Stage · shell (P-1 and P-6 first) and P-11 to Stage ·
render (after H2). When one lands in `lince_stage::host`, do what its row says in this crate and
delete the interim's text from `DECISIONS.md`.

| P-item | What falls away here | Where |
| --- | --- | --- |
| **P-1** `HostEvent::Presentable` | H-05's workaround. An output that cannot present only refuses targets (`acquire` → `None`), which on today's Stage means a deferred compose per period while it has damage. Send `Presentable { false }` when a slot goes `Paused`, `Off` or `Modesetting`, and `{ true }` when it is `Active` again; keep `acquire`'s `None` as a guard only | `host/mod.rs`: `pause`, `reconcile`, `modeset_done`, `start` |
| **P-2** `HostEvent::OutputChanged` | H-15: `Resized` sent as "redraw everything" after a mode set, and a hot-plugged mode whose period the clock never hears. Send `OutputChanged` whenever `rebuild_descs` changes a description; keep `Resized` only for a real size change | `host/mod.rs`: `modeset_done`, `rebuild_descs` |
| **P-3** `HostEvent::Session` | Nothing falls away: the host's `KeyboardLeft` and button releases on a pause stay. Send `Session { active }` in `pause` and `resume` so the Stage cancels grabs and drags | `host/mod.rs`: `pause`, `resume` |
| **P-4** `HostEvent::Touch`, `TouchFrame` | H-11 for touch: `touch_as_pointer` and its emulation. Emit `Touch { output, id, phase, pos }` and `TouchFrame`, mapping `norm` onto the absolute output | `input/mod.rs`: the `Touch*` arms; `config.rs` |
| **P-5** tablet event | H-11 for tablets: `tablet_as_pointer` and its emulation | `input/mod.rs`: the `Tablet*` arms; `config.rs` |
| **P-6** `present_cursor`, `CursorUpdate::Hide` / `Image` | H-08's host-driven cursor: `update_cursors`, `schedule_cursor`, `commit_cursor`, `cursor_due`, the 0.75 ms lead, `stage_cursor`. H-12's divergence under pointer locks. The built-in arrow (images come with `Image`, painted into the idle cursor buffer and swapped in). `present_cursor` becomes a cursor-only commit reporting `Flip` for its serial, like a frame | `host/mod.rs` cursor path; `cursor.rs` |
| **P-7** `switch_session` | Nothing falls away: Ctrl+Alt+F stays as the safety net (H-10). Implement it as `self.session.switch_vt(vt)` | `Host` impl |
| **P-8** `set_leds` | H-19's undriven LEDs. `InputSource` gains `set_leds`, which calls libinput's `led_update` on every keyboard | `Host` impl; `input/libinput.rs` |
| **P-9** `vblank_time` | H-16's host-only re-phase becomes the Stage's too. Implement it as `dev.vblank_time(crtc_index)` | `Host` impl |
| **P-10** `HostEvent::Lid` | The switch counted and dropped. Emit `Lid { closed }` | `input/mod.rs`: the `Switch` arm |
| **P-11** the plane step in the trait | The inherent `plan_planes`, `present_direct` and `take_released` become the trait's. `take_released` gives way to `HostEvent::BufferReleased`, emitted in `planes_flipped` | `host/planes.rs` |

## Next steps, in order

1. The owner runs `TRY-ON-A-TTY.md`. Read the log: flip intervals, missed vblanks, stats. Fix
   what it shows.
2. The Program wires `lince-next --host drm` through `lince_host_drm::open`. Then the owner runs
   it the same way: the whole interface on KMS, with GPU scan-out images.
3. As each P-item lands, do its row in the table above.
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
