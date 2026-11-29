# Decisions taken while building `lince-compositor`

This crate is the protocol side of the new interface core: other programs' windows, through
Smithay 0.7, driven from the Stage thread. Design: `04c-rendering-core.md` C7 and C12,
`02d-paint-compositing.md` Part 9, `02e-input-spatial.md` Part 10, `02a` Part 1 (the session and
outputs), with the examples `05c` and `05d`. "Design" means those files.

Entries marked **gap** record something the design does not cover; **deviation** something done
differently from what it says; **reading** a choice between possible readings; **interim**
something that stands in until a later round.

## Shape

- **P-01 — A library on the Stage thread: one pollable fd, `dispatch()`, no threads** (reading).
  `Compositor::poll_fd()` is an epoll set holding the display's fd and the listening socket; the
  Stage puts it in its own epoll and calls `dispatch()`, which accepts clients, handles every
  pending request, runs the work that requests left (trees, layer arrangement) and flushes.
  Nothing blocks and no thread is started. `02a` §1.2 puts "Wayland clients → dispatch requests"
  in the Stage loop; the crate is that step.

- **P-02 — Events out, calls in, answered in the same turn** (gap). Requests become a list of
  `Event`s the caller takes after `dispatch()`; the caller answers with calls (configure, focus,
  input, frame done, presentation, release) before `flush()`. Because the Stage handles the
  events right after dispatching, a decision that needs the Stage (a window's first size) costs
  no extra round trip: the configure leaves in the same flush as the request's other replies.

- **P-03 — Plain ids and plain descriptors; no Smithay type crosses** (reading of `05x`).
  `ClientId`, `SurfaceId`, `OutputId`, `BufferId` and `CommitSerial` are `u64` newtypes with
  conversions both ways, so the Stage can key everything by `u64`. Every role (window, popup,
  bar, lock surface, cursor, drag icon) is named by its surface: there is no separate window id.
  Buffer descriptors follow the Stage's import interface exactly as the coordinator relayed it.

- **P-04 — A commit costs the same whatever else runs** (round 3, the owner's park-mode rule:
  "a commit is handled in constant time … no scan over items, no allocation that grows with the
  number of windows"). Nothing on the path of a commit, a frame callback, a presentation or an
  input event looks at other windows, popups or surfaces: window trees come from a per-window
  index (S-11); `surface_under` reads the tree last reported; `set_popup_constraint` touches the
  window's own popups; the per-surface dmabuf feedback is found by object. `dispatch()` reads its
  own epoll set once and then touches only ready sources (no idle `accept`, no client read when
  no client wrote). What remains proportional to the number of programs: wayland-backend's
  `flush_clients` visits every client (a length check each, no system call), and Smithay walks
  every program's `wl_pointer`/`wl_keyboard` per event comparing two integers (V-01). Measured at
  1, 10 and 50 programs (`tests/bench.rs` `bench_scaling`, HANDOFF §7). **Round 4, the ~4 µs of a
  commit among 30 other programs, found** (callgrind on `diag_commit_among_others`, only the
  measured loop's calls; strace: the same system calls per commit with 0 and 30 others, nothing
  is sent to the idle programs): the extra instructions are wayland-backend's — `flush_clients`
  goes from 92 to 1,172 instructions per flush (two flushes per frame: the dispatch's and the
  presentation's), and `dispatch_all_clients`' cleanup retains its list of every client's
  `wl_registry` (+400 per dispatch). That is ~2,400 instructions per frame at 31 clients, and
  each idle client's socket buffers are touched twice a frame, so cache misses add the rest when
  other processes thrash the cache. Both are wayland-backend's (not vendored); the fix, keeping
  a list of clients with queued output and skipping the registry pass when no client died, is
  `main`'s call (a vendored wayland-backend, HANDOFF §6).

## Surfaces and commits

- **S-01 — A commit group is one event** (gap). Smithay applies a synchronised subsurface's
  cached state together with its parent's and calls the commit handler for each surface,
  children first. Those calls are gathered into one `Event::Commit` with the surfaces in that
  order; the Stage applies a group as one update, so a video subsurface and its controls never
  show different moments.

- **S-02 — Readiness stays with the Stage** (reading of `02d` K2 and §9.2). Commits are reported
  at once. For a dmabuf, `DmabufDesc::export_read_fence()` gives the implicit-sync file the Stage
  adds to its epoll; it keeps showing the previous buffer until the fence signals and latches a
  group when all its buffers are ready. Rejected: Smithay's commit blockers in this crate. They
  would hold the client's state and frame callbacks inside the protocol side, out of sight of
  the clock that decides when to latch.

- **S-03 — Buffer holds** (gap). Each commit that attaches a buffer takes one hold; the caller
  gives each back with `release_buffer`. `wl_buffer.release` is sent when the last hold is gone,
  so a buffer attached twice before it was released stays busy until both are given back. Smithay
  never releases a buffer behind the Stage's back: the commit handler takes the attachment out
  of the current state, so Smithay's own release-on-replace does not fire.

- **S-04 — Frame callbacks and feedback belong to commits** (gap). Both are taken out of the
  surface state at each commit and queued under that commit's serial. `presented(surface,
  through, info)` completes the frame callbacks of every commit up to `through`, presents the
  newest feedback up to it and discards older ones; `discarded(surface, through)` discards;
  `frame_done(surface, ms)` sends every waiting callback — for surfaces shown nowhere, at the
  reduced rate the Stage chooses (`02d` D14). "Callbacks at flips" (`02d` §9.2) is therefore the
  Stage's call per visible surface.

- **S-05 — Damage in both spaces, rounded outward** (reading of `02d` §9.2). Client damage in
  either space is converted to the other through buffer scale, buffer transform and viewport
  (transform semantics as Weston's `weston_transformed_coord` and Smithay), clipped, and kept to
  at most 16 rectangles, else full. A new buffer of another size, a changed scale, transform or
  viewport, or first content is full damage.

- **S-06 — Trees are reported when they change** (reading of `02d` §9.1). `TreeChanged` gives a
  root's surfaces in paint order with offsets from the root's origin; the Stage rebuilds the
  window's chunk only then. Popups are separate roots placed relative to their parent's window
  geometry; the Stage appends them after the window ("popups last"). `surface_under(root, p)`
  walks popups then subsurfaces top-down with input regions, for the Stage's hit test.

- **S-08 — Whole windows for the Stage** (gap; fits `lince_stage::surfaces`). Besides the raw
  subsurface trees, `WindowTreeChanged` reports every visible surface of a toplevel, bar or lock
  surface — subsurfaces, then popups (newest on top) with their own subtrees — in paint order,
  with offsets from the root surface's origin and sizes: what `set_window_tree` takes. Offsets are
  from the root *surface*, not its window geometry; a toplevel's commits carry the geometry for a
  caller that places by the frame. `surface_under` walks the same list in reverse.

- **S-09 — The first attach says when to import** (gap). `Buffer::first` is true at the commit
  that attaches a buffer for the first time; the Program imports it then (the Stage refuses a
  duplicate import) and destroys the import at `BufferDestroyed`.

- **S-07 — Subsurface position and stacking follow Smithay** (deviation, inherited). The protocol
  applies `set_position` and `place_above/below` on the parent's commit. Smithay applies the
  position with the child's own state and the stacking at once; this crate reports both at the
  next commit of the tree. Real programs commit child and parent together, so nothing visible
  differs in practice; noted so a test against the letter of the protocol is not a surprise.

- **S-10 — Content-update timing goes to the Stage with the commit** (round 2). `commit-timing-v1`
  and `fifo-v1`, offered only with `Config::content_timing`. A commit's target time
  (`SurfaceCommit::target_time`, CLOCK_MONOTONIC) and FIFO flags (`fifo_barrier`, `fifo_wait`)
  are double-buffered with it, through a synchronised subsurface's cache (the newer time wins,
  barriers accumulate). Nothing is held back here: the Stage latches content no earlier than its
  time, and after the barrier of earlier content is cleared (at its presentation, or at a refresh
  while the surface is not visible), which gives one frame per refresh, in order (S-02).

- **S-11 — Window trees are recomputed only when they change** (round 3, P-04). A commit marks
  its window only when it changes what the tree reports: a buffer appears or goes away, a new
  size, a new window geometry; subsurface trees are re-flattened into a reused buffer and
  reported only when different; popups are filed under their window root when their parent is
  known (`window_popups`), so a window's tree never looks at another's popups. An ordinary frame
  — a new buffer of the same size — produces its `Commit` and nothing else (tested).

- **S-12 — The sampled rectangle reaches the Stage in buffer pixels** (round 3, `wp_viewporter`).
  `SurfaceCommit::buffer_source()` is the part of the buffer the surface shows, `[x, y, w, h]` in
  buffer pixels as the client drew it (before `buffer_transform` is undone), `None` for the whole
  buffer; the Stage samples exactly that, stretched to `size`. A video decoder's 1920 × 1088
  buffer cropped to 1080 rows is the common case. A source outside the buffer is the protocol's
  `out_of_buffer` error (Smithay leaves that check to the compositor).

- **S-13 — Presentation hints travel with the commit** (round 3). `wp_tearing_control_v1` (own
  module) and `wp_content_type_v1` (Smithay) are double-buffered like the rest of the state, so
  `SurfaceCommit::presentation_hint` and `content_type` are the values that became current with
  that content. Nothing is decided here: the physical host may flip asynchronously for an `Async`
  surface while it is scanned out directly, and the Stage may favour planes for video and games.
  A surface that never used either protocol gets no cached state of their kinds.

## Buffers

- **B-01 — `wl_shm` is served here** (gap). Smithay keeps a pool's file descriptor private and the
  Stage's import takes the pool fd. The crate therefore implements `wl_shm` itself (about 200
  lines): a pool is a regular file at least as large as the pool; buffers are checked against
  format, stride and pool size as the protocol asks. The compositor never maps a pool.

- **B-02 — Shared memory is read with `pread`, never mapped** (gap). `ShmDesc::copy_rect` (and
  `copy`, in the Stage's callback shape) reads rows with `pread`: a client that truncates its
  file produces an error, never a SIGBUS, and no signal handler is needed anywhere. One call
  reads every row when the destination stride equals the buffer's. `pool_sealed()` tells the
  Stage when mapping the pool for a zero-copy upload is safe (the file is sealed against
  shrinking). This also removed the only `unsafe` copy from the crate.

- **B-03 — dmabuf formats are exactly the Stage's** (`04c` C7.4). `DmabufConfig` is the main
  device's `dev_t` and `fourcc → modifiers`, supplied by the Stage, given at construction or
  later through `set_dmabuf_feedback` (the device may be known only after the compositor
  exists). Smithay refuses an unadvertised fourcc with a protocol error; this crate refuses an
  unadvertised modifier with `failed`. A real import failure later is the Stage's notice (R4).

- **B-04 — The only `unsafe` is one ioctl** (FFI). `DMA_BUF_IOCTL_EXPORT_SYNC_FILE` through
  `rustix::ioctl`, with its `SAFETY:` comment. A plain fd that is no dmabuf makes it fail
  cleanly (tested).

- **B-05 — Explicit synchronization hands plain points to the Stage** (`main`'s brief, round 2).
  `linux-drm-syncobj-v1` is offered only with `Config::explicit_sync` (the Stage must wait and
  signal). Timelines are not imported here, since the compositor holds no DRM device: a timeline
  is accepted when its descriptor is a DRM syncobj file, and travels as `Arc<OwnedFd>`.
  `SurfaceCommit::sync` carries the acquire point (wait before reading) and the release point
  (signal when the buffer is no longer read, shown or not). The protocol's rules are checked
  before a commit applies: points if and only if a new buffer, a dmabuf buffer, release after
  acquire on one timeline. Delivery takes the points out of the surface's current state, so a
  synchronised subsurface's cached commit replaced before it applies is recognised: its release
  point arrives in `release_unused` with the commit that does apply, and is never lost.
  **Contract (round 3, render's timeline cache):** exactly one `Arc<OwnedFd>` per
  `wp_linux_drm_syncobj_timeline_v1` object, made at import and cloned into every point on it.
  The Stage keys its imported syncobj handle on the Arc's address (its own clone keeps the
  address from being reused) and drops the handle when the strong count falls to 1: the object
  is destroyed and no point on it is pending anywhere. Never re-wrap the descriptor.

- **B-06 — Per-surface feedback for direct scan-out** (`04c` C7.4, round 2). The Stage, which
  chooses planes, gives a surface `set_surface_dmabuf_feedback(surface, tranches)`: the plane's
  formats on the scan-out device, flagged scan-out, preferred before the default tranches, while
  the surface could be scanned out; `None` returns it to the default feedback. A surface that asks
  for feedback later gets what the Stage set.

- **B-07 — Scan-out tranches hold only what the Stage samples** (round 3). A preference
  tranche (B-06, or `DmabufConfig::tranches`) is intersected with the verified formats before it
  is sent: a buffer allocated for a plane must still be composed whenever the plane cannot take
  it (the window is moved, covered, tilted), and the import accepts only verified formats anyway.
  The data comes from the display host through the Stage: the plane's `IN_FORMATS`, the KMS
  device's `dev_t` as `target_device`, `scanout: true`, given per surface while it is a direct
  scan-out candidate (render's plane step).

## Windows, popups, bars

- **W-01 — The Stage sizes every window** (gap: opening rules are Records, `01` §6). A window's
  initial commit produces `ToplevelNeedsConfigure` with title, app id, parent and size limits; the
  caller answers with `configure_toplevel`. A configure requested before the initial commit is
  kept and sent at it. There is no default configure: a window waits for the Stage.

- **W-02 — Unmapping is detected here** (gap). Smithay's xdg code detects a null buffer only
  through its renderer utilities, which this crate does not use. A null buffer on a mapped role
  produces `Unmapped` and resets the initial-configure state, so the next commit starts over.

- **W-03 — Popups are placed here** (reading of `02d` §9.2). The caller keeps one constraint
  rectangle per window, in window-geometry coordinates (the usable rectangle mapped into the
  window while it is axis-aligned; none otherwise), with `set_popup_constraint`. A popup is then
  placed from its positioner — flip, slide, resize — and configured in the turn of its first
  commit. Nested popups translate the constraint down the chain; a bar's popups default to its
  output; reactive popups are placed again when the constraint changes.

- **W-04 — Explicit popup grabs are implemented here** (deviation from Smithay's desktop module).
  Smithay's popup grabs need a focus type convertible from popups and assume Smithay finds the
  surface under the pointer. Here: the newest grabbing popup gets the keyboard; pointer events to
  other programs are withheld; a press outside the program, or a keyboard focus change to
  another program, dismisses the grab's popups newest first. A grab must answer a recent press or
  key delivered to that program, else the popup is dismissed at once.

- **W-05 — Decorations by policy** (reading). `DecorationPolicy::ClientSide` (default),
  `ServerSide` or `FollowClient`, overridable per window in `ToplevelConfigure`. The design names
  client-side decorations; Lince draws shadows, not title bars, so client-side is the default.

- **W-06 — Requests that must answer input are checked** (`02e` §10.2). Move, resize and window
  menu need the serial of the current pointer or touch implicit grab; popup grabs also accept a
  recent key serial delivered to the same program (a ring of the last 32 input serials).

- **W-07 — Layer arrangement** (gap: the design says only that a bar "reserves its edge").
  Per output: surfaces with an exclusive zone first, by layer from overlay down and by creation,
  each placed in the area still usable and shrinking it on its edge; zone-0 surfaces in what is
  left; zone −1 in the whole output. A zone counts only while the surface is mapped and anchored
  to one edge or to one edge and both neighbours. The result is `LayerPlaced` per surface and
  `UsableAreaChanged` per output (`05m` §3: a 32-px bar on 1920 × 1080 leaves 1920 × 1048).

- **W-08 — Bars without an output go to the active output** (gap). `set_active_output` names it;
  with no output a bar is closed; removing an output closes its bars.

- **W-09 — Responsiveness: the compositor pings, the Stage keeps time** (gap). `ping(window)`
  sends `xdg_wm_base.ping` to the window's program (one pending at a time); `check_pings(timeout)`
  reports programs that have not answered as `ClientUnresponsive`, once; a late answer gives
  `ClientResponsive`. No timer lives here: the Stage pings, say, every second while a program has
  input, shows "not responding" and offers `kill_client`. X11 programs (round 4): `ping` sends
  `_NET_WM_PING` to a window that lists it in `WM_PROTOCOLS` (V-01 item 4); they all share
  Xwayland's client, so they are reported by window (`WindowUnresponsive`, `WindowResponsive`)
  and ended by the pid of their `_NET_WM_PID` (`x11_pid`), not by `kill_client`.
  **Amended in round 5:** the caller still decides whom to ping (the glue pings a window when it
  gets a click, a key, a scroll or the keyboard, at most once a second). The deadline, though,
  is now the compositor's, through `set_ping_timeout`: each ping arms a one-shot timerfd in the
  pollable set for the earliest unanswered ping, and the `dispatch` it wakes reports what
  `check_pings` would. Before, a program that hung after the user's last click was reported
  only at the next turn something else woke. The timer is armed only while a ping is out; it is
  checked after the clients' requests, so an answer that arrives with the deadline counts. A
  client that disconnects drops its pending ping (it was reported as a hang before).
  `end_program(window)` ends a program the user closes while it does not answer. A Wayland
  program gets SIGKILL to the pid its connection carries (SO_PEERCRED), then its connection is
  closed. An X11 program gets SIGKILL to the pid the X server knows for the window (XRes, one
  round trip to Xwayland, on the user's request only), not `_NET_WM_PID`, which a program sets
  itself. The compositor's own process and Xwayland's are never killed. The glue maps a close
  of a not-responding window to it (G-05).

- **W-10 — A program's own move and resize: the caller takes the pointer** (round 7; gap).
  `xdg_toplevel.move` and `.resize` (and X11's `_NET_WM_MOVERESIZE`) were reported
  (`MoveRequested`, `ResizeRequested`) and nothing could act on them: Smithay's implicit grab of
  the press kept the pointer on the program, and the release of a gesture the caller ran itself
  never reached Smithay, so its record kept the button pressed and the next click's grab never
  ended. `Compositor::pointer_taken(time)` is what a caller that starts its own move or resize
  calls: the press's grab ends, the program hears `leave` (a surface holding the active lock keeps
  the pointer, I-11, and then nothing else happens), and the buttons the caller reported pressed
  are released on the seat's record with no program focused — no program hears a release, as
  under wlroots and Mutter. The compositor keeps the pressed buttons itself (`pointer_buttons`):
  Smithay's handle does not give them. Maximise, minimise and a parent were already reported;
  the glue now carries them (below). Not run: checked by `cargo check` only.

## Input

- **I-01 — Coordinates are surface-local; the Stage keeps the implicit grab** (reading of `02e`
  §10.2 and C12). Each call names its target surface and a position in it; Smithay's pointer is
  given the target with origin (0, 0). Smithay's click grab pins the pressed surface, which
  agrees with the Stage's `Grab::Implicit` as long as the Stage keeps addressing it.

- **I-02 — xkb state lives here; every key goes through it** (`02e` N3). `key()` updates the
  keymap state and returns keysym, text and modifiers; `forward_key()` delivers it (through the
  input method's grab when there is one). A key the Stage holds behind the barrier (C12.2) is
  delivered later with the modifiers current then; the barrier lasts at most one Content turn.

- **I-03 — The lock is enforced here too** (`02e` N4). While a lock is requested or held, only
  lock surfaces can have the keyboard or the pointer, whatever the caller asks.

- **I-04 — Pointer constraints are activated by the pointer and the keyboard** (gap; amended in
  round 4 for games). A constraint activates when the pointer is over its surface, inside its
  region, and the surface's window has the keyboard (the Stage's `set_keyboard_focus`; Mutter,
  KWin and sway require the same). It ends when the surface loses the pointer, when its window
  loses the keyboard — so a binding that moves the keyboard always frees the pointer, the way out
  of a game that holds it — when its program destroys it (a game opening its menu), or when its
  surface goes away. Smithay says nothing when a program destroys a constraint object, so the
  active constraints (at most the pointer's surface) are looked at after every dispatch; a
  confinement whose region changes is reported again. `PointerConstraintChanged` tells the Stage
  to hold the cursor (lock) or clamp it in surface-local space (confine, `02e` §10.6),
  `PointerConstraintRemoved` that the constraint is gone. A pointer motion looks for a constraint
  to activate only on surfaces a program made one for (one set lookup otherwise, cheaper than
  before). Relative motion goes to the surface with the pointer, and nowhere during a drag.
  **Amended in round 5 (I-11):** an active *lock* no longer ends when the surface loses the
  pointer by the caller's routing. A locked pointer does not move, so a motion routed elsewhere
  is ignored. It ends through its window's keyboard, its program, its surface's content (a
  window that unmaps), a session lock or a drag. **Amended in round 6:** a confinement holds the
  pointer the same way (I-11): it no longer ends when the caller routes the pointer elsewhere.

- **I-05 — Shortcut inhibitors are granted and reported** (`01b` R11). The Stage applies an
  inhibitor only while its window has the keyboard, and never to the session scope.

- **I-06 — Activation tokens carry a validity** (gap). A token is valid when made with the serial
  of an input event delivered to the requesting program while it had the keyboard, and used
  within 10 s; tokens the caller makes for programs it launches are always valid. The Stage
  decides what an activation does.

- **I-07 — Text input, input method and virtual keyboard are served here** (gap; deviation from
  Smithay). Smithay routes every input-method request to a program's text-input object and keeps
  the input-method object private, so a native field could neither activate the input method nor
  receive its text. This crate serves `zwp_text_input_v3`, `zwp_input_method_v2` (with its popup
  and keyboard grab) and `zwp_virtual_keyboard_v1` itself. The input method serves one target at
  a time: a program's enabled text input (relayed, `done` carrying the program's commit count) or
  the native field the Stage reports with `set_native_text_field` (updates as `NativeIme`, one
  per input-method commit, preedit, deletion and commit together). A commit whose serial does not
  match the `done` events sent is dropped. A secret field sends no surrounding text (R10).

- **I-08 — The grab takes the keys of an active field only** (reading). `forward_key` sends a key
  to the input method's grab while a text field is active and the grab exists, else to the
  focused program; for a native field the Stage asks `ime_grabs_keys()` to know whether a key
  goes to the input method or straight to Content. Keys the input method passes back through its
  virtual keyboard go to the focused program (with the seat's keymap and modifiers, which is what
  input methods echo) or, while a native field is active, become `NativeImeKey`, interpreted with
  the virtual keyboard's own keymap and state.

- **I-09 — With the Stage's masks, the Stage's xkb state is the only one** (`main`'s ruling, round
  2). `set_keymap_string` takes the keymap as text (the parent compositor's when nested, the
  configured one on the displays); `forward_key_masks(code, pressed, time, [depressed, latched,
  locked, layout])` delivers a key with the masks after it, and `set_modifier_masks` gives them at
  focus. From the first masks on, every `wl_keyboard.modifiers` (after a key, at keyboard enter,
  after a keymap change) carries exactly those masks, layout group and latched modifiers included:
  the keyboard focus type substitutes them, since Smithay rebuilds modifiers from booleans and
  would lose both. A private copy of the keymap turns masks into the booleans Smithay keeps. The
  `key()` path of I-02 stays for callers without masks (tests, the demo).

- **I-10 — Tablet tools are pointers of their own** (`04c` C12, R13). Through Smithay's
  `zwp_tablet_manager_v2`: the Stage announces tablets and tools (`add_tablet`,
  `add_tablet_tool`) and routes each tool like the pointer, with a surface-local target, the axes
  that changed (pressure, distance, tilt, rotation, slider, wheel), tip and buttons; proximity in
  and out follow from the target. A program's cursor for one tool arrives as
  `TabletToolCursorChanged`. While locked, tools reach only lock surfaces. Pads are not offered yet.

- **I-11 — A locked pointer hears no motion, and a click is no motion** (round 5; gap: the
  caller routes and the protocol forbids). `zwp_locked_pointer_v1` sends no `wl_pointer.motion`
  while the lock is active, but the caller cannot always hold back motion in time. It sends a
  motion before every button and scroll frame, to put the pointer on the surface the press is
  routed to. Within one batch of input, it also routes motion after the motion that activated
  a lock (on entering the surface, or when the keyboard arrives with a click), before it hears
  of the lock at the batch's end. So `pointer_motion` enforces it: while a surface holds the
  active lock, nothing the caller routes moves the pointer. No motion is sent, and the pointer's
  point stays where the lock took it. A motion to another surface or to none does not take the
  pointer off the locked surface either, though the caller decides targets otherwise (I-01).
  The nested check found why: with the lock activated by the click that gives the keyboard, the
  Stage, not knowing of it yet, moved its own pointer onto native content pinned over the window
  within the same batch and sent `Leave`, which ended the lock at once (round 5's first mid-batch
  run). A native locked pointer never moves. The lock ends through the keyboard (I-04), its
  program, its surface losing content, a session lock or a drag. The check costs one lookup in
  an almost always empty map. The motion that activates the lock is still sent, before
  `locked`. The Stage's half, routing presses and the wheel under a lock to the locked window as
  DS-45 does for a confinement, was asked of shell through `main`.
  Second, `pointer_to`, the call that puts the pointer where a button or scroll frame is routed,
  sends nothing when the pointer is already on that surface at a point the program reads as the
  same (`wl_fixed`, 1/256 px, truncated as wayland-scanner converts). It still lets a waiting
  constraint activate. A native compositor sends no motion for a click. Programs that hide their
  controls on motion (video players) or that read every motion as the user's hand saw one per
  click and per scroll step. A motion the caller routes (`pointer_motion`) is always sent, moved
  or not: before round 6, a program that made its `wl_pointer` while its surface already had the
  pointer heard nothing else (Smithay sent no `enter` to a new pointer object; wlroots does — now
  V-01 item 5).
  **Amended in round 6: a confinement activated within a batch.** Motion later in that batch was
  routed before the caller could clamp it (the Stage clamps from its next turn, DS-45), so it
  could fall outside the region, and a leave over native content covering the window ended the
  confinement at once. Now a confined pointer is held as a locked one is. While a surface holds
  the active confinement, a motion routed to it lands on the region's nearest point, by the
  Stage's own rule: the region's rectangles cut to the surface (the whole surface without a
  region), as the glue gives them to the Stage (G-01), each clamped half a unit inside its far
  edges, the nearest kept (`lince_stage::input::programs::confine`). A point the Stage clamped
  already is left where it is. A clamped point where the pointer is already sends nothing (a
  hand pushing against the edge moves nothing, as under wlroots, which sends no motion that
  leaves the point unchanged). A motion routed to another surface, or a leave, is dropped, as
  sway and Smithay's compositors drop a motion off the confining surface. The confinement ends
  as a lock does. The rectangles are kept while the region and the surface's size stay the
  same, so a motion costs one lookup and the clamp. Tests:
  `a_confinement_activated_within_a_batch_keeps_the_rest_of_its_motion_inside` (fails without
  the clamp: the batch's leave ended the confinement), the clamp's own cases against the
  Stage's. The nested check gains `--confine-mid-batch` (`scripts/lock-check-all.sh`).

## Selections and the session

- **X-01 — Selections are never read by the compositor** (`02e` §10.2). Data travels through
  pipes the caller's workers own; the compositor's own selection uses Smithay's server-side
  selection and reports requests with the fd to write.

- **X-02 — The clipboard and drag-and-drop are served here** (`05d` §11, `02e` §10.2; replaces
  round 1's interim use of Smithay). `wl_data_device_manager` v3 is this crate's (`datadevice`):
  Smithay installs its own grab at `start_drag`, which cancels any drop without a program
  target, and replacing that grab sends `cancelled`. The primary selection stays Smithay's.
  Only the program with the keyboard sets the clipboard; offers follow the keyboard; an offer made
  for an older clipboard reads nothing; the Stage reads a program's or an X11 program's clipboard.
  While a drag runs, the pointer (or the touch point that began it) drives the drag and programs
  see no pointer: the Stage's target names a program surface (enter, motion, leave, drop;
  `wl_data_source.target` and `action` reach the source) or nothing, which is the canvas.
  `set_canvas_drop` says what the canvas takes (one offered type and an action) and the source
  hears it while over the canvas. A release there gives `DragEnded { target: None, validated:
  true }` and `CanvasDrop { mime_types, mime_type, action }`; the Stage reads with
  `read_canvas_drop` (a pipe, as for the clipboard) and ends with `finish_canvas_drop`, or gives up
  with `cancel_drag`. A canvas that refuses cancels the drag; locking cancels it too.

- **X-03 — Session lock** (`02d` §9.2, `01b` R2). `LockRequested`; the Stage shows a locked frame
  on every presentable output and calls `confirm_lock`. A second request while locking is refused;
  a new locker while locked is confirmed at once; a dead locker leaves the session locked.

- **X-04 — Privileged globals by capability** (`02e` §10.2). Layer shell, session lock, input
  method and capture are visible only to clients with the capability. Clients inserted with `insert_client`
  get the caps the Program gives; clients of the listening socket get `Config::socket_caps`
  (all, this round, so bars and lockers work nested).

- **X-05 — Outputs and scale** (reading). `wl_output` and `xdg_output` from `OutputDesc`;
  `wl_surface.enter/leave` from `set_surface_outputs`, because only the Stage knows where a
  window is visible. `set_surface_scale` sends fractional scale and the integer above it to a
  whole tree; popups and subsurfaces inherit their parent's; bars get their output's.

- **X-06 — Xwayland through Smithay, inside the pollable fd** (`main`'s brief, round 2).
  `start_xwayland` spawns Xwayland with a socket pair and returns the display at once;
  `XwaylandReady` follows when the server and Smithay's window manager run. Smithay's window
  manager needs a calloop loop: one is embedded in the compositor's epoll set and dispatched with
  zero timeout in `dispatch()`, only when one of its sources is ready (it has no idle callbacks),
  so a turn without X11 traffic costs nothing extra. Its X11 reader thread is the one thread the protocol needs. X11
  windows arrive like xdg ones: `ToplevelCreated`, `ToplevelNeedsConfigure` (title, class,
  transient parent, size hints), `Mapped`, commits with ordinary buffers. `configure_toplevel`
  sends an X11 configure and returns no serial; `close_toplevel` sends `WM_DELETE_WINDOW` or
  destroys the window. Each map is a new toplevel: Xwayland makes a new surface every time a
  window is mapped, so an unmap ends the window (`Unmapped`, `ToplevelDestroyed`) whichever side
  reports it first. Override-redirect windows (menus, tooltips) are popups of their transient
  parent, else of the X11 window under the pointer or with the keyboard; their geometry follows
  `configure_notify`. Configure requests are honoured; the Stage can override at any time.
  Keyboard focus also sets X input focus. Selections cross both ways through Smithay's window
  manager; an X11 program reads one only while one of its windows has the keyboard.

- **X-07 — Xwayland is started without fork** (round 3; vendored Smithay, V-01). Smithay used a
  `pre_exec` closure, which makes `std::process::Command` fork the compositor: copying the page
  tables of a ~1 GB process under its memory lock takes about 10 ms per GB, stalls every thread
  that faults meanwhile, and leaves copy-on-write faults behind. Now `posix_spawn` (glibc's
  `CLONE_VM | CLONE_VFORK`, checked with strace) with `posix_spawn_file_actions_adddup2(fd, fd)`
  for the descriptors Xwayland inherits, which clears close-on-exec in the child only: no race
  with other threads' spawns, no helper process. Standard input is `/dev/null`; `stdout` and
  `stderr` are descriptors or `/dev/null`; the signal mask is emptied and SIGPIPE reset. The
  program is looked up in the PATH it runs with, as `Command` did.

- **X-08 — A surface is on an output only while it has content** (round 3). `set_surface_outputs`
  records a window's outputs; `wl_surface.enter` is sent to each of its surfaces (subsurfaces
  and popups included) when that surface has a buffer — at once for those that do, at the first
  buffer for the others — and `leave` when its content goes away. Sending `enter` at the first
  configure, before any content, made mpv size its window to nothing (it set a zero viewport
  destination, a protocol error); Niri and Weston also tell a surface its outputs once it is
  shown.

- **X-09 — Native content dragged into programs** (round 4; gap: `05d` §11 designs drops from
  programs onto the canvas, not the reverse). `start_canvas_drag(mime_types, actions, touch_slot)`
  starts a drag whose source is the canvas: the pointer (or that touch point) then drives it as it
  drives a program's drag (X-02) — the Stage's targets name program surfaces or nothing, programs
  see no pointer. A program the drag passes over gets an offer of the canvas's types and actions;
  what it accepts and the action it chooses come back as `CanvasDragTarget` (for the Stage's
  feedback; `surface: None` over the canvas). A release over a program that accepted drops there
  (`DragEnded`, validated); the program's `receive` becomes `CanvasDragSend { mime_type, fd }` — a
  worker writes the data and closes the descriptor, as for the clipboard (X-01) — and its `finish`
  `CanvasDragFinished { action }` (`None`: it gave up; a version-1/2 offer let go after the drop
  counts as a copy). A release anywhere else ends the drag unvalidated, and the native drop is the
  Stage's. Refused while a drag runs, while locked, or with nothing offered. The Stage's side —
  which native drags carry data, and turning on the drag mode when one reaches a program
  window — is shell's and Content's to build on it.

- **X-10 — X11 drag and drop through XDND, served here** (round 6; gap: Smithay's window manager
  has no XDND). A drag of a Wayland program or of native content over an X11 window makes the
  compositor the XDND source toward it (`xdnd.rs`), as wlroots' window manager does. A window of
  the compositor's own (input-only, never mapped) owns `XdndSelection` and sends `XdndEnter`
  (the drag's types as atoms named by their MIME types, with `UTF8_STRING` and `TEXT` added for
  plain text; more than three in `XdndTypeList`), `XdndPosition` (the window's root position
  plus the Stage's surface point; the action is copy when offered, then move, then ask, as
  wlroots), `XdndLeave` and `XdndDrop` to the X11 window, or to its `XdndProxy`, when it lists
  `XdndAware`. Its `XdndStatus` reaches the dragging program as a Wayland target's choice would
  (`wl_data_source.target`, `action`), or the Stage as `CanvasDragTarget` for native content. A
  release over a window that accepted drops there (`DragEnded` validated, `dnd_drop_performed`);
  its `XdndFinished` becomes `dnd_finished`, or `cancelled` when it did not take it, or
  `CanvasDragFinished` (a move removes what moved, G-06). A release over one that did not accept
  leaves it and cancels. The program reads by converting `XdndSelection`. Its type list is
  answered at once. A type is asked of the dragging program (`wl_data_source.send`) or of the
  Stage's worker (`CanvasDragSend`) into a pipe, which the compositor reads in its event loop
  without blocking (at most 64 MiB). It is written to the requestor's property, in 256 KiB
  pieces through `INCR` when larger; for those, the requestor's event mask on the connection is
  read and extended, never replaced. Timestamps are `CurrentTime`, so a conversion is never
  refused for an old one. Everything runs on Smithay's window manager connection (V-01 item 7),
  whose events the compositor sees first. Round trips: the atoms when Xwayland is ready, a
  window's `XdndProxy` and `XdndAware` when a drag enters it, the types' atoms the first time
  they are seen, and the requestor's event mask before an `INCR` transfer — never per motion.
  **X11 programs as drag sources.** An X11 program that takes `XdndSelection` while a button is
  held on its window (heard through XFixes) begins a drag. The compositor maps a proxy over the
  whole X screen, above every window: input-only, override-redirect, `XdndAware`. The source's
  XDND messages then come to the compositor wherever the pointer is, since its windows' places on
  the canvas are not the X server's. At its `XdndEnter` (the types, through `XdndTypeList` when
  many, named in one round trip; only MIME names, with plain UTF-8 text for `UTF8_STRING`) the
  drag becomes the Stage's (`DragStarted`), and the Stage's drag mode names the real target, as
  for a Wayland program's drag (G-04). Xwayland keeps the pointer on the source's window, which
  needs its motion and its release to run its XDND machine, and it is nudged a pixel at each
  motion of the drag, so the source keeps sending `XdndPosition` and keeps hearing the target's
  choice. The target is one of three. A Wayland program gets offers of the X11 types (copy or
  move); its acceptance and action reach the source as `XdndStatus`, at once and on every
  position; its `receive` converts `XdndSelection` into its pipe, one conversion at a time,
  reading `INCR` pieces and writing as the pipe takes them. The canvas takes it through
  `set_canvas_drop`, the drop is `CanvasDrop`, and `read_canvas_drop` converts the same way. An
  X11 window is entered as above, but `XdndSelection` stays the source's: the target reads from
  it directly, and its status and finish are relayed to the source. The source hears the end as
  `XdndFinished` (performed or not, with the action) when the target finishes. The proxy is
  unmapped when the drag is over. The release the Stage routes drops at once, and the source's
  own `XdndDrop` that follows needs nothing. A cancel (Escape, a lock) refuses the source from
  then on, and it lets go at its release. Bounded as the other half is: a source that never
  enters the proxy, a drop whose conversions make no progress, and a conversion never answered
  all end after `PATIENCE` (5 s). The X server's own XDND between two X11 programs is not
  relied on: it would need the X server's window places to match the canvas. Tests:
  `an_x11_drag_drops_into_a_wayland_program`, `an_x11_drag_drops_on_the_canvas` and
  `an_x11_drag_drops_into_another_x11_program` (real X11 programs, an x11rb source and target).

- **X-11 — Desktop automation: the product's control protocol, its transport here** (round 7;
  the port of `crates/host/src/control.rs` and the old park-mode runtime's `server/control*`).
  `lince_park_control_v1` (`protocols/lince-park-control-v1.xml`, the product's file as it is;
  bindings by `wayland-scanner`) is offered to connections granted `Automation::WINDOW_LIST` or
  `DESKTOP_CONTROL` and to no other (`ClientCaps::automation`; `ClientCaps::all()` leaves it
  empty on purpose: every program on the socket would otherwise drive the desktop). `control.rs`
  keeps the connection's rules with the product's numbers: one binding per connection, 64
  requests a second with a burst of 32, 16 invocations in flight per binding and 128 in all, 256
  unacknowledged events (a helper that does not acknowledge is disconnected, never queued for),
  16 KiB per invocation, 48 KiB per reply in a sealed memory file, a 10 s deadline. It refuses
  what it can judge alone — permission to read or to invoke, the session locked, a program's
  popup grab or the input method holding the keyboard — with the product's failure codes and
  texts. What a snapshot holds and what a command does is the caller's (P-03: text crosses, no
  schema): `Event::AutomationSnapshot` and `AutomationInvoke`, answered with
  `automation_reply(request, json)`; `automation_changed(revision, scope)` tells subscribers;
  `automation_revoke()`; `AutomationStatusChanged` for the owner's view.
  **Differences from the old runtime:** no worker thread, so no cancellation guards — the caller
  answers in the turn the request arrives, and the deadline is checked when anything else
  happens on the display, with no timer of its own; the old runtime's host effects (launch,
  close, magnification) are commands of the Program's table now.

## Capture

- **C-01 — Nothing is captured until allowed** (`05u` #14, `01b` R5, `04c` C7.5, `02d` K3).
  `ext-image-capture-source-v1` with `ext-image-copy-capture-v1`, and `wlr-screencopy-unstable-v1`
  (v3) for older tools; all three, and `ext-foreign-toplevel-list-v1`, only for clients with the
  `capture` capability. A window is listed, and can be captured, only after
  `set_capture_allowed(window, true)`: a capture client cannot even learn other windows' titles.
  A session on a window not allowed (a stale handle) stops at once and is reported as
  `CaptureRefused`; forbidding a window unlists it and stops its sessions. A whole output may be
  captured: the Stage renders it with everything not allowed left out. Locking stops every session
  and refuses new ones until unlocked. Cursor sessions are not offered (their capture session stops
  at once).

- **C-02 — The Stage fills frames; the compositor checks them** (gap). A `capture` request becomes
  `Event::CaptureFrame`: source, optional output region (screencopy), the client's buffer described
  as for commits (`first` says import it; it is never released, `BufferDestroyed` ends it), the
  client's buffer damage, whether to draw the cursor, and `immediate` (the first frame of a session
  and `copy` are filled at once; later frames and `copy_with_damage` at the source's next change).
  The Stage answers `capture_done(frame, damage, time, transform)` or `capture_failed`. The
  compositor checks buffers against the session's constraints first: size, and a format among the
  8-bit RGB shared-memory formats and the Stage's capture formats (`Config::capture_formats` or
  `set_capture_formats`: formats it verified as colour attachments; without them, the RGB subset
  of its sampling formats). New capture formats reach running sessions as new constraints. A session's
  first frame always reports full damage. A frame the Stage holds is withdrawn with
  `CaptureFrameCancelled` when its client lets go of it, its session stops, or its source changes
  size (the client then gets new constraints and reallocates). `ShmDesc::write_rect` writes a
  shared-memory target with positioned writes, as `copy_rect` reads.

- **C-03 — Capture sizes** (gap). An output: its mode in pixels; a screencopy region: its logical
  size at the output's scale, clipped to the output. A window: its surface size at its preferred
  scale, so a viewport-scaled buffer is captured at the size it is shown.

## The glue (`crates/interface/src/programs.rs`, `main`'s standing permission)

- **G-01 — A constraint reaches the Stage in the window's space** (round 4, DS-39). The glue maps
  a constraint's surface to its window (`Compositor::window_root`), calls
  `Stage::set_pointer_constraint` with `Lock`, or `Confine` whose rectangles are the region moved
  from the surface's own coordinates by the surface's offset in the window and the frame's origin
  (the space of the Stage's `TreeSurface` offsets), cut to the surface; no region is the whole
  surface (an empty list would mean the whole window to the Stage). A window that unmaps or goes
  away frees the pointer first: the Stage's `unmap_window` keeps the constraint. The lock's cursor
  hint is not passed (the Stage has no warp yet).
- **G-02 — What input changes on the Compositor's side reaches the Stage in the same turn**
  (round 4). The glue's `program_input` handles the Compositor's events after delivering the
  input, as `dispatch` does: a constraint the pointer or the keyboard activated or ended would
  otherwise wait for the next request of any program, and the cursor would be held or freed late.

- **G-03 — A program's leave and cursor through the Stage** (round 4, shell's DS-40).
  `ProgramEv::Leave` becomes `pointer_motion(None)` only while the Compositor's pointer focus is
  still a surface of that window (`Compositor::pointer_focus`): a held release can bring a second
  Leave, and an early one must not take the pointer from the window it moved to.
  `CursorChanged { image, surface }` goes to `Stage::set_program_cursor` for the window of
  `surface` — `Hidden`, a named shape through `CursorShape::from_css_name`, or the cursor surface
  (shown as the default arrow until render's cursor path takes surfaces).
- **G-04 — Programs' drags use the Stage's drag mode** (round 4, DS-14). `DragStarted` turns it
  on, `DragEnded` (dropped, cancelled or its source gone) off; `DragMotion`/`DragRelease` name
  the window under the pointer, whose surface under the point is the drop target, or none (the
  canvas); `DragCancel` cancels. Before, the glue ignored the mode and a drag could reach only the
  canvas through the origin window's implicit grab.
- **G-05 — "Not responding" is the Program's ordinary element, fed by the glue** (round 5, agreed
  with the Program; W-09, `05u` #38: no class of interface elements apart). A click, a key, a
  scroll or the keyboard arriving in a window pings its program, at most once a second of input
  time per window. A program that has not answered for 5 s (`NOT_RESPONDING_AFTER`, Mutter's
  figure) is not responding: Wayland programs by client (all their windows), X11 programs by
  window. The glue publishes the shown windows concerned as sorted Stage ids through
  `WindowList::connect_not_responding` (called at once and on every change, rare). The Program
  posts the set to Content, and Elements shows it as an ordinary element on the window (a label
  with Wait and Close), removable and customisable; nothing is drawn by the glue or the Stage.
  `ProgramEv::Close` (the delete dialog's) on a not-responding window ends its program
  (`end_program`) instead of asking it to close, which it cannot answer. No request is new.
  Nothing runs while nobody uses a program: no input, no ping, no timer.
- **G-06 — Feedback for native content dragged into programs** (round 5, shell's DS-65, agreed
  through `main`). `CanvasDragTarget { action }` → `Stage::canvas_drag_target`: while the drag is
  over a program window, the cursor shows what the program said (copy: the grabbing hand, move:
  the move cursor, refused: not allowed). `CanvasDragFinished { action }` →
  `Stage::canvas_drag_finished`, and Content hears `UiEvent::DragOutFinished { item, action }`,
  so a move removes what moved. The release over a program no longer ends the drag for Content.
  The canvas offers copy and move only, so a program's `ask` is taken as copy.

- **Dialogs and their parents** (round 7; the port of `layout/desktop/transients*`). The glue
  keeps each toplevel's parent (`ToplevelNeedsConfigure`, `ParentChanged`; xdg-shell and X11's
  `WM_TRANSIENT_FOR` arrive the same way) and tells the Stage once both are shown
  (`Stage::set_window_parent`, stage DS-96), again when either maps later or the parent changes.
  The Stage does the rest: the dialog is put over its parent's centre, floats, stays above it,
  moves as far as it moves, goes to its workspace and — a fullscreen or maximised parent is
  pinned to the screen — over it in its layer, and is hidden while it is. A dialog takes no
  saved placement and no place of the cascade in view. **Differences from the old desktop:** the
  dialog keeps its distance from its parent rather than being re-centred at every layout, and
  nothing restores a saved dialog to its saved owner (dialogs are not saved).
- **A program's own requests** (round 7). Move and resize: `Stage::program_move` /
  `program_resize` turn the press the window holds into the Stage's move or resize grab — the
  same grab as the user's gesture, so saving, tiles and the program's resize asks (DS-91) are
  the same code — then `pointer_taken` (W-10). Only a pointer's press starts one; a touch's or a
  key's request is ignored, and so is one from a window that fills the screen. Maximise:
  `Stage::program_maximise`, the flag the user's command toggles (the Stage then asks the
  program for the size, DS-91); asked before the window is shown, it is kept for its map; one
  that changes nothing is still answered with a configure (xdg-shell wants one). Minimise:
  `Stage::program_minimise`. An X11 window's requests arrive as the same events.
- **Desktop automation's contract** (round 7; `crates/interface/src/programs/automation.rs`). The
  JSON types are the product's, copied as they are. The snapshot is what the Stage thread knows:
  the session, the context (the first output's shown workspace and the program window with the
  keyboard), the desktop and Park commands of the Program's table with the reason each cannot
  run, the canvas workspaces in the user's order, the outputs, the shown program windows. It is
  rebuilt once per dispatch while a helper is bound, never otherwise. An invocation is checked
  in the product's order (schema, command, permissions, session, captured context, the user's
  own gesture or edit mode, availability, arguments) and run through `Stage::asked_command`:
  `applied` for the Stage's own commands, `dispatched` for the Program's. **Gaps, each a plain
  value rather than a guess:** workspace names are empty (Content has them, not the Stage
  thread); a context names no native item, only a program window; outputs list their current
  mode only, at position 0,0; `session.logout` is reported unavailable (the glue is not told
  whether the program is the session). Grants reach a connection through `AutomationLink::helper`
  (`--helper GRANTS=CMD` today; the session programs' launcher when the Program ports it).

## Vendored Smithay

- **V-01 — Patches to `crates/vendor/smithay`, each marked `// lince:`** (round 3).
  1. `wayland/seat/{pointer,keyboard,touch}.rs`: the per-event loop over every program's
     `wl_pointer`/`wl_keyboard`/`wl_touch` compares the client before upgrading the weak handle
     (an upgrade takes the backend's lock twice). Behaviour unchanged.
  2. `xwayland/xserver.rs`: `XWayland::spawn` starts the server with `posix_spawn` (X-07); its
     `stdout`/`stderr` parameters are `Option<BorrowedFd>` (`None`: `/dev/null`) instead of
     `Stdio`, and the client data keeps the pid, reaped on disconnect as before.
  3. `xwayland/xwm/mod.rs` (round 4): every X11 client message (`_NET_WM_STATE`,
     `_NET_ACTIVE_WINDOW`, the surface serial at each map, …) asked the X server for its atom's
     name — a synchronous round trip on the Stage thread — only to log it; `_NET_WM_STATE` asked
     for two more. Now only when debug logging is on. The window manager's other synchronous
     requests (property reads when a window maps or changes a property, a selection target's
     name) remain Smithay's: a blocked Xwayland would stall the Stage there (open issue, HANDOFF §6).
  4. `xwayland/xwm/{surface,mod}.rs` (round 4): `_NET_WM_PING` — `WMProtocol::Ping` read from
     `WM_PROTOCOLS`, `X11Surface::ping(timestamp)`, and the answer (sent back to the root window,
     naming the client window) as `XwmHandler::pong`, a new method with an empty default.
  5. `wayland/seat/{mod,pointer}.rs`, `input/keyboard/mod.rs`,
     `wayland/selection/primary_selection/mod.rs` (round 6, approved by `main`): objects a
     program makes after it already has the pointer or the keyboard hear the seat's state at
     once, as wlroots tells them.
     - A `wl_pointer` made while its program has the pointer gets `enter`, at the pointer's
       surface-local point, and `frame`. Smithay sent nothing, so a program that made its
       pointer late heard no event until the pointer left its surface and came back. The serial
       is the one its program's other pointers heard at their enter, which Smithay checks
       `set_cursor` and cursor shapes against. wlroots (`seat_client_create_pointer`) sends
       `enter` to the new pointer only, with a fresh serial (its `set_cursor` takes any recent
       serial of the client), at the seat's stored point, then `frame`.
     - `KeyboardHandle::set_forwarded_modifier_state` sets the modifier state as given, its
       serialized masks included (latched modifiers and the layout group, which
       `set_modifier_state` rebuilds from the flags and loses), without touching Smithay's xkb
       state. The compositor keeps it equal to the Stage's masks (I-09), so a `wl_keyboard` made
       late is told them after the `enter` Smithay already sends. Before, it was told Smithay's
       untouched state, all zero: Caps Lock, Num Lock and the layout were wrong until the next
       change. wlroots (`seat_client_create_keyboard`) sends the keymap and repeat info, then,
       to the focused client, `enter` with the pressed keys and the keyboard's current
       modifiers.
     - A primary-selection device made while its program has the keyboard gets the current
       selection at once, as Smithay's data-control devices already did. The compositor's own
       `wl_data_device` has done the same since round 1 (X-02). wlroots
       (`device_manager_handle_get_device`) sends a new device of the focused client the
       selection, or none.
     The `wl_seat` dispatch now also asks `PointerFocus: WaylandFocus`, which every user of
     `delegate_seat!` meets already, since the `wl_pointer` dispatch asks the same. The old
     `park` crate builds (`--features server`, its own `delegate_seat!`). Upstreamable, the
     owner's call as for V-02. Tests: `tests/late.rs`, one per case, each failing without its
     part (a late pointer: one enter at the point, its serial sets the cursor, a second late
     pointer, no enter for a program without the pointer; a late keyboard: the Stage's
     keymap, enter, exactly the masks, the text input's enter; late selection devices: both
     selections, nothing for a program without the keyboard, the offer reads).
  6. `wayland/seat/pointer.rs` (round 6, approved by `main`): a surface losing the pointer
     deactivates its constraint only while it is active. `deactivate` sends `unlocked` or
     `unconfined` unconditionally, and Smithay called it at every leave. A constraint already
     ended (by the keyboard leaving, I-04) heard it a second time when the pointer left. A
     persistent one still waiting for the keyboard heard `unlocked` without ever having been
     `locked`, at every leave. Chromium and Firefox drop their pointer lock at `unlocked`. The
     protocol ends only an active constraint, and destroys a oneshot one only then; wlroots
     deactivates only the active constraint. Upstreamable, the owner's call. Tests:
     `an_inactive_lock_hears_nothing_when_the_pointer_leaves` and the round-6 confinement test
     (both fail without it); the old `park` crate builds.
  7. `xwayland/xwm/mod.rs` (round 6): two hooks for protocols the window manager lacks (XDND,
     X-10). `X11Wm::connection()` gives its connection to the X server and the screen's root
     window; `XwmHandler::xwm_event(&mut self, xwm, &Event) -> bool`, an empty default, sees
     every X11 event first, and `true` takes it. The compositor serves XDND on the window
     manager's connection rather than as a second X client: the events of its own windows and of
     `XdndSelection` arrive on that connection, in order with the window manager's own. About
     fifteen lines; upstreamable, the owner's call. The old `park` crate does not build the
     `xwayland` feature.

- **V-02 — A vendored wayland-backend whose flush visits only clients with queued output**
  (round 4, approved by `main` on 26 November; `crates/vendor/wayland-backend-patched/`, the
  exact diff in its `PATCHES.md`, used through the root `[patch.crates-io]`). wayland-backend
  0.3.17's `flush_clients` flushed every client's socket on every flush (twice per program
  frame), and the cleanup after each dispatch retained every client's `wl_registry`: the ~4 µs a
  commit cost among 30 idle programs (P-04). Now every client reached through
  `ClientStore::get_client_mut` — the only way anything writes to a client — is listed once, the
  flush walks that list (a client whose socket would block stays listed), and the registry pass
  runs only when a client died. A candidate for upstream; offering it is the owner's call. Verified on this
  workstream's own builds with the patch given through `--config` (the shared tree untouched
  until the commit): every compositor test, lince-interface built with the wrapper and the nested
  harness on it. Callgrind of `diag_commit_among_others` (the measured loop only), instructions
  per frame at 0 → 30 idle programs: before, dispatch 14,707 → 16,057 and the presentation's
  answer 1,680 → 2,760; after, 14,805 → 14,721 and 1,738 → 1,738 — flat (a flush costs 127
  instructions whatever the number of clients, against 92 → 1,172). Timed (26 Nov 02:56–03:00, quiet: load 3.3, a fifth of a core busy; three runs each, p50): the terminal's dispatch alone and among 30 programs 4.98 → 5.06 µs before, 4.82 → 4.74 µs after; presented + release + flush 0.81 → 0.89 before, 0.76 → 0.74 after; bench_scaling's commit at 1 / 10 / 50 programs 4.95 / 5.03 / 5.11 → 4.49 / 4.53 / 4.61 µs. On a quiet machine the round-3 4 µs (under load) shrinks to its instruction share; the patch removes that too. The nested harness on the patched lince-interface: probe and vkcube 60.06 fps, 0 late, idle and panning.

## Tests and demo

- **T-01 — In-process clients** (gap). Tests run real `wayland-client` connections over socket
  pairs, all on the test thread: a round trip flushes the clients, dispatches the compositor and
  reads the clients until each `wl_display.sync` has come back.

- **T-02 — The demo writes into Niri's pool with `pwrite`** (reading). No mapping and no
  `unsafe`: program pixels go through `copy` into a CPU frame and from there into Niri's pool.
  GPU buffers are handed to Niri unchanged, the program's hold kept until Niri releases them.
