# host-drm — decisions

The display-plane host of package B5 (`05s-work-items.md`), the Seat workstream
(`07-workstreams.md`). The authority is the clean-room design: `04-tuned-architecture.md` §2,
`04c` C4 step 11, C7, C10, C12.4; `02a` §1.1–1.2; `05c`; `05m` §6, §8. Each entry is a gap the
design leaves (gap), a reading of it (reading), a departure from it (deviation), or something
that holds only until another workstream's piece exists (interim). Numbered `H-`.

## Structure

- **H-01 — Every rule is logic over data, behind five seams** (reading). The design wants the
  host's behaviour tested; hardware cannot be touched while the owner's desktop runs. So the KMS
  resources are plain data (`kms::model`), commits are data (`kms::commit::AtomicRequest`), and
  the host talks to five traits: `KmsDevice`, `Session`, `InputSource`, `HotplugSource`,
  `ScanoutAllocator`. The real implementations are thin (`kms/real.rs`, `session/libseat.rs`,
  `input/libinput.rs`, `hotplug.rs`, `scanout.rs`); tests drive the host with a recording device,
  a scripted session, input and hot-plug, and an allocator of fake buffers (`src/testing.rs`).

- **H-02 — KMS through `drm-ffi`, not Smithay's DRM backend** (choice the brief leaves open).
  Smithay's `DrmDevice` / `DrmSurface` is built around calloop sources and its own renderer and
  allocator types. It keeps a surface state machine of its own, with its own test commits, and
  it builds the atomic request where nothing outside can see it. The Stage needs other things:
  plain fds in its own epoll set, each output's clock taken straight from page-flip events, and
  every property of every commit visible to tests. `drm-ffi` 0.9.1, the crate Smithay's DRM
  backend uses, already in `Cargo.lock`, gives safe raw ioctls. The request is our own data
  (H-01). The DRM event records are parsed by a pure function that yields CRTC, sequence and the
  vblank's `CLOCK_MONOTONIC` time. Neither the `drm` crate's typed layer nor Smithay is used.

- **H-03 — The session through `libseat` directly** (choice). Smithay's `LibSeatSession` is a
  calloop source. libseat itself is four calls: open a device, close it, switch session, and
  acknowledge a pause. Its listener runs inside `libseat_dispatch` and only queues the event; the
  host stops using the devices first and acknowledges after (libseat asks for this order). The
  device fds are the caller's (libseat never closes them); the one `unsafe` block takes them.

- **H-04 — Input through `input` (libinput) directly, as plain data** (choice). Every libinput
  event becomes a `RawInput`, a plain enum of what the seat's rules need. The rules
  (`input::SeatInput`) are tested on `RawInput` sequences. Devices get the configured
  acceleration, natural scrolling, tapping, left-handed mode, disable-while-typing and middle
  emulation as they appear.

## Outputs

- **H-05 — The Stage's outputs are fixed when it is built: slots, announced as presentable or
  not** (reading; P-1 landed in 7de205f0). `Stage::new` reads `Host::outputs()` once. The
  outputs are the connectors connected at start: built-in panels first, then by connector id, at
  most `MAX_OUTPUTS`.

  A connector plugged in later takes the slot of one that was unplugged. A connector that finds
  no free slot waits for the next start, with a log line and a counter.

  The host sends `Presentable { false }` when a slot stops presenting (pause, unplug, mode set)
  and `Presentable { true }` when its mode set is done. The Stage then keeps the clock disarmed
  while the output is away and redraws all of it when it is back. `acquire` returning `None` for
  such an output stays only as a guard.

- **H-06 — Mode sets and forced probes on a helper thread; never on the Stage thread**
  (reading of `05m` §6 and `02a` §1.2). The `drm-display` thread runs blocking commits with
  `ALLOW_MODESET` and forced connector probes, which read EDID. Each result comes back through a
  channel and an eventfd in the host's epoll set. The Stage thread makes only non-blocking flips
  and reads events. Outputs in a mode set are not presentable meanwhile.

  At start-up the first mode set is blocking on the calling thread, before the Stage runs. On a
  return from another virtual terminal, every output gets a full-state commit with
  `ALLOW_MODESET`: the kernel keeps the other master's state, and re-applying ours turns into a
  fast set when nothing really changed. A mode set shows the buffer that was on screen, so the
  old picture is back at once and the Stage's full redraw follows.

- **H-07 — Scan-out modifiers: the allocator's ∩ the primary plane's `IN_FORMATS`, in tiers**
  (gap). The design does not say how a modifier is picked. Tiers are tried in order:
  1. every shared modifier, compressed (several memory planes) first;
  2. single-plane modifiers only;
  3. linear.

  Each tier gets a test commit (`TEST_ONLY | ALLOW_MODESET`) of the whole configuration, so
  limits that only appear with several pipes are caught. Within a tier the GPU driver picks
  (`VkImageDrmFormatModifierListCreateInfoEXT`). Rings are made by Stage · render's
  `create_scanout_image` (`GpuScanout`), or in dumb buffers for the TTY check (`DumbScanout`).

- **H-08 — The cursor plane: the Stage drives it; the host's own pointer fills in until it does**
  (C7 points 2 and 6, C4 step 7; P-6's host side landed with 7de205f0).
  - **Images.** Each output with a cursor plane has two linear ARGB8888 images, starting with
    the built-in arrow at the device's smallest fitting size. `CursorUpdate::Image` is written
    into the image the plane does not show, and the next commit swaps it in; its hot spot sits
    on (`x`, `y`). An image larger than the plane gets larger buffers (64, 128 or 256 px); the old
    ones are freed once the commit that replaced them has gone in.
  - **Updates, per output.** `Move` places the current image; `Hide` takes it off. Frames carry
    an update for their own output only: the Stage hides the cursor on the others itself.
  - **`present_cursor`** is a cursor-only commit. Its flip is reported as `Flip` for its serial,
    like a frame's. A busy CRTC refuses it (`false`), and the change rides the next commit.
  - **Interim.** Until the Stage sends its first update, the host's own pointer moves the plane:
    a cursor-only commit 0.75 ms before the vblank on an output with nothing else in the kernel,
    after any latch of the Stage for that vblank. From the first update on, the host commits no
    cursor of its own. The Stage's side (arming `present_cursor` from its clock, and passing the
    update with each frame) is Stage · render's; until it lands, the interim is what moves the
    pointer on the TTY.

- **H-09 — A frame is one non-blocking commit; the host never waits** (C4 step 11). The commit
  carries:
  - `FB_ID`;
  - `IN_FENCE_FD`: the sync file from `Host::render_done`, duplicated until `present`. No
    `render_done` means the frame had completed when it was submitted, so it goes out without a
    fence;
  - `FB_DAMAGE_CLIPS`: from the region `present` gets, the age-accumulated one, which is a valid
    superset of what changed since the last flip;
  - the cursor plane, when it moved.

  One commit per CRTC is in the kernel at a time. If the CRTC is busy (`EBUSY`), the frame waits
  for that commit's flip, or is retried after 1 ms when nothing of ours is pending (another
  client's mode set). Any other error discards the frame (`Discarded` + `TargetReady`). Events
  produced inside `present` are queued and reported at the next `poll`, through an eventfd that
  wakes the Stage.

- **H-10 — The host keeps three keys** (reading of C12.2 "`ParkSession` … virtual-terminal
  switching … is never suppressed"). A session on the displays has no way out without them, and
  they must work whatever the Stage's bindings are:
  - Ctrl+Alt+F1…F12 switch virtual terminals through libseat;
  - Ctrl+Alt+Backspace sends `HostEvent::Close`.

  They are recognised by evdev codes, independent of the keymap. The F key's press and release
  never reach the Stage; Ctrl and Alt do. Both can be turned off (`LINCE_DRM_VT_KEYS`,
  `LINCE_DRM_EMERGENCY_EXIT`). This is the hardware half of the `ParkSession` scope. The Stage's
  own binding uses `Host::switch_session`, which goes to the same libseat call (P-7).

- **H-11 — Touch points and tablet tools are pointer sources of their own** (R15; P-4 and P-5
  landed with 7de205f0, replacing the interim in which they acted as the mouse).
  - Touch points go to the Stage as `Touch` (down, motion, up, cancel) and `TouchFrame`.
  - Tablet tools go as `Tablet`, with proximity, tip, pressure, tilt and rotation.
  - Both map onto the absolute output: the built-in panel, or `LINCE_DRM_TOUCH_OUTPUT`.
  - A touch keeps the output it went down on, and its last point is what its release reports.
  - A cancel forgets every point, which is libinput's meaning.
  - Stylus buttons have no route in the Stage yet and are counted. The lid goes as `Lid`
    (P-10); the tablet-mode switch is counted.

- **H-12 — Relative motion goes to the Stage with its deltas** (reading). `PointerCtl::Relative
  { delta, unaccel }` carries the point the motion would reach, so programs get deltas
  (`wp_relative_pointer`) and the Stage applies locks and confinement. The host integrates the
  pointer in a plane of logical px where each output is a rectangle (`input::layout`). By
  default outputs sit side by side in slot order; `pos=` sets them. The pointer slides along
  edges and crosses only where outputs touch.

  While a program holds a lock, the host's own cursor (H-08's interim) would follow the host's
  point. That ends with the Stage's first cursor update: the Stage holds its pointer under locks
  and confinement and moves the plane itself.

- **H-13 — Two scan-out buffers per output by default** (reading). The Stage's clock never has
  two frames in flight on one output. When a frame flips, the previous one is free before the
  next latch. Two buffers give the smallest buffer age (2) and so the smallest redraw.
  `LINCE_DRM_RING=3` is the other choice.

- **H-14 — Buffer age counts frames composed into the output** (reading, as the nested host
  does). A frame that was refused still counts: its buffer holds that frame. A mode set or a
  resume voids every buffer (age 0).

- **H-15 — `OutputChanged` and `Presentable` instead of `Resized`** (P-2 landed with
  7de205f0). After a mode set, an output whose description changed (name, size, period, scale,
  VRR) gets `OutputChanged` first. Then every output of that mode set gets `Presentable { true }`,
  so the Stage takes the new mode, phase and size before it re-arms, and redraws everything. The
  phase is not part of the comparison: the Stage re-phases from flips and `vblank_time`.
  `Resized` is no longer sent.

- **H-16 — Periods from the timings, phase from the flips** (reading of `02a` §1.1). The period
  is computed from clock, htotal, vtotal, interlace, double scan and vscan, not from the rounded
  `vrefresh`: at 59.94 Hz the rounded rate drifts by half a frame in about eight seconds of
  idle. The phase comes from the start-up mode set's flip. For its own cursor scheduling, the
  host reads the phase back from the kernel (`WAIT_VBLANK` relative 0, no wait) after a second
  without a flip (`02a` A14). Proposal P-9 gives the Stage the same.

- **H-17 — A mode set takes the output over completely** (gap; C10 "re-apply … gamma and colour
  properties"). It routes the connector, sets the mode and `ACTIVE`, and resets what another
  master may have left: `link-status` back to Good, colour management cleared (`GAMMA_LUT`,
  `DEGAMMA_LUT`, `CTM` = 0), and on the primary plane rotation 0, alpha opaque, blend
  premultiplied, no damage clips.

  With the full state (start, resume), it also turns off what is not ours: planes left on our
  CRTCs, other active CRTCs, and the connectors routed to them. A connector turned off by
  configuration is unrouted and its CRTC stopped.

- **H-18 — VRR is on wherever the output supports it, unless turned off** (reading of B5 and
  of the owner's priority of 24 November, "with variable refresh"). It needs the connector's
  `vrr_capable` and the CRTC's `VRR_ENABLED`; `vrr=0` turns it off per output. Under VRR the
  output's description says `shows_at_once_when_idle`: the Stage's clock then composes the
  first frame after idle at once, which is the design's VRR branch of `on_damage` in the clock's
  current form. Neither connector of the reference machine is capable.

- **H-23 — The plane step is built on the host's side now** (brought forward from "deferred",
  C7, for the owner's priority: a frame that needs no composition costs no GPU time). The Stage
  offers opaque, axis-aligned program buffers with nothing composed above them, in paint order.
  The host decides:
  - **Direct scan-out:** the bottom candidate covers the output 1:1 and the primary plane
    accepts its format and modifier. The frame composes nothing, and `present_direct` commits
    the program's buffer.
  - **Overlay planes:** the rest go onto the CRTC's overlay planes in zpos order, where formats
    match. Composed frames carry them; planes no longer planned are turned off.

  Each plan's shape (formats, modifiers, sizes, planes) is checked with a `TEST_ONLY` commit
  without `ALLOW_MODESET` and cached, so a shape that needs a mode set falls back to
  composition. When the kernel refuses, the overlays drop from the top. A program buffer's
  framebuffer is made once and kept by the Stage's buffer id. A buffer is released when the
  commit that stopped showing it flips. A pause, or a mode set that takes the output over,
  releases everything. No fence is needed: the Stage latches only buffers whose readiness has
  signalled (C7 K2). Ring buffers age through direct frames, so the first composed frame after
  them redraws what changed. The Stage's side is proposal P-11.

- **H-24 — The session's events, in order** (P-3 and P-9 landed).
  - **On a switch away:** `Session { false }` first; then `Presentable { false }` for every
    output that was presenting; `Discarded` for every frame and cursor commit in flight; then
    `KeyboardLeft` and a release for every held button.
  - **On the way back:** `Session { true }`. Each output returns as its mode set finishes, with
    `OutputChanged` when its description changed, then `Presentable { true }`.
  - `Host::vblank_time` reads the CRTC's last vblank without waiting (`WAIT_VBLANK` relative 0),
    only while the output presents. An idle clock re-phases with it before it arms.

- **H-25 — An opaque buffer is shown with its alpha ignored** (Seat's queued item from
  `08-handoff.md`, render's DR-42; 27 November). Most Vulkan and EGL programs draw into ARGB
  buffers and declare an opaque region; their alpha channel may hold anything there. A plane
  blends with its buffer's alpha by default (`pixel blend mode` "Pre-multiplied", or nothing,
  which means the same), so until now only XRGB and XBGR buffers could skip composition. Now:
  - every plane the plane step fills is told its mode: "None" for an opaque candidate, so the
    hardware ignores the alpha as the opaque region says; "Pre-multiplied" for a translucent one,
    which is right for Wayland's pre-multiplied buffers since everything below it is in the
    primary plane's composed frame and nothing is composed above it;
  - an opaque candidate with an alpha format (`A` in the fourcc's first or second character)
    goes only onto a plane that has "None"; elsewhere it stays composed. The reference machine's
    primary and overlay planes all have it (`fixtures/reference-laptop.json`);
  - direct scan-out sets the primary plane to "None" with each direct frame. It stays so for the
    ring's frames after: the Stage's frames are opaque, and the ring's default format has no alpha.
    A mode set resets it to "Pre-multiplied" (C10), and the next direct frame sets it again;
  - the mode is in each plan's kernel test, and opacity is in its cached shape.

  Fewer windows composed means less GPU work, which also lowers wear. The Stage still offers only
  XRGB and XBGR candidates (DR-42). Render's side is to offer ARGB and ABGR buffers whose
  opaque region covers what is shown. Tests: `an_opaque_argb_window_rides_an_overlay_with_its_alpha_ignored_and_a_translucent_one_blends`,
  `an_opaque_argb_window_stays_composed_where_no_plane_can_ignore_its_alpha`,
  `a_full_screen_opaque_argb_window_is_scanned_out_with_its_alpha_ignored`.

- **H-26 — The GPU's clock floor is reported, never set, by the host** (`05u` #41, the owner's
  decision of 27 November, as the coordinator redesigned it). A user unit bound to the park
  session's unit sets the floor and puts it back: the park module's
  `programs.lince-park.gpu.efficientFloor`, or the owner's own. The host only reads it for the
  run record. `DrmHost`'s stats carry `gpu_floor` for the card behind its KMS device node
  (`/sys/dev/char/MAJ:MIN`): the driver, the lowest clock, the efficient clock and the highest
  (i915: `gt_min_freq_mhz`, `gt_RP1_freq_mhz`, `gt_max_freq_mhz`; xe: `device/tile0/gt0/freq0/`
  `min_freq`, `rpe_freq`, `max_freq`, the first GT, which renders), whether this user may write
  the lowest (the udev permission), and `active`: lowest ≥ efficient. It is read when the Stage
  makes its report, at the end of a run. `floor.rs` tests it against fake sysfs trees.

- **H-27 — Magnification is the primary plane's source rectangle** (the port of 28 November:
  `crates/host/src/magnification.rs`, `mapping.rs`; the Stage's DS-125; `host/magnify.rs`).
  The product's Park composed the output a second time, enlarged. Here nothing is composed
  differently: the Stage's picture stays whole, the primary plane shows a part of it
  (`SRC_X/Y/W/H`) over the whole mode (`CRTC_*` unchanged), and the display hardware scales.
  No GPU work, no new frame path, the layout and the pointer's coordinates untouched.
  - The part is `1 / factor` of each side around the pointer's hot spot, inside the picture
    (`lince_wire::magnify::source`); it follows the cursor the host is given. The cursor plane
    is not scaled: it is put where its hot spot shows.
  - **A factor is taken only after a test-only commit** of that source rectangle. A driver
    that cannot scale its primary plane that far refuses it, the caller hears why, and nothing
    was committed. A committed frame that the kernel later refuses is handled as any refused
    frame is (discarded, reported).
  - Every commit of an output that was given a factor carries the four properties: a frame,
    the host's cursor commit, the Stage's cursor-only commit. At factor 1 they say "the whole
    picture", so turning magnification off needs no special commit.
  - **No plane step while magnified** (`plan_planes` gets no candidates): a program's buffer
    on a plane of its own would not be enlarged with the rest.
  - **Not done:** touch and tablet points on a magnified display are not mapped back into the
    picture (`magnify::pictured`); the cursor's image is not enlarged; a slot made again (a
    display plugged in again, a new mode) starts unmagnified until asked.
  - **Never run**, and no mock test drives a commit with it (the pure rules have tests).

- **H-28 — A mode asked for while running takes the path of a monitor that changed** (the
  port of 28 November: `crates/host/src/display.rs`; the Stage's DS-126;
  `host/mode_change.rs`). `Host::set_output_mode` replaces the configuration's mode request
  for the output's connector and starts a probe. `reconcile` then finds a live slot whose
  connector wants another mode and does what it always did there: new rings with a modifier
  tier the kernel's test accepts, one blocking mode set on the helper thread,
  `Presentable { false }`, then `OutputChanged` and `Presentable { true }`. No new commit
  code. The mode must be one of the connector's (`select_mode` answering `Configured`).
  - **The host keeps no timer and saves nothing.** The Stage's mode trial is the only caller
    and arms its deadline first; the deadline asks for the mode before through this same
    call. A mode set that fails leaves the slot off; the mode before then brings the
    connector back as a new connector comes (a free slot, a new ring).
  - `Host::output_modes` lists the connector's modes as the newest probe saw them.
  - **Never run**; no mock test drives it.

- **H-29 — A display turned off or on, placed, scaled, synced or turned while running** (the
  port of 28 November: `crates/host/src/display.rs`, `layout/desktop/monitors.rs`; the Stage's
  DS-133; `host/arrange.rs`). `Host::output_state` and `Host::change_output`.
  - **Off and on add no commit code.** The configuration's `enabled` for the connector changes
    and a probe is started. `reconcile` already turned off a connector its configuration
    disables (one commit that detaches it; the slot stays, `Off`, for the Stage's output
    index) and already brought up a connector that appears (rings, one blocking mode set on
    the helper thread). A connector that comes back now takes the slot it had, when that slot
    is off: a display turned on again keeps its output index.
  - **The last display that is on is never turned off**: another connected connector must
    stay enabled by configuration, or the change is refused. The Stage refuses it first.
  - **Scale and place commit nothing.** The slot's value changes, `rebuild_descs` and
    `rebuild_layout` run, and the Stage hears `OutputChanged` (it lays out for the new scale).
    The cursor image keeps the whole-number scale its slot was made with.
  - **Adaptive sync and a half turn are taken only after a test-only commit** without a mode
    set (`VRR_ENABLED` on the CRTC; `rotation` on the primary and cursor planes). A driver
    that needs a mode set for either refuses there, the caller hears why, nothing was
    committed. Once taken, every commit of the output carries them (`Slot::asked`, written by
    `Slot::source_entries` beside magnification's part), so no commit is special.
  - **A half turn** is "rotate-180". The cursor plane is turned too and put at the mirrored
    place (`Asked::cursor`), after magnification's own placing. An output whose cursor plane
    cannot turn refuses the turn. No plane step while turned. Quarter turns are H-30.
  - **The host keeps no timer and saves nothing.** Off, on and the turn are called only by
    the Stage's arrangement trial, which arms its deadline first; scale, place and adaptive
    sync are also given at start from the configuration, as before.
  - **Not done:** a mode set's own commit shows one upright frame before the next frame
    carries the half turn again (the cursor plane's place is carried by that next commit:
    `modeset_done` forgets it on a turned output, H-30); a slot made again (a display plugged
    in or turned on again) starts upright.
  - **Never run**; no mock test drives a commit with it (`Asked::cursor` has a unit test).
- **H-30 — A quarter turn is a picture of the other shape, turned by the primary plane; the
  cursor's image is turned in software; touch and tablet points are turned back** (the port's
  last line, `layout/desktop/monitors.rs`; `host/arrange.rs`, `cursor.rs`, `input/layout.rs`).
  `OutputChange::Rotation(Clockwise90 | Clockwise270)`, asked only by the Stage's arrangement
  trial after its deadline is armed (DS-133).
  - **Why the host and not the Stage.** The other way is a turn drawn by the Stage: every
    pass, scissor and damage rectangle of the renderer turned, behind the GPU gate, never
    validated. Here the Stage draws a portrait picture into portrait buffers exactly as it
    draws any mode of that size, and no GPU-path code changes: the turn is one plane property
    the kernel checks. The price is that it works only where the display plane can turn by
    quarter turns (the kernel's test says so; else the user is told and nothing changes).
  - **Checked before anything changes** (`test_quarter`): for each modifier tier (H-07) one
    buffer of the other shape is made, a test-only commit puts it on the plane over the whole
    mode with the `rotation` value, and the buffer is freed. It is the allocator's ordinary
    call, made once more; nothing rendered into the buffer and nothing was committed.
  - **Shown by the mode-change path** (H-28), so that no commit and no ring handling is new:
    the turn is noted (`Asked::quarter_next`), a probe is started, `reconcile` takes it
    (`Slot::adopt_quarter`) and pushes the slot to the outputs it sets again. `Slot::picture`
    (the mode's size, sides exchanged) is what `make_ring`, the description, the pointer's
    layout, the damage clips and magnification's part now use; `Slot::size` stays the mode's
    (the CRTC rectangle, the cursor's place). `enable_request` adds `Asked::enable_entries`
    (the plane's source is the whole picture; its `rotation`) and hides the cursor plane.
  - **The kernel's rotation is counter-clockwise**, so a picture that shows turned 90°
    clockwise is "rotate-270" (`rotation_name`). A driver that counts the other way would
    show the two quarter turns exchanged and the pointer mirrored: the check on a TTY looks
    for that.
  - **The cursor plane is not turned** (i915's turns by half turns only). `Cursor` keeps the
    image last given (upright) and writes it again turned when the picture's turn changes
    (`Cursor::set_turn`, `write_image`); `Asked::cursor` puts the plane's corner where the
    turned picture shows the image's corner, after magnification's own placing.
  - **A quarter turn and a half turn are each asked from an upright picture.** Going from one
    to the other directly is refused with the reason. So the change that puts a trial back is
    always one this file makes, and a trial never waits on a step that cannot be made.
  - **Never an endless refusal when putting back:** a slot that is off (a mode set that
    failed) answers `Ok` to any turn and starts a probe; it comes back upright, as a slot
    made again does. A turn asked and put back before its probe was reconciled is dropped.
  - **Touch and tablet points** (`input::layout::LayoutOutput::turn`, `upright`): a point of
    an absolute device mapped to a turned output is turned back onto the picture, for half a
    turn too. Not done: such a point on a magnified display (H-27).
  - **Not done:** a quarter turn straight from a half turn; a slot made again starts upright;
    a mode set that fails after the test passed leaves the display dark until the trial's
    deadline (15 s), whose `Rotation` brings it back upright; the buffers of a ring replaced
    by a mode set that never ran stay allocated until the host ends (as for a mode, H-28).
  - **Never run**; unit tests beside the arithmetic only (`Asked::cursor`, `enable_entries`,
    `write_image`, `upright`), written and never run. No mock test drives a commit with it.

## Input and keys

- **H-19 — Keymap and repeat from configuration, else the Stage's defaults; the LEDs follow the
  Stage** (reading; P-8 landed). `LINCE_DRM_XKB_LAYOUT`, `_VARIANT`, `_OPTIONS` and `_MODEL` are
  compiled with xkbcommon into XKB text for `HostEvent::Keymap`; without them the Stage compiles
  its default (`XKB_DEFAULT_*`). `LINCE_DRM_REPEAT` gives `HostEvent::Repeat`. `Host::set_leds`,
  called by the Stage from its xkb lock state, lights every keyboard. A keyboard that appears
  later takes the current state.

- **H-20 — Keys are deduplicated across keyboards; stray releases are dropped** (reading).
  libinput's seat-wide count decides: a press counts when it is the first of its code on the
  seat, a release when it is the last. A release whose press the Stage never got (a key held
  across a session switch) is dropped, so the Stage's xkb state stays balanced. On a pause the
  host sends `KeyboardLeft` and a release for every held button.

## The probe, and facts about this machine

- **H-21 — The read-only probe** (B5). `drm-probe` opens a card node and gives back at once
  any master the kernel made it implicitly (`DROP_MASTER`, a no-op while another master exists).
  It sets per-file capabilities (universal planes, atomic) and reads connectors with
  `count_modes = 1`, so the kernel never re-probes a connector for it. It reads CRTCs, encoders,
  planes, properties and `IN_FORMATS`. It never commits, sets a mode or opens an input device.
  Fixtures written from it zero the EDID blob id.

- **H-22 — Facts about the environment** (read, not design). Observed on 24 November:
  - The live desktop is Niri 26.04 on tty7, started by SDDM (logind session 12, seat0, type
    wayland). Lince's Park session is available as the "Lince (Park)" entries
    (`lince-park-session`, also under UWSM).
  - logind is the seat manager; no seatd runs, and libseat uses its logind backend.
  - The KMS device is `/dev/dri/card1` (i915 at PCI 00:02.0; `card0` was the boot
    simple-framebuffer and is gone). The render node is `renderD128`. The user has an ACL on
    `card1` (uaccess).
  - The connectors are eDP-1 (1366×768) and HDMI-A-1 (1920×1080), both connected.
  - Fuller probe facts are below, under "Probe of the reference machine".

## Proposals sent to `main` for Stage · shell (Host-trait additions)

Each is additive: a default method or a new `HostEvent` variant. **P-1 … P-10 landed in
7de205f0** (Stage · shell, DS-20) and this host uses them: H-05, H-08, H-10, H-11, H-15, H-19,
H-24. One deviation of the Stage's: `CursorUpdate::Image` also carries the position, so a change
of shape and a move are one commit, and `CursorUpdate` is no longer `Copy`. P-11 waits for Stage
· render.

- **P-1** `HostEvent::Presentable { output, presentable }`: unplug, power-off and losing the
  displays (C10, R1–R3). The Stage disarms the clock instead of deferring each period (H-05).
- **P-2** `HostEvent::OutputChanged { output }`: the description changed (mode, period, name,
  VRR). The Stage re-reads `outputs()[o]` and updates the clock's period, phase and
  `at_once_when_idle` (H-15).
- **P-3** `HostEvent::Session { active }`: on a switch away, the Stage cancels grabs and drags
  (C10). The host already releases keys and buttons.
- **P-4** `HostEvent::Touch { output, id, phase: TouchPhase, pos, t_dev }` and
  `HostEvent::TouchFrame`, to `Stage::touch` and `touch_frame`, which exist (H-11).
- **P-5** Tablet tools: an event with tool id, proximity, tip, position, pressure, tilt,
  rotation and buttons; the Stage's pen samples (`PenSample`) already exist on the wire.
- **P-6** `fn present_cursor(&mut self, o, target_vblank, cursor: CursorUpdate) -> Option<u64>`,
  the cursor-only commit of C4 step 7 from the Stage's clock, reporting its flip like a frame's.
  Plus `CursorUpdate::Hide` and an image variant for the cursor's shape (H-08, H-12).
- **P-7** `fn switch_session(&mut self, vt: u32)`, for the `ParkSession` binding (H-10).
- **P-8** `fn set_leds(&mut self, caps: bool, num: bool, scroll: bool)`, from the Stage's xkb
  lock state (H-19).
- **P-9** `fn vblank_time(&self, o) -> Option<Ns>`, to re-phase a clock after idle (`02a` A14,
  H-16).
- **P-10** `HostEvent::Lid { closed }`, for the built-in panel's power policy.
- **P-11** The plane step in the trait (H-23): `fn plan_planes(&mut self, o, &[PlaneCandidate])
  -> PlanePlan`, `fn present_direct(&mut self, o, serial, cursor) -> bool`, overlays carried by
  `present`, and `HostEvent::BufferReleased { output, buffer }` in place of `take_released`.
  The Stage's side, in compose's plane step:
  - choose candidates (opaque, axis-aligned, topmost in their rectangle, a latched dmabuf);
  - when the plan is direct, record nothing;
  - leave overlay surfaces out of the draw list and their damage out of the frame;
  - give buffers back to their programs only when released.

## Probe of the reference machine

`drm-probe` on 24 November, without DRM master while Niri ran. A trimmed copy is
`fixtures/reference-laptop.json`, and a test runs the host's start-up on it.

- `/dev/dri/card1`, char 226:1, driver i915.
  - Caps: cursor 256×256, `ADDFB2` modifiers, monotonic timestamps, CRTC in vblank event,
    async page flip, atomic async page flip, PRIME import and export.
- Connectors:
  - **eDP-1** (id 342): 340×190 mm, one mode 1366×768 at 60.059 Hz (clock 76.3 MHz, period
    16,650,275 ns), not VRR-capable, `max bpc` 12. Driven by CRTC 108 through encoder 341.
  - **HDMI-A-1** (id 351): 410×230 mm, 39 modes, preferred 1920×1080 at 60.000 Hz, not
    VRR-capable. Driven by CRTC 185 through encoder 350.
- **Four CRTCs** (108, 185, 262, 339; the last two idle), each with `VRR_ENABLED`, `GAMMA_LUT`,
  `DEGAMMA_LUT`, `CTM`, `OUT_FENCE_PTR` and `SCALING_FILTER`.
- **Per pipe, one primary, six overlays and one cursor plane.**
  - Primary and overlays take `XRGB8888`, `ARGB8888` and `XRGB2101010` with `Y_TILED_GEN12_RC_CCS`,
    `Y_TILED_GEN12_RC_CCS_CC`, `Y_TILED`, `X_TILED` and `LINEAR`.
  - They have `IN_FENCE_FD`, `FB_DAMAGE_CLIPS`, `rotation`, `alpha`, `pixel blend mode`, `zpos`,
    `IN_FORMATS_ASYNC` and `SCALING_FILTER`.
  - The cursor plane takes only `ARGB8888` `LINEAR` (the host's cursor images are exactly that)
    and has `SIZE_HINTS`.
- The run showed Niri's cursor on pipe B (plane 180 on CRTC 185).
