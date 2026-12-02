# Decisions taken while building `lince-stage`

This crate implements the rendering spine of the reference design in
`.agents/reports/interface-architecture/04c-rendering-core.md` (C1–C6, C10) and the P1 proof of
`04d` §7. Every place where the code departs from the design, fills a gap the design leaves, or
chooses between readings is listed here with its reason. "Design" means the `04*` files, and the
`02*` files where `04*` keeps them by reference.

Entries marked **gap** record something the design does not cover; **deviation** something done
differently from what it says; **interim** something that stands in until a later package;
**reading** a choice between possible readings.

## Structure

- **D-01 — One crate holds the Stage and the stand-ins; `unsafe` only under `gpu`** (reading).
  The brief asks for one crate. The Stage's invariant I1 ("the Stage crate depends on no IO or
  backend crate") is kept at module level instead: `standin/` and `proof/` are the only modules
  that use Parley or run other threads, and the crate root has `#![deny(unsafe_code)]` with one
  `#[allow]` on the `gpu` module tree. When the real Content exists, `standin` leaves the crate.

- **D-02 — Shaders are translated at start-up on a Prep thread; pipelines are created per host
  target format** (reading). G6 says only Prep creates pipelines. Translation (WGSL → SPIR-V with
  naga) and pipeline creation run on a thread named `prep` that the Stage joins before its first
  frame. The closed set is two pipelines (ubershader, background) for each colour format the
  host declares.

## GPU data

- **D-03 — Atlas pages are layers of one R8 array image, not slots of a bindless texture
  table** (deviation, limited). The page of a glyph is per glyph, so inside one draw it is not
  uniform; as a descriptor index it would need non-uniform indexing in the fragment stage, the
  hottest path there is. As an array layer it is a plain coordinate. The bindless table of
  `02d` §9.1 (images, program buffers, effect rings) is still needed and arrives with the
  package that brings `Image` and `Surface` prims. The atlas starts with one page and grows by
  recreating the image with more layers and copying the old ones at the head of a frame.

- **D-04 — Descriptor sets are immutable; a binding change writes a new set and retires the old
  one** (gap). C2.3 says "one descriptor write" when a table grows; it does not say how that is
  safe while frames that use the old buffer are in flight. A new set is written, the old set
  and the objects only it names are retired until the last frame that used them has completed
  (G5). No update-after-bind feature is needed and nothing waits for the GPU. Unused elements of
  the block array name block 0, so the array needs no partially-bound feature either.

- **D-05 — The staging ring is one 16 MiB ring, not two halves of 8 MiB** (reading). C2.1 says
  "a mapped ring of 2 × 8 MiB". Frames complete in submission order on the one queue, so one
  ring with a FIFO release is sufficient and wastes less at wrap-around. An allocation never
  straddles the end of the buffer.

- **D-06 — The arena allocator is best fit over two ordered maps, not TLSF** (deviation). TLSF
  keeps free-list links and boundary tags inside the memory it manages; here that memory is
  GPU-mapped and must not be read back. With a few hundred free ranges an ordered lookup costs
  tens of nanoseconds and fragments less. Same interface (`alloc`, `free`).

- **D-07 — `Style` is 64 bytes with a 4-float uv transform** (design inconsistency). `02d` §8.1
  states 64 bytes but lists fields that add up to 72 (a 2×3 `uv_xf`). The 2×3 lives in
  `SurfaceGpu`, where buffer transforms need it; an image's crop and fit are scale and offset.

- **D-08 — Slot-space boundaries** (gap). C2.3 splits `inners` and `clips` "at a fixed
  boundary" without numbers. Chosen: inner slots below 256 and clip slots below 16,640 belong to
  the Stage (one placement-level clip per row at the cap, plus portals); style ids below 64
  belong to the Stage. Content allocates above. The GPU buffer of a table covers its highest
  used slot, so a sparse low region costs nothing until Content uses a slot.

- **D-09 — `ViewGpu.label_ctx`** (gap). C6.2 has one exact context per at-rest device scale of
  a view *and* one per output for scale = `px_per_logical`, but `ViewGpu` carries a single
  `exact_ctx`. A `SCREEN_SIZED` glyph needs the second. It is stored in the reserved area
  (offset 132).

- **D-10 — `MAX_FONT_INST` = 256** (gap). `exact_base` is indexed `ctx · MAX_FONT_INST +
  font_inst`; the constant is not given. 256 instances per context is a 1 KiB row.

- **D-11 — Append-only tables have fixed capacities** (interim). Styles 4,096, font instances
  256, glyph info 16,384 entries; exhausting one is an error returned to the writer. Growing a
  directly mapped table while another thread holds its writer needs a hand-over protocol that
  the design does not describe; it is left for the text package.

- **D-33 — naga bounds checks are `Restrict`** (gap). Slots are valid by the scene's invariants,
  but a broken invariant must not read outside a buffer. Every table index is clamped by the
  generated code; the cost is an integer minimum per load.

## Shader stages

- **D-16 — The fragment stage reads no table and takes no screen derivative** (reading). The
  vertex stage resolves everything to device pixels and passes style and clip data as flat
  varyings; the fragment stage evaluates signed distances in device pixels. `02d` §8.2 writes
  `alpha = clamp(0.5 − d / fwidth(d), 0, 1)`; with distances already in pixels the division is
  not needed, and coverage does not depend on neighbouring fragments, which is what makes a
  partial redraw equal a full one bit for bit.

- **D-17 — A glyph wholly outside its clip is culled in the vertex stage** (addition). C3 lets
  the clip truncate a label. Glyphs past the box would otherwise be rasterised and then
  multiplied by zero coverage; at the overview zoom that is about half of every title.

- **D-12 (superseded by D-82) — While no ladder atlas exists, a glyph that C6.3 sends to LADDER is drawn from its
  exact raster, unsnapped and bilinear; a glyph with no raster at all is not drawn** (interim).
  The brief leaves the ladder and the curve path to a later step. Under H1 every label glides,
  so by C6.3 every label would take LADDER, then CURVE, and nothing would be drawn. The
  stand-in has the same fragment cost as the ladder (one sample, same quad). The selection
  function has the three branches of C6.3; `HAVE_LADDER` and `HAVE_CURVES` gate the two that
  are not built.

- **D-36 — Clips: one corner radius, no parent chain, no mask** (interim). `ClipGpu` has four
  radii, a parent and a mask entry. The shader evaluates a rectangle or a rounded rectangle
  with `radii.x`. Both clip levels exist (item-level through `prim.clip`, placement-level
  through `root.m0.w`). The parent chain since DR-116.

- **D-29 — Edge and line geometry constants** (gap). C5 gives the construction but not the
  numbers: a line narrower than one device pixel keeps one pixel and loses alpha, with a floor
  of 0.35 so it never vanishes; an arrow head is `max(4 × width, 7 px)` long and 0.9 of that
  wide. Product constants, to be tuned by eye.

- **D-38 — Analytic shadow** (reading). Closed form along x (error function), four taps along
  y, as `02d` §8.2 describes; fragments inside the caster's box inset by its largest corner
  radius are discarded (C5). Summary frames have no shadow in the design; the proof can add one
  (`--shadows`) and the image test does, to exercise bounds that reach beyond a placement.

## Scene, visibility, damage

- **D-14 — The Summary label is clipped by an item-level clip that Content allocates, not by
  the placement-level clip in the root** (deviation; see "Design issues" below). C3 says the
  summary chunk "is clipped by the placement-level clip (the box)". That clip is `root.m0.w`,
  one per root, applied to every chunk of the placement in every view. A placement drawn Live
  in one view and Summary in another (Overview) would have its Live shadows cut by the box.
  The label's glyph prims therefore carry a clip slot (above the boundary, C2.3) whose rectangle
  is the box in the space of the item's identity inner node. The frame is not clipped.

- **D-49 — The damage history is eight frames, not four** (deviation). `02a` keeps
  `history: [Region; 4]`, enough for the three scan-out buffers of a display plane. The nested
  host's swapchain has five images and hands them out irregularly: while typing, two of every
  three frames got an image six frames old, which a history of four turns into a full redraw
  (measured: 48 of 73 key frames were full). Eight frames cost eight small regions per output.

- **D-27 — More than four damage rectangles collapse to their bounding box for the scissors
  and for the command filter alike** (gap). `02d` §9.2 gives the scissor rule; C4 gives the
  filter rule; neither says they must agree. They must: the background is redrawn over the
  whole scissor, so every command that touches the scissor has to be replayed.

- **D-28 — Arrows of a moved placement are damaged through an incidence index** (gap; see
  "Design issues"). An `Edge` prim needs no encoding work when an end moves, but while damage
  is partial the arrow's old and new extent must still be redrawn. The workspace keeps
  `(row, other row)` pairs sorted by row, rebuilt with the edge set; a move damages the box
  spanned by the two end centres for each arrow of the row, before and after. Skipped once the
  damage is full, so H1 pays for about eight rows per frame.

- **D-39 — A proxy run extends over rows that are not in view** (reading). C4 says consecutive
  proxies extend one command "contiguous in the proxy stream". Rows between two visible
  proxies that are outside the fat bounds are included: they draw nothing on screen, and the
  alternative is one command per gap.

- **D-30 — Settle frames** (reading). `GLIDE` is cleared by a scan of the gliding rows that runs
  at most every 150 ms, driven by a one-shot wake on the outputs that show them. A view's
  `SCALING` always gets its settle frame; `MOVING` only in a view that is not axis-aligned,
  because in an axis-aligned view at steady scale the flag changes nothing that is drawn.

- **D-35 — Demand and levels in the stand-in** (interim). The Stage sends `Demand` with the
  maximum level over the views that show a placement. The Content stand-in builds Summary
  chunks only; a Live demand keeps the Summary. Release two seconds after demand ends is not
  built.

## Presentation

- **D-19 — While a continuous source is visible, the frame class at arm time is the class of
  the last frame** (gap). C10 says the class is "known when the clock is armed: from the damage
  and the view kind". Under H1 the damage appears only when the frame is composed (sampling
  happens in `compose`), so at the flip the damage is empty and the class would be Partial,
  with the short lead of a partial frame, for a frame that turns out full.

- **D-20 — "Other outputs' compose CPU" in the lead counts only outputs that are not idle**
  (reading). An idle output composes nothing and cannot delay this one; counting its prior
  would lengthen every lead for nothing.

- **D-34 — What "on time" means here** (gap). A frame is on time when it reaches the screen no
  later than half a period after its target vblank plus the host's presentation latency. A late
  frame is `KernelLate` when its GPU work completed before the target (the host flipped late),
  `CpuLate` when the Stage submitted later than latch + CPU p95 + half the safety margin, else
  `GpuLate`. The share on time is frames on time over vblanks in the measured window.

- **D-47 — The GPU term of the lead is the time from submission to the fence, not the
  frame's own GPU time** (reading). C10 writes `gpu_p95` without saying which. A frame can
  flip only when its fence has signalled, and on a GPU that other processes use (the programs
  a compositor shows, or here a desktop under the proof) a frame waits behind their work: in
  the measurements a frame with 0.9 ms of its own GPU time completed 4 ms after submission at
  the median. With the frame's own time in the lead, such frames were latched too late and
  missed. The time spent behind the Stage's own earlier frame is subtracted, because the queue
  model (`GpuQueue`) already allows for it. The governor keeps judging the frame's own cost,
  from the timestamp queries.

- **D-44 — Whole-pixel motion instead of gliding is a switch** (04d §8 item 3, left to the
  eye). `GlidePolicy::Snap` (`--snap`) snaps moving roots to device pixels and keeps their text
  exact; the default is the design's `GLIDE`.

- **D-18 — Flat governor tiers** (interim). Tier 3 sets a view flag `NO_SHADOW` (shadow prims
  are culled in the vertex stage) and tier 4 raises the Live threshold by 1.25. Tiers 1 and 2
  concern blur and the shadows of Live items and have no effect yet.

- **D-25 — The headless host is a virtual display plane** (gap). Each output has a vblank at
  `phase + k · period`; a presented frame flips at the first vblank at or after its target at
  which its fence has signalled, as an atomic commit with an input fence would. So "on time"
  means the same as on a display plane. E and L have the reference sizes and a 6 ms phase
  offset.

- **D-26 — Frame completion reaches `epoll` as an exported sync file; eight frames may be in
  flight** (reading). `VK_KHR_external_fence_fd` is required. A frame that finds no free slot,
  or not enough staging, is skipped before it changes any state and retried a period later.

## Nested host

- **D-21 — The queue mutex** (gap). The design puts present on a helper thread and has one
  queue. Vulkan requires `vkQueuePresentKHR` and `vkQueueSubmit` on one queue to be externally
  synchronised, so both take a mutex for the one call. It is uncontended on the headless host.
  A resize drains the queue under the mutex on the present thread; a Stage submit can wait for
  that (rare).

- **D-22 — Partial redraw on the nested host relies on swapchain images keeping their contents
  between acquisitions** (assumption). Vulkan has no buffer age and does not promise this;
  Mesa's Wayland swapchain provides it. The host tracks the age of each image itself.

- **D-23 — The nested clock ticks on the host compositor's frame callback; presentation
  feedback gives phase and presentation time; present mode is MAILBOX** (reading). `02a` says
  the window host "takes its vblank from the host's frame callback". The frame callback of a
  commit says the host compositor has taken the frame, and re-arms the clock (waiting for the
  presentation feedback instead would halve the rate). `wp_presentation` feedback gives the
  host's vblank timestamp and refresh period, hence the clock's phase and each record's
  presentation time. MAILBOX, because the Stage's clock paces frames and the swapchain must
  not. The output's `present_latency_ns` is one host period: Niri repaints an output once per
  refresh, right after its vblank when something is pending, so a frame that is ready just
  before host vblank V is taken at V and shown at V + P. A frame is counted on time up to
  that instant; one that the host happens to show a period sooner is on time as well.

- **D-48 — On a host that shows a frame as soon as it gets one, the first frame after idle is
  composed at once** (deviation, nested host only). A host compositor with nothing pending
  repaints when a commit arrives, so holding the first frame until `target − lead` only moves
  it to a later host refresh: a frame that is ready a millisecond before the host's vblank
  is too late for the host's own repaint and is shown a period after it. Composed at once, the
  frame is shown at the next host refresh the host compositor can still make. The design has the same rule for variable-refresh outputs.
  `OutputDesc::shows_at_once_when_idle` selects it; frames that follow a flip keep the late
  latch. The display-plane host does not set it.

- **D-24 — A reader thread for the Wayland tap** (gap). winit's pump mode runs a helper thread
  that consumes the socket's readiness and wakes winit only for winit's own queue, so events
  for another queue on the same connection would sit unread. The tap (frame callbacks,
  presentation feedback) therefore has a thread of its own that blocks on the connection.

- **D-42 — Under Niri the proof's windows are focused through Niri's IPC** (operational). A
  window that the host does not show gets no frame callbacks and nothing can be measured.
  `scripts/run-nested.sh` asks Niri to focus the proof's own windows, and every scenario
  waits, before it measures, until three redraws in a row have reached the screen. A frame
  the host never acknowledges within one second is taken as never shown, so the clock does
  not wait forever.

## Threads and messages

- **D-15 — Pose snapshots travel through a ring of pooled buffers, not a triple buffer**
  (deviation). The Stage needs the two newest snapshots (C10), which a triple buffer can only
  give by copying. A ring of boxed snapshots with a return ring moves ownership instead: no
  copy, no allocation in steady state, nobody waits. When the Stage does not consume, the
  producer keeps its buffer and drops that tick.

- **D-31 — What a `Txn` carries beyond `02b` §4.1** (gap). `font_defs` and `glyph_defs`: the
  entries of the append-only tables that the transaction is first to use, so the Stage can ask
  workers for rasters without touching font data. Through the free ring the Stage returns
  arena ranges with the glyph list of their chunk, inner and clip slots, and the emptied
  transaction itself, so that it frees no memory on its own thread. Input that changed nothing
  is acknowledged by an empty transaction that only raises `covers_input`.

- **D-32 — Raster results are copied into staging by the Stage** (deviation, small). C6.5 has
  the worker write "R8 into staging". Here the worker returns its bitmaps in its own buffer and
  the Stage copies them into the frame's staging slice, which keeps the staging ring
  single-writer. Each glyph cell carries a one-texel zero border on every side. Uploads are
  limited to 4 MiB per frame; a glyph's four bins always travel together.

- **D-43 — Input reaches the Stage through its control ring** (interim). The proof's driver
  injects keys with their injection time as device time. The nested host also forwards real
  key presses of its windows.

- **D-45 — Arena blocks are granted by the Stage** (gap). C2.1 gives Content its own blocks
  but not how it gets them. Content asks with `ShellRequest::NeedBlock` in a transaction; the
  Stage creates the block, binds it (D-04) and sends the write right with `UiEvent::Block`.
  The grant is a type that cannot be copied, so a block has one writer by construction.

## Text

- **D-13 — The UI face is Lato Regular; labels are 11 logical px, 4 px from the left and 2 px
  from the top of the box** (gap). Chosen from the project's font assets. Hinting is skrifa's
  smooth mode with preserved linear metrics through swash: vertical hinting, unhinted advances.

## Calibration-dependent decisions

- **D-40 — Sub-draw packing and the property ring** (the two P0 decision rules). No
  calibration report existed while this was built, so the design's defaults are in place: one
  sub-draw per Summary item, and staged table copies. The proof's own numbers agree with
  both defaults (taken on the reference machine under desktop load, see the measurements):
  - *Sub-draws.* With 1,001 commands the record step of an H1 frame takes about 0.32 ms, with
    the two commands of the packed stream about 0.14 ms: roughly 0.2 µs of Stage time per
    sub-draw, and under 0.1 µs of GPU time (2.58 ms against 2.51 ms per frame). The rule packs
    above 1 µs, so Summary items stay one sub-draw each. The fallback is built and is one
    switch (`StageConfig::pack_summaries`, `--pack-summaries`): every run of Summary commands
    of a view becomes one command over a Stage-owned copy of their prims, repacked when the
    list is rebuilt; a change to one summary then rebuilds that list instead of patching one
    command. An image test shows that both draw the same pixels.
  - *Table copies.* One 80 KiB region of `roots` per frame costs about 0.04 ms of Stage time,
    the copy into staging included, and 0.01–0.02 ms of GPU time. The rule switches to the
    property ring above 0.1 ms, so staged copies stay and the ring is not built. A table's
    bytes reach the GPU only through `Table::flush` and `FrameEncoder::copy_table`, which is
    where it would go.

- **D-46 — A multi-draw is issued in runs of at most 96 commands** (accommodation of the
  reference driver). The design draws a view's list as one multi-draw. Mesa ANV 26.1 builds a
  multi-draw of 100 commands or more in a 512 KiB ring buffer that belongs to the command
  buffer: an `munmap` and an `mmap` on every frame, and every eighth frame a new 4 MiB block
  from its allocator, about a millisecond on the recording thread (found with `strace` and
  per-call timing: the record step took 0.29 ms at the median and 1.34 ms at p95). In runs
  of 96 the same list records in 0.33 ms at the median and 0.42 ms at p95, at the same GPU
  time. The constant is `gpu::frame::MULTI_DRAW_RUN`.

## Not built in this package

- **D-37** — Watchdog and heartbeats; real-time priority; cursor-plane commits; hit testing;
  session lock; capture views; backdrop blur and its validity; meshes, portals, groups;
  `Image`, `Surface`, `Gradient` and picker prims; spatial views and the world layer; nested
  inner nodes (an inner transform is written as given, not composed with a parent); eviction of
  raster sets; recovery from device loss (a failed submit marks every table dirty and retries);
  the ladder and curve text paths (left for the text package by the brief; D-12); the property
  ring (D-40); the display-plane host.

## Proof

- **D-41 — The synthetic scene** (gap). 1,000 cards of 280 × 112 units on a 40 × 25 grid with a
  pitch of 292 × 262 units (about 11,700 × 6,550 units), titles of about 17 glyphs, 2,000 arrows
  with a head at one end, zoom 0.164. The pose source moves each card on its own Lissajous path
  of 15–70 units amplitude. The idle output shows 30 static cards of another workspace.

## Round 2 (24 November): the contract crate `lince-wire`

- **D-50 — `lince-wire` holds every type that crosses threads, the records Content writes into
  GPU memory, and the rings that carry them** (reading). The skeleton said "only plain data
  types". The rings are there too, because Content and Dynamics consume them and must not
  depend on this crate, which links Vulkan and Wayland (the inverse of I1). Layouts only the
  Stage writes stay here: `RootGpu`, `InnerGpu`, `ClipGpu`, `SurfaceGpu`, `ViewGpu`,
  `RasterEntry`, `DrawCmd`. `stage::scene::types`, `stage::stage::proto` and `stage::sync`
  re-export the wire types, so the Stage's code reads as before.

- **D-51 — Arena grants and table writers do not know what memory they write** (gap). D-45 made
  the grant a non-copyable type around a Vulkan buffer. Wire now defines `BlockMemory` and
  `TableMemory`; the GPU layer implements them for persistently mapped buffers (its `unsafe`
  stays under `gpu`, each block with its argument), and wire implements them for plain memory
  made of atomic words (`PlainBlock`, `PlainTable`) for the null host and tests. Wire is
  `forbid(unsafe_code)`: a reader that breaks the publication protocol on plain memory sees torn
  values, never undefined behaviour. Cost: one indirect call per chunk written.

- **D-52 — A parked wake binds to its consumer thread when that thread first arms it** (gap).
  `lince_wire::channels()` makes every ring between the Stage, Content and Dynamics before any of
  the threads exists; the proof's rig no longer spawns threads first to learn their handles.

- **D-53 — Pose snapshots do not wake the Stage** (reading, now explicit in the contract). The
  Stage samples them when it composes and its clock keeps composing while a world is awake;
  leaving rest is announced by `DynEvent::Awake`. The ring hands a snapshot back to Dynamics when
  full (`LossySender`).

- **D-54 — `Image` and `Surface` prims carry a surface slot in the 20-bit id of their style word;
  the `SurfaceGpu` entry holds the texture, alpha and uv transform** (reading of `02d` §8.1,
  "Surface prims index it through their style field", extended to images). An image therefore
  needs no style of its own, the style table does not grow with pictures, and rounded images use
  clips. Content allocates image slots from `slots::SURFACE` (4,096) up; program surfaces take
  the slots below, allocated by the Stage.

- **D-55 — Enums that will grow are `#[non_exhaustive]`** (gap): `UiEvent`, `FreeMsg`,
  `ShellRequest`, `DynCmd`, `DynEvent`, `CursorShape`. The workstreams build in parallel; a new
  variant must not break another crate's build. Every consumer keeps a wildcard arm.

- **D-56 — Edge sets are owned by items** (design's `SetEdges { owner, edges }`; the spine had
  one list of rows per workspace). `ShellRequest::SetEdges` names items; the Stage maps them to
  rows of the owner's workspace and draws the union of every owner's set. The Stage's own set
  (`Stage::set_edges`, rows given directly) is the owner `None`.

- **D-57 — `UiEvent::Key` carries keysym and evdev code; every time is in nanoseconds on
  `CLOCK_MONOTONIC`** (deviation from `time_us`). One time base across the threads.

- **D-58 — Heartbeats are part of the contract** (gap). Content must publish one for the
  watchdog (`05n` §8), so `Heartbeat` lives in wire: labels interned at start-up, `begin` and
  `end` are two atomic stores, plus a swap that wakes the watchdog only when it sleeps.

- **D-59 — A raster set's whole entry region is in the table from the start, and a placement
  that drew while one of its glyphs was on its way is damaged when the set's next batch lands**
  (fix of a latent fault). The wire refactor changed thread timing and exposed it: a glyph whose
  raster had not arrived read an entry past the end of `raster_entries`; the `Restrict` bounds
  policy (D-33) clamped the read to the last entry, a valid one of another glyph, so the glyph was
  drawn wrong instead of not at all. And only the placement that had issued the request was
  damaged when it landed, so other placements kept the wrong glyph until a full redraw. The
  image test caught it (`tests/partial_redraw.rs`).

- **D-60 — With no GPU the Stage runs the same loop; frames complete as they are composed**
  (gap: "a null host so Stage and Content can be tested headless"). The Stage's GPU objects
  are one value, `Gfx::Vulkan` or `Gfx::Null`. With `Null`, Content's blocks and tables are plain
  memory (D-51), table payloads and texture bytes are staged into memory that is dropped, nothing
  is recorded, and a frame completes the instant it is composed; the null host
  (`host::null::NullHost`) flips it at the first virtual vblank at or after its target. Clocks,
  damage, draw lists, demand, transactions, the free ring and input routing are exactly those of
  a device host, so a test that passes on the null host exercises the real Stage.

- **D-61 — Inner nodes are a tree on the Stage; transforms, opacities and motion flags compose
  with the parents; a scroller's content node is the one value a scroll changes** (gap: D-37
  listed nested inner nodes as not built; Content's proposal of 24 November). Content gives each
  node a parent (`PropPatch::Add { parent }`) and a local transform; the Stage writes the composed
  `InnerGpu` and recomposes a subtree when a node, or a scroller's offset, changes: O(descendants).
  `HIDDEN`, `SCALED`, `ROTATED` and `SCALING` pass down; `SCREEN_SIZED` does not. A scroller's
  offset is clamped to the content and reported to Content once per turn (`UiEvent::Scroll`,
  newest offset only). `ScrollAdjust` only moves the offset: a transaction that grows content
  sends the new content size (`PropPatch::Scroll`) before the adjustment.

- **D-62 — `ImeState` names the node its caret lives in** (deviation from Content's proposal,
  which gave the caret in item space). A field inside a Stage-owned scroller does not know the
  scroll offset; with the node named, the Stage maps the caret through the current transform.

- **D-63 — The curve path solves its quadratics in the cancellation-free form** (deviation from
  the Slug solver as published). Slug tests `|a| < 1/65536` for the linear case, a threshold made
  for em-normalised coordinates. Curve data here is in font units (thousands); a straight segment
  crossed at a height that is not a whole unit gets `a ≈ 10⁻⁴` from rounding, the quadratic branch
  cancels, and the crossing lands at the segment's end: 265 stray pixels over printable ASCII at
  three sizes and four offsets. The roots t1 = (b − d)/a and t2 = (b + d)/a are computed as c/q
  and q/a with q = b ± d, which is exact for lines and needs no threshold; the unused root of a
  line is infinite and never selected by the root code. A test scans for stray pixels.

- **D-64 — Ladder and curve quads are laid in the node's frame; exact quads in device pixels**
  (reading of C6.3). The ladder raster and the outline are rectangles in font units mapped through
  the node's two axes, so a scaled or rotated item, or a non-axis-aligned view, draws them in place;
  the exact path stays a snapped, axis-aligned device quad, as it only serves axis-aligned text.

- **D-65 — Curves are built for every glyph when Content defines it; ladder sets are filled when
  text starts to glide or a view starts to scale** (reading of C6.5). The curve path is the
  fallback that can draw any glyph (T2), including one whose raster has not arrived, so its data
  must exist before the glyph is first drawn; a glyph costs 20–50 µs of worker time once. Ladder
  requests come from `ensure_item_text` when a row gets `GLIDE` (labels at `px_per_logical`, Live
  text at the view's scale), and per view when its zoom enters a new half-octave while `SCALING`.
  A placement drawn while a glyph's curves or raster were on their way is damaged when they land.

- **D-66 — Frames count their fragment-shader invocations when the device has pipeline
  statistics** (measurement). P0's decision rule for the text paths is per fragment, and the three
  paths cover glyphs with quads of different sizes; a pipeline-statistics query around the output
  pass gives the exact count per frame (`FrameRec::fragments`).

- **D-67 — Program textures are one array binding of 256 sampled images, indexed per prim**
  (reading of 02d §9.1 `TextureTable`). Index 0 is an empty texture and every unused element names
  it, so the set is always fully valid without partially-bound descriptors; a new texture marks the
  set stale and the next frame writes a fresh one (D-04), a dropped one is retired with that set.
  The fragment stage indexes with a flat varying (non-uniform indexing, which the device must
  have). The surface record (`SurfaceGpu`) names the texture; latching a buffer is one write to it.

- **D-68 — Every frame takes the dmabufs it samples from the foreign queue family and gives them
  back** (precision of C7). The latched dmabufs of all surfaces are acquired before the pass and
  released after it (the first acquisition from the import's initial state, later ones from
  `GENERAL`), so between frames the producer owns its buffers and a release after the frame's
  completion is exact. A handful of barriers per frame per window.

- **D-69 — A shared-memory window has its own texture; a worker copies damaged rows into the
  surface's upload buffer, the frame copies them on** (02d §9.2). The `wl_buffer` is released as
  soon as the rows are copied. The upload buffer is busy until the frame that read it completes;
  commits in between accumulate their damage and the newest buffer is copied when it comes back.
  First content and a new size copy the whole buffer whatever the damage says.

- **D-70 — Readiness fences join the epoll set; latching is compose step 4** (C7, K2). A pending
  buffer is never sampled before its fence signals and the Stage never waits for one. A commit
  replaced before it was latched is released at once and its feedback discarded. A surface that no
  output shows is latched as soon as it is ready (no frame can sample it).

- **D-71 — Damage of a commit: empty means no pixels changed** (agreed with the Compositor). A
  frame-callback or feedback-only commit, or a buffer whose program damaged nothing, redraws
  nothing: the outputs that show the surface compose at their next vblank only to latch, find no
  damage, and answer frame callbacks and presentation feedback at that vblank (flags `VSYNC`
  only). The whole buffer is an explicit `[0, 0, w, h]`.

- **D-72 — Hidden windows get no frame callbacks** (02d §9.2, D14). A window is "shown" on an
  output when a view of that output had it in its last rebuilt draw list.

- **D-73 — The protocol front end runs inside the Stage loop through `StageExtension`** (C1, `05n`
  §3 step 4). Its fds join the epoll set; it is dispatched after input and before transactions;
  surface events and program input are handed to it after each turn that produced some. Without a
  front end (`Stage::run`) they go to `StageStatus`, for tests and synthetic producers.

- **D-74 — The router of C12.2 is one pure type, used by the Stage and checked by a model test**
  (`input::route`). Keys follow the focus; a press goes to the region under the pointer and a focus
  change does not move it. Re-sent keys keep their times; repeats among them are dropped. `hold`
  holds 256 events; a full `hold` gives up waiting like the 50 ms deadline, which wakes the loop
  through the epoll timeout.

- **D-75 — The hit-map version of a press: the newest map whose turn is at most the output's
  flipped turn; before anything flipped, the oldest kept** (C12.3). The older map goes back to
  Content once every output has flipped past the newer one. Held-back geometry (C12.3 "which
  geometry") is not built yet: a press during a Stage-driven scroll or slide is tested at the
  current positions.

- **D-76 — Wheel zoom ×1.2 per step about the pointer, kept 250 ms; a press ends the keep**
  (`05u` #34). Over a region that scrolls, the nearest Stage-owned scroller that can still move takes
  the wheel (24 px per line, `Shift` horizontal) and it never turns into a zoom; over content that
  does not scroll, nothing happens.

- **D-77 — The focus slide is a critically damped spring, ω = 18.8 rad/s, evaluated in closed form
  per axis** (`05u` #35, `02f` §13.2). Most of the way in 200 ms, within half a device pixel by
  0.5 s. Only focus "with follow" slides (keyboard navigation, commands); click-to-focus does not
  move the camera. A user camera change (pan, wheel, `set_camera` from a gesture) releases the
  follow.

- **D-78 — The watchdog records each unit once, growing it while it runs; stacks are not captured**
  (`05n` §8). The Stage names its handlers (completed frames, flips, timers, input, program
  requests, transactions, compose, buffers ready); limits 4 ms (Stage) and 2 ms (Content); a unit
  over 50 ms is marked long. Capturing the thread's stack needs a signal handler and an unwinder:
  left out.

- **D-79 — `StageCtl::Key` keeps its fields; resolved keys are `StageCtl::KeyEvent`.** Other
  workstreams construct `Key { code, t_dev }`; changing its fields would break their builds.

- **D-80 — Cards are placed by arithmetic at once; the spring that slides them comes with the
  Stage animations** (`05y` §2–§4). `Spawn` makes a placement per row in the owner's workspace and
  answers `Spawned`; grid and group-band targets are recomputed when the arrangement, the order or
  a card's natural size changes (a taller card makes its line taller and the cards below move).
  A spawned card starts as an ordinary native item (`Configure`, then `Demand` as views see it).
  Not built yet: `SpawnMode` (cards appear at their targets), `Graph` arrangements (Dynamics
  bodies and links), `Areas`/`AreaOf`, the dormant cards' stored titles (`SetSummary`), and
  journalling of user changes to a card.

- **D-81 — The proof's synthetic program renders on its own Vulkan device in the driver thread**
  (C7 proof). Three 480 × 270 dmabufs with the device's single-plane modifier; a frame every 60 Hz
  period when a buffer has been released, committed with the SYNC_FD of its submission; a slow
  variant adds 1,500 full clears (about 15 ms of GPU work per frame). The window shows its buffer
  1:1 beside H1's cards.

- **D-82 — The text paths measured on the reference GPU: the C6 policy stands, the ladder stays**
  (P0's decision rule; supersedes D-12, whose stopgap is gone since the ladder and curve paths
  exist). Text-dense pan (zoom 0.42, three body lines: about 1 M text fragments per frame), each
  path forced, against no text. Intel Iris Xe (TGL GT2), 24 November 10:42–10:49, the owner's
  desktop in use: load average 6.1, the owner's Lince at 190–215 % of a core, Firefox open,
  package 74–100 °C (median 84–94), CPU about 2.96 GHz. Three repetitions each; medians [min–max].

  | Back to back (1000 Hz, 3 processes) | GPU ms per frame | Fragments per frame | Text: ns per fragment | Text: G fragments/s |
  | --- | --- | --- | --- | --- |
  | none | 1.448 [1.300–1.525] | 3.746 M | — | — |
  | exact | 1.788 [1.298–2.221] | 4.480 M | 0.46 | 2.2 |
  | ladder | 1.545 [1.403–1.797] | 5.005 M | 0.077 | 13 |
  | curve | 4.093 [4.057–4.126] | 4.745 M | 2.65 | 0.38 |

  Per fragment, curves cost 5.7× the exact atlas and 34× the ladder; per frame 7.8× and 27×.
  The GPU clock was not the same across the modes even back to back (sampled medians 250–500 MHz
  for the light modes, 900 MHz for curves), which biases the times against the atlas; normalised
  by the sampled clocks the exact-to-curve ratio is about 4.6×, the ladder's still above 20×. Paced
  at 60 Hz the clock follows the duty and per-fragment differences are not usable (the ladder came
  out "negative"); per frame, curves add about 3 ms at this density (5.2 ms against 2.2 ms).
  Decision by the rule: the atlas paths are at least 5× cheaper per fragment than curves (clearly
  for the ladder, at the threshold for exact), so text rests on the exact atlas, moves and scales
  on the ladder, and curves remain the fallback for glyphs without a raster and for transforms
  the atlas cannot serve. Curves at 0.38 G fragments/s are far below the 1 G/s that would make the
  ladder droppable (`04d` §8 item 2).

- **D-83 — A program beside H1: the Stage's frame work does not move; a program that saturates the
  GPU makes its frames late** (C7 proof; design issue raised). H1 at its overview, paced 60 Hz, the
  same conditions as D-82; a synthetic program on its own device at 60 Hz (D-81), every frame
  committed (901 per 15 s window, none skipped).

  | | On time | Stage compose p95 ms | Stage GPU p95 ms | Late frames |
  | --- | --- | --- | --- | --- |
  | H1 alone | 98.7 % [95.6–98.7] | 0.70 [0.69–0.86] | 3.88 [2.90–7.52] | 6 [6–20] |
  | beside a program | 95.0 % [95.0–99.1] | 0.71 [0.63–0.75] | 2.79 [2.77–4.01] | 19 [4–23] |
  | beside a slow program (≈15 ms GPU per frame) | 77.4 % [66.5–90.9] | 0.75 [0.72–0.99] | 1.30 [1.29–1.56] | 72 [40–78] |

  The Stage never waits for a program: its compose time is unchanged, and its own GPU time per
  frame even falls (the clock rises with the load). Lateness comes from GPU contention: a
  submission that occupies the GPU for 15 ms delays the Stage's frame behind it. The remedy is a
  higher GPU priority for the Stage's queue (`VK_EXT_global_priority`; high priority on i915
  needs `CAP_SYS_NICE`) — not built; raised with the round report.

- **D-84 — The Stage's queue asks for REALTIME, then HIGH, then MEDIUM global priority**
  (D-83's remedy, the coordinator's decision). With `VK_KHR_global_priority` (or the EXT) the
  device is created with `DeviceQueueGlobalPriorityCreateInfoKHR`; `VK_ERROR_NOT_PERMITTED` (and
  an initialisation failure) tries the next priority down, and without the extension the queue
  has the default. The granted priority is in `DeviceInfo::queue_priority`, the `StageReport` and
  every measurement record. On the reference machine today: "medium" (REALTIME and HIGH need
  `CAP_SYS_NICE` on i915, which the owner has not granted yet). A frame whose recording fails
  after its program-surface copies were recorded gives them back to the next frame.

## Round 3: Stage · shell (input, shell, cards)

- **DS-1 — The Stage's xkb state takes every key, and a nested host's parent stays
  authoritative over the modifiers** (reading of `02e` N3 and the Compositor's I-09). Every key
  (`Stage::raw_key`, by evdev code) is resolved with the state before it (keysym, text) and then
  taken by the state (`update_key`), so the masks after it travel with the event to Content and to
  programs. libxkbcommon advises against mixing `update_key` with `update_mask`; a nested host
  nevertheless applies the parent's `wl_keyboard.modifiers` over the state (`host_modifiers`):
  with the same keymap the prediction equals the parent's masks and the update changes nothing,
  and when they differ (a lock toggled while another client had focus, a layout switched by the
  parent's own binding) the parent wins, and a focused program hears it as
  `ProgramEv::Modifiers`. Losing the host keyboard releases every held key to whoever has focus,
  so no program keeps a key down.

- **DS-2 — Compose and key repeat live on the Stage, for native content only** (reading of R8 and
  `02e` §10.2; the wire contract of `UiEvent::Key`). A press bound to native focus feeds the
  locale's compose table (`LC_ALL`, `LC_CTYPE`, `LANG`); a sequence is reset whenever focus changes
  (the Stage's or Content's report), so it never straddles two targets. The key that cancels a
  sequence types nothing (libxkbcommon's advice). Repeat runs on the Stage's loop (its epoll
  timeout includes the next repeat) for native focus: 600 ms then 25 per second by default, the
  host's settings when it reports them (Niri: 300 ms, 35/s); a modifier press does not end the
  repeat of the held key. Programs repeat for themselves: a repeat is never sent to a program, nor
  re-delivered to one after a hand-off.

- **DS-3 — `ProgramEv` broke once, and cannot break again** (the coordinator's ruling). The enum
  and every variant are `#[non_exhaustive]`: `Key` gained `masks`, `Focus { gained, masks }`
  replaced `Focus(bool)`, `Axis { frame, local }` replaced `Wheel`, `Modifiers` is new. New events
  (touch, relative motion, gestures, the drag mode) and new fields are additions the glue absorbs
  with its wildcard arm and `..`. The Program's glue was patched in the same step, so the tree
  never stopped compiling.

- **DS-4 — A scroll frame is what the device reported; the Stage reads it by source**
  (`05d` §5, §9; the item's brief). `AxisFrame { source, delta (logical px), steps (v120/120),
  stop, inverted }` goes to a program 1:1. A native scroller moves 24 px per wheel line (`Shift`
  turning a vertical wheel horizontal) and by the delta itself for fingers and continuous sources,
  on both axes of one frame. The zoom takes ×1.2 per wheel step and, for sources without steps,
  per 15 logical px of delta (what the reference compositors report per notch, so a touchpad
  zooms in proportion, `05d` §5); fingers lifting end a started zoom's hold on the canvas. A
  frame with neither steps nor vertical delta does not zoom. `PointerCtl::Wheel { steps }` stays
  as the shorthand of a wheel frame of 15 px per step.

- **DS-5 — The nested host reads its own `wl_seat` on the toolkit's connection** (gap; the
  ordinary-window host's input). The toolkit hides the parent's keymap, modifier state and exact
  scroll frames, so the host binds the seat on an event queue of its own on the window's
  connection (through the tap's safe `connection()`, render's) with its own reader thread, as the
  tap does (D-24), and forwards keys, modifiers, repeat settings, the keymap text, and pointer
  motion, buttons and scroll frames (surface-local, scaled to device px) as `HostEvent`s.
  Millisecond event times are mapped onto `CLOCK_MONOTONIC` nanoseconds when they agree with it
  to within 10 s, else the time of reading stands in. Without a seat the toolkit's typed
  characters remain the stand-in.

- **DS-6 — A keymap is compiled on the Stage thread** (accepted cost). libxkbcommon objects
  cannot cross threads without `unsafe` outside the GPU layer, so the Stage compiles each keymap
  itself: the default one while it is built, the parent's when its host reports it. Measured
  against Niri's 37 KB keymap: 19.5 ms in a debug build under the desktop's load (a release build
  takes a fraction of that). It happens at start and when the layout configuration changes; the
  watchdog records it as an overrun of the "flips and host events" unit.

- **DS-7 — The wheel ends on the topmost item under the pointer; a region may ask for it**
  (fix, and the Boards porter's need S2). The wheel's hit test used to look for a scroll region
  through every row, so a wheel over a card scrolled a list lying under it. Now the topmost item
  that is not transparent at the point decides: a region of it that takes the wheel (scrolls, or
  carries the new `hit_flags::WHEEL`), else the press region that makes it opaque there, and the
  wheel ends on it. A `WHEEL` region gets the frame as an ordered `PointerKind::Wheel` for its node,
  with its binding generation and the point in its space (a calendar's months). Content moving
  the Stage's focused item (S1, the panel giving the keyboard back to the bell) needs nothing new:
  `Txn::focused` already does it, and the node inside stays Content's own state (C12.1).

- **DS-8 — The Stage saves the user's changes itself, through a `BatchSink`** (J-21, J-22; the
  ops agreed with the Program). `shell::saved` keeps the persistent ids the Program gives when it
  maps saved placements and workspaces, and at the end of a gesture that changed something pushes
  one `Batch` with a fresh undo group (a counter seeded with the wall-clock milliseconds, so groups
  never repeat across runs): a move is `SetPlacement { Pos }`; a resize `{ Natural }` then
  `{ Pos }`; a derived card's first change is `AddPlacement` of `Content::Member { owner, key,
  record: "" }` (the Program's sink fills the uid) at the card's pose and size, with the row's
  stored title and colour (rewritten from the wire's literal to the scene's `0xRRGGBBAA`), stacked
  `Above` the nearest saved placement below it in the Stage's order, else at the `Bottom`. A click
  that moved nothing saves nothing. The sink is pumped once per turn. The journal may refuse an op
  (an owner it does not know, a pid not in that workspace); later ops on a refused pid are
  refused in turn, which is harmless, so the Stage keeps the new pid regardless. `CardChange` and
  `take_card_changes` are gone. Turn, restack, pin and moves between workspaces will push
  `Orientation`, `Stack` and `Pin` when those gestures exist.

- **DS-9 — `Spawned` comes before the new cards' `Configure`** (fix; wire's order was right).
  `add_item` sent `Configure` at once, so a spawned card's came before `Spawned`. Spawn now makes
  its placements quietly, sends `Spawned`, places the cards, and then sends each new card's
  `Configure` at its target size (hidden cards included); `Demand` follows when views see them.

- **DS-10 — The graph arrangement runs through Dynamics** (`05g` §5–6, C13, `05y` §3; the
  contract of `lince_wire::dynamics`). World `w` is workspace `w`, made by the Stage with physics
  on when a graph owner first needs it (or by `set_world_settings`), and the workspace's dynamics
  state goes from Off to Settled so `DynEvent::Awake` brings frames. The owner's own Area (ids from
  2²⁰, clear of hand-chosen ones) is its box with the graph layout, unlimited reach and
  `own_cards_only`; every card names it as its body's `source`, with its Record. Content learns the
  Area through `UiEvent::AreaOf { key: 0 }`. `AfterPhysics` sends one `SettleBatch` (ticks 0 means
  the default 120, at most 600) and keeps the placements hidden until `DynEvent::Placed`, whose
  snapshot carries the settled poses. Other modes add the bodies at once. In both, cards start on
  a sunflower spiral around the owner, each with three times its box and clearance in area, so a
  settle never starts from a pile (gap: the design gives no start). The world's links are the union
  of its graph owners' edge sets, both ends bodies (R28). A natural size change resizes the box and
  the collider (neighbours move away by the growth, C13); despawn removes the body; leaving the
  graph removes the bodies and the Area and the new arrangement places the cards. Members are
  pinned bodies where the user put them (R27). Commands that do not fit Dynamics' ring of 64 are
  retried every millisecond until they do.

- **DS-11 — In a graph layout a drag holds the card; it does not save it** (reading of R27 and
  J-22: "moves *and pins* it"). The layout owns its cards' places, so a moved card that is not
  pinned has no place worth saving. A right drag (or any move gesture) holds the body in Dynamics
  (kinematic, pushing its neighbours, `05d` §4), the newest target sent at most once per Stage turn,
  and releases it into the layout with the drag's velocity; the Stage draws the card at the pointer
  (`Authority::Held`, which compose's sampling skips — render's part, `05g` §2). A derived card's
  move or resize in a graph creates no Member; a member's is saved like any placement's, and a
  resize reaches its collider. Pinning, when it exists, will be the gesture that saves a graph card.

- **DS-12 — Screen layers are overlay views** (the coordinator's choice for the bell, panels and
  toasts; `02e` §10.2 "screen-space layers first"). `add_overlay_view(output, workspace)` adds a
  view of kind `Overlay` above the views added before it: its camera puts one world unit on one
  logical px with the origin at the output's top-left, refitted on resize, and nothing moves it
  (pans, wheel zooms and focus slides act on canvas views only). Items placed in its workspace are
  ordinary placements in logical px — pinned to the screen by construction, with Content, hit
  maps, focus and saving unchanged. Hit testing walks an output's views top down: an overlay that
  shows no item at the point lets it through to the views below, a canvas view ends the walk at
  its background. Grabs keep the view they started in, so an overlay item moves in logical px
  whatever the canvas's zoom. Drawing no background and composing over the view below inside the
  same damage is render's part.

- **DS-13 — Areas inside an owner are Areas of its workspace's world; `InAreas` starts cards in
  them** (`05y` §3–4, the Kanban's columns; gaps filled). `ShellRequest::Areas` is replaced whole
  and kept by Content's key: an Area keeps its id while its key stays, a new one is announced with
  `AreaOf`, one that left is removed. The rectangle is in the owner's space; the right edge does not
  count as inside, so two columns never both hold a card on their shared edge; `sort` passes on;
  `attract` is the product's default group attraction, 100 units/s² by the simple law (the wire
  carries only the switch). The Areas, a graph owner's own Area and its arranged cards follow the
  owner when the user moves or resizes it. `SpawnMode::InAreas` starts a graph owner's new card at
  the centre of one of the named Areas (all of the owner's when none is named), the same one for
  the same Record (a hash of its key), spread on a small spiral there; a grid or groups owner keeps
  placing its cards by arithmetic. `SetSummary` updates a card's stored title (the Member
  placement's summary when it is saved) and its proxy colour at once; drawing a dormant card's
  title without Content is not built.

- **DS-14 — A program's drag, pointer constraints, touch and touchpad gestures** (`02e` §10.2,
  §10.6; `05d` §10–12; the Compositor's I-04; the coordinator's drag mode). While the glue says a
  program's drag is active (`set_program_drag`), every pointer motion and the release go to it as
  `DragMotion` / `DragRelease { over, local, world, output }` — the window under the pointer or
  none (`window` is then `NO_WINDOW`), and the canvas view's world point for a drop there — with no
  native hover, press, wheel or gesture; the release ends the mode; `Escape` becomes `DragCancel`
  and goes nowhere else; a touch moves and drops it as well. Relative device motion
  (`PointerCtl::Relative`) reaches the window with the pointer as `RelativeMotion` (the Compositor
  serves it to programs that asked); under that window's lock the cursor stays where it is, under
  its confinement the new point is clamped into the region in the window's space (nearest point,
  half a unit inside). A touch point that goes down on a window is that window's until it lifts
  (down and up ordered like buttons, motion not; `TouchFrame` per window after a set), one on a
  native control presses it with `PointerSource::Touch(id)`, one on the canvas is ignored for now
  (touch panning is not built). Three- and four-finger swipes are the Stage's and go nowhere yet;
  other gestures go to the window under the pointer at their start; a pinch over the canvas
  background zooms it about the pointer by the gesture's scale.

- **DS-15 — Chrome's rules for shell items** (the coordinator's list of 24 November; `05ac`,
  `05m` §10). `Cover` keeps an item's box equal to the output's usable rectangle (`set_usable`,
  the whole output until bars report one) or the whole output, refitted on resize with the
  `Configure` a size change brings. `Visible::{Always, EditMode, Shown}` flips the placement's
  hidden flag in the turn the cause changes. `SetEditMode` sets the pointer mode, flips the
  edit-mode items, and answers `UiEvent::Mode`; while it is on, camera-follow centres the item in
  what the 420 px edit panel (at most the usable width) leaves on the right. Items stack by layer
  inside their workspace (above every item of a lower or equal layer). `Popup` places an item
  against a control named as its hit region names it (inner slot and rectangle) with Chrome's
  `place_popup`, mirrored in `lince_wire::screen` with its tests, and re-places it each turn the
  control moved; `ClosePopup` hides it; a press outside every open popup and their anchors closes
  them all with `PopupDismissed` and then goes on to what it hit. `Dismiss` hides an item and gives
  focus back to the target before the Stage's last focus change; `Modal` and `CaptureKeys` route
  keys to their item ahead of the focus (capture first). Shared command ids
  (`screen::command`), `UiEvent::DeleteRequest`, `hit_flags::TOOLTIP` and `UiEvent::Tooltip` are
  in wire; the Stage does not send tooltips or reveal the corner toolbar yet, and items Content
  declares itself need ids the Stage can index (proposed: a block of ids granted at start).

- **DS-16 — The edit panel lies at the left; camera-follow centres in what it leaves, on both
  axes, every frame** (correction of DS-15; `05am` edit-panel-geometry, `05m` §4, §11). The
  owner's written requirement puts the panel flush against the left edge of the usable rectangle,
  420 px wide or the whole usable width where that is narrower, so `work_rect(output)` — the
  rectangle tiling and camera-follow use — shrinks from the left; the viewport and covering
  elements keep the whole usable rectangle. Camera-follow aims the camera at the item's centre
  plus the offset that shows it at the centre of the work rectangle cut to the view (x and y, so
  a bar at the top counts too; nothing left of it: the view's centre), recomputed every frame,
  so the follow slides when the edit mode, a usable rectangle or the zoom changes. The old
  right-hand shift was lost after the first frame (the slide retracked to the bare item centre).
  Tiling is not built on the Stage yet; it will use the same rectangle.

- **DS-17 — Elements Content declares itself take ids the Stage granted ahead of time**
  (`05d` §7, C12.2; the coordinator's item). A popup, a toast or a tooltip is built in the handler
  that opens it, so the next key finds its rows; Content cannot wait for a placement. The Stage
  sends `UiEvent::ItemBlock { first, count }` (64 ids, slots made without placements, their row
  `NO_ROW`, so `item_row` says none) when its loop first runs, and again whenever no more than half
  a block of the ids granted so far is undeclared. `ShellRequest::Declare { item, workspace,
  pose, size, layer }` makes the placement at once — shell requests are applied before the
  transaction's item updates, so the same transaction carries its content, hit map and the
  requests that pin, anchor or show it; its size serial is 1 and no `Configure` comes for it.
  Placement rows are not recycled, so declaring a declared id again places the same element anew
  (moved between workspaces if needed, resized, restacked, shown): Content keeps closed popups'
  ids for the next ones instead of spending a row per popup. A never-granted id is ignored.

- **DS-18 — Pinned to the screen is a placement property; each output's screen layer shows the
  pinned elements of the workspace its canvas shows** (`05u` #38: no separate class of interface
  elements; `05m` §10–11). Any placement — card, component, program window — can be pinned
  (`ShellRequest::Pin`, `Stage::set_item_pin` / `set_window_pin`), fill the usable rectangle or
  the output (`Fill`), take a stacking layer (`Layer`; the `screen::layer` values are only
  defaults), be shown always, in edit mode, on demand or revealed on hover, or be a popup
  anchored to a control; all are keyed by the placement row. The Stage keeps a canvas workspace's
  pinned elements in a companion workspace it makes when the first one is pinned (or the one
  `add_overlay_view` names), shown by an overlay view on every output whose canvas shows the
  workspace: the canvas's own streams (edges, proxies, marks) never mix screen and world
  coordinates, and the draw path is unchanged. A pin (`ScreenPin { anchor, offset, scale }`,
  the scene's `Pin` as agreed with the Program) puts the point at fraction `anchor` of the box at
  fraction `anchor` of the usable rectangle plus `offset`, so a corner control keeps its corner on
  any screen; pinned elements are placed again when the output or its usable rectangle changes.
  Unpinning puts the element back on the canvas at the world point under where it shows, scale 1.
  A popup moves into the screen that shows its control. A gesture that moves or resizes a pinned
  element keeps its pin's anchor and takes the new offset, and the Stage saves the scene's `Pin`
  (J-23, 25 November): a move is `SetPlacement { Pin }`, a resize `{ Natural }` then `{ Pin }`, a
  gesture that left the pin as it was saves no pin; a pinned element's `pos` is never written
  (test: `cards_null`'s pinned element). Requests from Content are applied, not
  saved: an element's UI saves the scene op itself. **Known limit:** a workspace shown on two
  outputs at once places its pinned elements for the first of them; the later fix is render's
  per-view placement of pinned rows on the GPU (`05m` §11, "a fraction of the view, resolved on the
  GPU").

- **DS-19 — Revealed on hover; focus given back by the element that took it** (`05ac` §9, parity
  CC4–CC7; `05d` §7). `Reveal { item, trigger, hide_ms }` replaces an element's `Visible` rule
  (and a `Visible` replaces it): the element is shown while the pointer's topmost element is the
  trigger or the element itself, `hide_ms` after it leaves both (a deadline in the loop's epoll
  timeout), and all the while edit mode is on or the keyboard is on either; hidden, it is not hit,
  so it cannot be clicked (CC7). A trigger the Stage does not know never reveals. Every element
  remembers the target it took the keyboard from — whether the Stage moved focus (a click, a
  binding) or Content did (`Txn::focused`, a `FocusChange` to an item) — and `Dismiss` gives the
  keyboard back there, passing over targets that are hidden by now; the single "focus before"
  of DS-15 returned the wrong target when Content had moved focus.

- **DS-20 — The physical session's host events, additive** (the KMS host's proposals P-1–P-10,
  `crates/host-drm/DECISIONS.md`; C10, C12.4). Every host event goes through one function,
  `Stage::host_event` (`StageCtl::Host` plays one in tests); an event naming an output the Stage
  does not have is ignored. **P-1** `Presentable`: while an output cannot present, its clock is
  disarmed and nothing arms it — `arm_dirty` skips it and a last flip does not re-arm it — so it
  wakes nothing per period; its damage is kept, and when it can present again all of it is
  redrawn. **P-2** `OutputChanged`: the description is read again; the clock takes the period,
  latency, phase and "at once when idle", the governor starts afresh on a new period, the views
  take a new scale and label context, a new size goes the resize's way, and all of it is redrawn.
  **P-3** `Session { active: false }`: a move or resize ends where it is (and is saved), a native
  press or tool press is cancelled, a program gets its button back, a program's drag is
  cancelled, touch points are cancelled, hover leaves, revealed elements start hiding; the host
  releases keys and buttons itself. **P-4** `Touch`/`TouchFrame` reach `Stage::touch`.
  **P-5** `Tablet`: a tip pressed on a native control presses it with `PointerSource::Tablet` and
  a pen sample in the region's node space; its motion while down reaches that control, batched as
  `PenSamples` once per Stage turn in a `WANTS_SAMPLES` region and as `Motion` with the sample
  elsewhere; on a program window the tip is the left button until programs get tablet events;
  on the canvas nothing yet; leaving proximity lifts a tip that was down. **P-6** the cursor:
  `Host::present_cursor` and `CursorUpdate::{Hide, Image}`; the Stage keeps what each output's
  cursor plane was told and answers `take_cursor_update(o)` with an image when the shape under the
  pointer changed (from `set_cursor_image`, the Program's theme; else the host's arrow), a move,
  or a hide on the outputs the pointer is not on and while the session is inactive; locks and
  confinement already hold the Stage's pointer. **Deviation:** `Image` carries the position, so a
  change of shape and a move are one commit. Arming cursor-only commits from the clock and passing
  the update with each frame are render's part (`present/`, compose). **P-7** `switch_session`,
  **P-8** the LEDs follow the xkb lock state after every key, modifier event and keymap,
  **P-9** an idle clock takes `vblank_time` as its phase before it arms, **P-10** `Lid` is kept
  for the Program (`lid_closed`).

- **DS-21 — Held-back geometry: a press reads what its output shows** (C12.3 "which geometry",
  `05d` §8; supersedes D-75's "not built yet"). Before the Stage changes hit geometry it records the
  old value per output that shows it (`input::held`): a placement it moves or resizes (`move_item`,
  `resize_item`, windows; not the one the pointer drags), a scroll offset (the wheel, and
  Content's `Scroll`, `ScrollAdjust`, `ScrollStickEnd`, `ScrollTo` patches, which come with the
  map of their turn), a camera (`set_camera`, the wheel's zoom, a pinch, the focus slide; not a
  pan the pointer drives). A change is tagged with the newest composed frame's serial: the next
  frame carries it, so a flip of a greater serial drops it. Each output keeps at most eight epochs
  (an output that stops flipping must not grow; the newest absorbs later changes). Presses —
  pointer, touch down, a tool's tip — are resolved against those values: the view's shown camera,
  a moved placement's shown bounds and frame, and shown scroll offsets by moving the item-space
  point by `old − now` in each held scroller's parent space, outermost first, before the region's
  node mapping. Hover, the wheel and drop targets keep the current geometry. **Not held back:**
  visibility and stacking (the view's visible list of its last compose stands), and Dynamics
  poses sampled at compose until render's sampling loop calls `hold_back_row` before it writes a
  pose (asked). Clients and tests that press right after moving the camera or scrolling now find
  what the screen showed until the frame flips; tests wait for it (`settle`).

- **DS-22 — Demand during motion: nearest first, Live only at rest and inside the core** (Content's
  requests for a moving 1,000-card layout; C3 `demand`). Each view pass sends its demand changes
  sorted by the distance of the row's centre from the camera's centre, nearest first, so Content,
  which builds a pass's Live demands in the order given, builds the nearest first. A row is not
  promoted to Live while its layout moves it (its root carries `GLIDE`: physics or a spring,
  until it has been still for 150 ms) nor while it lies outside the core — the viewport grown by
  half the fat margin; it asks for its summary meanwhile. A row that has Live keeps it anywhere in
  the fat bounds while its scale stays above the lower threshold (the existing 0.8 hysteresis), so
  cards sweeping past the edges or through the view are neither promoted nor released. When
  `GLIDE` clears, the Stage marks the row's workspace as changed, so the next frame's view pass
  promotes the rows that came to rest in view. Under `GlidePolicy::Snap` rows carry no `GLIDE`
  and only the core rule applies.

- **DS-23 — Input-to-frame latency is traced per input and split by stage** (`02f` Part 17's
  causality; the owner's priority; `input::latency`). Every input with a visible reaction is
  traced: a pan, a drag or a wheel step (the Stage's reaction alone: its first frame is the first
  latched after the reaction was applied), a press on a native control or a key for native content
  (Content's answer: its first frame is the first whose transactions cover the input's sequence).
  The split joins the trace with the output's frame records: device → Stage, Stage → Content →
  back (until the covering transaction is applied), the wait for the latch, compose (latch to
  submit) and submit → flip. Measured on the null host at 60 Hz (`tests/latency_null.rs`, ignored;
  24 November 22:10–22:11, three runs; not quiet: another workstream's engine build at 520 % CPU,
  load average 10.8–11.1, the owner's Lince at 168 %, package 93 °C, CPU 2.9 GHz), medians of the
  three runs' medians [range], µs:

  | | device → Stage | Stage → Content → back | wait for the latch | compose | submit → flip | total (p95) |
  | --- | --- | --- | --- | --- | --- | --- |
  | pan (600 moves) | 22 [19–23] | — | 8,789 [8,528–8,793] | 53 [49–54] | 1,424 [1,420–1,425] | 10,245 [10,165–10,277] (17,566) |
  | press (100) | 57 [56–60] | 183 [175–185] | 8,958 [8,865–9,143] | 75 [75–76] | 1,371 [1,366–1,379] | 12,674 [11,439–13,097] (28,020) |
  | key (100) | 63 [63–63] | 759 [710–763] | 9,338 [9,137–10,359] | 77 [76–79] | 1,359 [1,354–1,364] | 10,903 [10,840–11,666] (18,781) |

  Reading: the Stage's own share (reading, routing, composing) is under 0.15 ms and Content's
  round trip 0.2–0.8 ms with the stand-in (the key re-shapes its label); the wait for the latch is
  half a period on average, and submit → flip is the lead at its minimum (1.5 ms). What is left is
  the refresh: only a variable refresh rate (flip when ready), a higher refresh or a shorter lead
  takes it down — the clock's and the KMS host's levers, not the shell's. Under this load the
  p95 of device → Stage (0.3–3 ms) and of a press's submit → flip (one period, about 5 % of
  presses) show the threads being descheduled; a quiet measurement and the GPU hosts (render's
  proof) come next. The stand-in Content now answers a press with a pressed look and publishes a
  hit region over each summary, so the press path can be measured.

  **On the GPU hosts** (25 November 21:40–21:44, under the measuring lock, quiet; `stage-proof`
  release built from the tree at dd8e5e47 with render's uncommitted work; 60 Hz: the headless
  host's 1920 × 1080 output, and the nested host's window in Niri on a 60 Hz monitor; H1's scene,
  one output; pans dragged with the pointer at 500 Hz, keys typed into a label, zoom by wheel
  steps; three runs each, medians of the runs' medians [range], µs; load average 7.3 at the start
  and 1.7 at the end; CPU 1.8 GHz mean, powersave; GPU busy 9 % at the start and 53 % at the end,
  the owner's video; package 88 °C at the start, 57 °C mean during the runs):

  | | wait for the latch | compose | submit → flip | total (p95) |
  | --- | --- | --- | --- | --- |
  | headless, pan (4,001 moves) | 8,455 [8,404–8,532] | 391 [388–394] | 6,392 [5,601–7,131] | 15,713 [14,294–16,009] (23,824) |
  | headless, key (97) | 7,823 [6,628–7,979] | 326 [324–326] | 3,255 [2,114–3,620] | 11,247 [10,510–11,646] (19,892) |
  | headless, wheel (96 steps) | 8,454 [7,528–8,889] | 455 [404–499] | 6,084 [6,045–9,366] | 16,005 [15,043–18,562] (24,951) |
  | nested, pan | 8,358 [8,284–8,382] | 353 [270–378] | 6,799 [6,048–7,202] | 15,352 [14,964–15,591] (23,405) |
  | nested, key | 13 [10–15] | 314 [308–334] | 3,367 [1,708–5,602] | 4,013 [2,333–6,411] (10,431) |
  | nested, wheel | 20 [17–20] | 505 [486–515] | 3,502 [3,498–3,814] | 4,162 [4,115–4,415] (12,338) |

  A key's device → Stage was 46–68 µs and its Content round trip (the stand-in re-shaping its
  label) 124–127 µs; the proof stamps its pointer events as they arrive, so theirs reads 0. Every
  traced input was shown. Reading:
  - The wait for the latch is half a period on average, as on the null host.
  - A frame that redraws the whole output (a pan, a zoom step) is latched 6.4–6.8 ms before its
    flip, a partial one (a key) 3.3 ms: the lead allows for the GPU's p95 of its class (D-47,
    DR-23), and H1's full frames at 60 Hz run at a low GPU clock. Leading pans by their predicted
    GPU time is the lever (render's next steps).
  - On the nested host a key or a wheel step after idle is composed at once (D-48): 4 ms to the
    host's latch, and Niri shows it at its next vblank, up to one more period (the host latency
    `present_latency_ns` counts). Continuous input (a pan) keeps the late latch and matches the
    headless host.
  - A press needs a proof scenario (not built); the null host's figure stands.

- **DS-24 — Readability is a matter of scale, not of size** (fix; C3 `classify`; found by the
  Elements workstream: a 22 × 22 corner mark pinned to the screen stayed a proxy, got no hit map,
  and its toolbar's reveal never fired). `classify` returned a proxy for any box under
  40 × 14 logical px before it looked at `MUST_BE_LIVE` or at the content scale. Now a must-be-live
  element is Live; an element whose content scale reaches the Live threshold (0.45, hysteresis
  0.8) is Live whatever its size — a small button at zoom 1, every element pinned to the screen at
  scale 1; only below that scale does a box need room for a label (40 × 14, hysteresis 0.8) to be
  a summary, and with less it is a proxy.

- **DS-25 — The canvas corner controls' camera actions, and the zoom Content shows** (`05ac` §9,
  parity CC14–CC21; Chrome's request through the coordinator). `ShellRequest::Camera { output,
  op }` acts on the output's topmost canvas view at once — not on the focus slide's spring — as a
  user camera change (it ends a follow). `Recenter`: the centre to the canvas origin, the zoom
  kept (CC15). `Zoom(f)`: the zoom times `f` about the view's centre, between 0.0001 and 3 (CC16;
  the buttons send 1.2 and 1/1.2). `ZoomTo(z)`: an absolute zoom (a lesson's 80 %). `ResetZoom`:
  1 (CC17). `BringHere`: every element of the canvas's workspace — not an owner's card, which
  follows its owner, nothing hidden or without a size — on the product's square grid, spaced at the
  largest side plus 24, the slots nearest the centre first (ties by row, then column), taken in
  the order the elements were made, the arrangement centred on the view's centre (CC19–CC21;
  `05ac` §9's "a circle" is the product's grid of nearest slots); an owner moved brings its Areas
  and cards; the camera does not move; the moves are one batch and one undo group (the saving now
  gathers several placements' operations into one batch). `UiEvent::CanvasZoom { output, zoom }`
  reports the canvas zoom at start and whenever it changes, newest only, at most once per turn,
  for the zoom percentage (CC17). **Deviation from the shape first proposed:** `Recenter` goes to
  the origin and `BringHere` gathers the workspace, as `05ac` §9 and Chrome's parity list say;
  `Zoom` is the buttons' factor and `ZoomTo` the absolute zoom. **Refined (`05u` #38: an element
  does not know its output):** the request names an element — `Camera { item, op }` acts on the
  canvas that shows the element's workspace, or the canvas under the screen it is pinned to — and
  the report names the canvas workspace: `CanvasZoom { workspace, output, zoom }`, sent again
  when an output's canvas shows another workspace. The Program keeps `Stage::camera_op(output,
  op)`.

- **DS-26 — A region is hit only where its clip shows it** (fix; found by the Elements workstream:
  in edit mode a press on the toolbar's "Done editing" toggle landed on an edit-panel control
  scrolled below the panel's viewport, breaking `05am` edit-panel-geometry's "keeping those
  controls visible and usable" on the real Stage). The Stage's region lookup (`region_at`, which
  maps through scroll offsets and held-back values itself) had left out `HitMap::lookup`'s clip
  test. The Stage now keeps every clip Content declares (`PropPatch::AddClip`: node, rectangle,
  radii) and tests a region's clip and those of every region enclosing it (`HitRegion::parent`) in
  the clip node's space, rounded corners included, for presses, hover and the wheel; a region
  clipped away lets the point through to what lies below, in its item or under it.

- **DS-27 — Demand is sent again when the scale moves at the same level** (Content's request, for
  pictures: it learns an item's scale only from `Demand`, so zooming within Live never asked for a
  sharper picture). A view reports a row again at the same level when its content scale moved by
  a factor of 1.25 or more since the last report, or across a power of two by more than 3.5 %
  (`shell::view::rescaled`; a scale hovering at a boundary does not flap); the change carries
  `DemandChange::rescale`. Compose's demand loop forwards a change only when the coalesced level
  differs; forwarding a `rescale` too is render's one-line part (sent through the coordinator).

- **DS-28 — An item without a hit map is opaque over its box** (the Program's finding: at the
  overview the cards are not built, have no map, and a press fell through them to a pan, so a card
  could not be picked up — H1's drag needs it). A native item whose content has published no map
  is hit over its whole box as its body (`region: None`, node 0): it can be pressed, moved and
  resized. Only an item whose own map leaves an area without a region lets points through there; an
  element that must never take the pointer publishes an empty map. The wheel passes over an item
  with no map, so the canvas still zooms over a field of unbuilt cards (H3). **Extended**
  (Content's request: a card built once and then released publishes an empty map, which left it
  transparent, so a card once Live could not be picked up at the overview while a never-built one
  could): an item its view draws below Live is its body too, since the view draws its summary or
  proxy and none of its controls. It is hit with `region: None` wherever its last map takes the
  pointer, and over its whole box when that map is empty or absent; the wheel passes over it. A
  frame stays a frame (an Area's band keeps its interior to the canvas, so a pan inside a relation
  Area at the overview still pans), and a map of `PASS` regions only stays transparent. Content
  needs no marker for an unbuilt item.

- **DS-29 — In edit mode a control keeps its press; `Mod` + drag moves anything** (Elements'
  finding: the edit panel and the toolbar are ordinary elements, `05u` #38, and edit mode turned
  every left press on an element into a move, so the panel's own buttons could not be pressed on
  the real Stage). One rule for every element, with no class or placement distinction: in edit
  mode a press on a control region (`CLICK`, `TEXT` or `FOCUSABLE`) reaches the control, also
  inside the 12 px edge zone; a press anywhere else on the element — its body region, its title,
  space it owns, or the box of an element with no map yet (DS-28) — moves it, and at its edges
  resizes it. The pointer-move binding (`Mod` + left / right drag) moves or resizes any element
  or window in both modes, whatever is under the pointer. Outside edit mode nothing changes. A
  program's window shows the Stage no regions, so all of its surface is its program's: a plain
  press reaches the program in both modes, and `Mod` + drag moves it.

- **DS-30 — An overrun says where the time went** (the Program's stalls of 0.6–1.9 s in H3, whose
  frames recorded at most 18 ms of Stage CPU: the name of the handler alone could not tell work
  from waiting). The heartbeat keeps its thread's kernel id; while a unit is over its limit the
  watchdog reads `/proc/self/task/<tid>/{schedstat,stat}` at each look and records, between the
  first and the last sighting, the CPU time, the run-queue wait, the rest as blocked, and the
  major page faults; and what the thread was doing at each look — `running`, or `<state> <kernel
  wait function> syscall <name>`, at most six kinds, most seen first. A wait in `futex` is a lock
  (on the compose path only the queue lock, shared with the present thread), in `ioctl` or
  `ppoll` a GPU fence, state `D` with major faults the disk. The thread's stack is still not
  captured; these reads cost nothing until a unit overruns.

- **DS-31 — Demand says whether it comes from motion** (Content's request: it dwells before
  building Live content only while things move). `UiEvent::Demand` carries `moving`: the change
  comes from motion in the frame that produced it — the view's camera moved since its last
  classification (a pan, a zoom, a glide) with the same workspace and output rectangle, or the
  row's placement did (its layout or physics glides it, `GLIDE`, or it is not where this view last
  saw it). It is false for a reveal or a visibility change, a workspace switch, a pin, a newly
  declared element, an output resize, and a row shown again where it was. Each view keeps where it
  last saw each row and the workspace, rectangle and camera of its last classification. Spatial
  views say `false` for now (render's, when their camera reports motion).

- **DS-32 — Tooltips: the Stage tells, Content shows, the Stage places and hides** (`05ac` §5,
  Chrome's parity TT9–TT19). Entering a `TOOLTIP` region sends `UiEvent::Tooltip { on: true }` at
  once (any delay is Content's) and leaving it `on: false`. Content answers with
  `ShellRequest::Tooltip { item, anchor, node, slot, rect, size, anchored }`: the element moves
  to the screen layer of the output that shows the control, in the tooltip layer, centred on the
  control 8 px above it by `screen::place_tooltip` (below it when it would come within 4 px of
  the top, unless anchored; kept 4 px inside the edges), and follows the control every turn. It
  hides, and Content hears `on: false`, on any press, when the pointer leaves the control, when the
  control's element hides, and 10 s after it showed unless anchored; after a press or the time
  running out it comes back only once the pointer has left and returned. A tooltip element
  publishes no regions. A tooltip for keyboard focus is Content's call (`by_keyboard`).

- **DS-33 — A value control is dragged by the Stage** (`hit_flags::VALUE`,
  `HitMap::with_values`, `UiEvent::Value`; Chrome's sliders and colour squares). A value region is
  a track, and its map's `ValueTrack` names the control, the axes the value follows, the thumb's
  inner node with its translation at fractions 0 and 1, and the steps. A press on it is the
  Stage's: the value jumps to the pointer, the Stage moves the thumb itself (the inner node's
  local translation) in the frame the pointer moves, with no round trip through Content, and
  Content gets `Value { phase: Begin }` at the press, `Move` with the newest fraction at most once
  per turn, and `End` at the release or when the session goes away. Fractions are clamped to
  0–1 and rounded to the steps; Content acts only if the node still exists with `bind_gen`
  (C12.3).

- **DS-34 — Frame callbacks for Content's items: answered at once when the output has not
  answered the item for its newest vblank, else at its next presented vblank; held while no output
  shows the item at Live** (Content's request for the terminal, `02c` §7.2 "at most once per frame
  tick while Live"; `02f` U1–U2; the native counterpart of a window's frame callback, D-71, D-72).
  `ShellRequest::FrameRequest { item }` is answered by `UiEvent::Frame { item, output, time,
  interval }`; `shell::frames`.
  - **Shown:** an output shows an item when it can present (P-1), the placement is not hidden, and
    a view of the output listed the row at Live and not occluded when it last classified its rows.
    The list includes the fat margin around the viewport, as for windows (D-72), so a terminal
    about to scroll in is current when it does.
  - **At once:** a request for an item an output shows is answered in the turn it arrives when that
    output has not answered the item for its newest vblank; `time` is that vblank. Reading: the
    design's frame tick bounds the rate, not the moment. Telling Content only at the next vblank
    would put what it draws a whole period later: a terminal echoing a key on an idle output would
    show it about 1.5 periods after the echo instead of 0.5 on average.
  - **Otherwise** the request waits for that output's next presented vblank: a flip (`time` is the
    flip), or the vblank its clock composed for and found nothing new to draw (`time` is that
    vblank, the window rule D-71). An idle output that shows the item is armed for it with nothing
    damaged, for a vblank the item may be answered for, and latched late, never at once: a nested
    host composes the first frame after idle at once (D-48), which would name a vblank still ahead
    and let the answers run ahead of the display.
  - **Rate:** an answer names a vblank, and the item's next answer names one at least half a period
    later. A terminal flooded with output (an answer, then a request at once) is answered once per
    vblank, by vblanks that draw nothing unless its own transaction damaged them.
  - **Requests:** a second request before the answer is the same request. After the answer a
    request is a new one, even one Content sent before it read the answer; that one gets a second
    answer at a later vblank (the Stage cannot tell the two apart; the cost is one idle read). A
    request for an item with no placement is dropped, and so is that of a card despawned while it
    waits.
  - **Hooks** in files the shell does not own, one line each: the request in `apply_txn`; the flip
    in `on_flip`, a discarded one included, so that a held request never waits on a frame the host
    dropped; and in compose's path for a vblank with nothing to draw, after its timer is set,
    because a tick may arm the clock again (render's file).
  - **Cost:** nothing while no request is pending (one test per flip); per pending request and
    presented vblank, a scan of the visible rows of that output's views of the item's workspace.
  - Tests: `tests/frames_null.rs` (an idle terminal costs nothing, and its answer composes nothing;
    held out of view, below Live, hidden and occluded, then answered by the frame that shows it; a
    flood answered once per vblank, on the vblank grid, with nothing drawn; dropped for an item
    without a placement and for a despawned card); unit tests in `shell::frames`.

- **DS-35 — The selection, its smallest part: a press selects in edit mode, `Delete` asks to
  remove it** (`05al` §1–§3, `05ac` §6; the coordinator's order: removing the owner's default
  elements needs it first). The Stage keeps the selected rows in order with a bit per row
  (`shell::select`); no element knows it is selected, and Content hears the list
  (`UiEvent::Selection`, new) for the edit panel.
  - **Edit mode:** a left press that moves or resizes an element (its body or an edge, not one of
    its controls: DS-29) selects it unless it is selected already (`05al` §1: the drag that follows
    then moves the selection, when moving many is built). **Gap:** a click on the canvas
    background (released within 4 px) clears the selection; `05al` gives no rule for edit mode,
    and a click on empty canvas that kept a selection would leave no way to clear it with the
    pointer.
  - **Normal mode:** a left press on the canvas clears the selection (`05al` §1). **Reading:** not
    a press on an element pinned to the screen — a toolbar's button or the edit panel acts on the
    selection, and clearing it first would leave the button nothing to act on.
  - **Both modes:** a `Ctrl` + right click selects the element under the pointer or, over the
    background, clears the selection (`05al` §1). Starting a selection clears the keyboard focus.
    The live rectangle is not built: a drag of `Ctrl` + right does nothing yet.
  - **Keys:** the Stage now has the binding table of step 4 of the key order (`input::bindings`,
    `02e` §10.2): a chord (Shift, Ctrl, Alt, logo; locks do not count) to a command of
    `screen::command`. By default `Delete` and the keypad's `Delete` run `DELETE_SELECTION`, which
    sends `UiEvent::DeleteRequest` with the selected items (the delete dialog of the Elements
    workstream asks), and nothing when none is selected; `Escape` clears a selection. **Reading:**
    the table is consulted only while nothing else would take the key — no capture, no modal, no
    keyboard focus, no program's drag — so a field types its own `Delete` and `Escape`; selecting
    clears the focus, so the key after a selection reaches the binding. `Stage::set_binding`
    rebinds (the shortcut editor's table later); `ShellRequest::Command` (new) runs a Stage
    command for a button or the palette.
  - **Limits:** a program window can be selected (Mod + drag in edit mode) but is listed in
    neither `Selection` nor `DeleteRequest`, which name items only. Not built: groups and
    companions, the live rectangle, outlines in the marks stream (render's stream encoding),
    moving and resizing the selection together, 3D.
  - Tests: `tests/select_null.rs` (a press selects in edit mode, a control keeps its press,
    `Delete` asks, nothing selected asks nothing, `Escape` clears, the command; a field types its
    own `Delete`; `Ctrl` + right click; normal mode clears, the pinned toolbar does not); unit tests
    in `shell::select` and `input::bindings`.

- **DS-36 — A removed element is hidden for good, and its removal is one saved batch**
  (`ShellRequest::Remove { items }`, new; the coordinator's item for the owner's "pinned to the
  screen, removable, customisable" defaults; J-21, J-23). Content frees its own rows and tells the
  Stage; `shell::remove`.
  - The placement carries `pl_flags::REMOVED` and is hidden: drawn nowhere, and never hit — the hit
    test skips it at once, before the frame that hides it flips (C12.3's displayed geometry would
    otherwise let a press reach an element the user removed). No rule shows it again (a
    visibility, reveal, popup or tooltip request for it is ignored); declaring its id again makes a
    new element (DS-17's reuse of ids).
  - Everything else lets go of it: its screen rules (pin, fill, layer, visibility, reveal), capture
    and modal; a popup or tooltip it was, or was the anchor of, closes (Content hears
    `PopupDismissed` and `Tooltip { on: false }`); the keyboard focus and any grab, hover or
    camera-follow on it; the selection; its frame callback; the arrows that end at it (and the
    links of a graph's world); Dynamics (a graph card's body). A removed card leaves its owner, whose
    other cards close up; a removed owner takes its cards with it (they are removed too), and its
    own Area and inner Areas leave the world.
  - **Saving:** one batch, one undo group: `RemovePlacement` for each saved placement — cards
    before their owner, since a member names its owner — and nothing for unsaved ones (derived
    cards, windows without an id). **Deviation of the Stage's state from J-23's scene rule, kept
    consistent:** an element revealed by a removed trigger is shown always from now on, the scene's
    rule for a lost trigger, and `SetPlacement { Visibility::Always }` is saved for it before the
    trigger's removal (the journal refuses to remove a trigger still in use).
  - The row is not recycled (the known issue); a recycled row will have to clear the flag.
  - Tests: `tests/select_null.rs` (hidden, never hit, out of the focus and the selection, its
    revealed toolbar shown always, one batch with the visibility first, nothing for a second
    removal or an unknown id or an unsaved element; a card's body leaves Dynamics and an owner
    takes its cards and its Area).

- **DS-37 — A frame done after its target flips at the next vblank on the null host; the shell's
  tests wait on conditions, not on time** (render's report through the coordinator: under a load
  average of about 20, `shell_null` failed a different test each run on a timeout; and
  `latency_null` once read a split whose flip came before its latch).
  - **Null host** (fix of D-60): a frame the Stage composed after its target vblank — a Stage
    descheduled on a loaded machine — was flipped at that past vblank, so its flip time preceded
    its latch and submission, and the latency split added up to more than its total. It now flips
    at the first vblank at or after both its target and its completion, as an atomic commit with a
    fence would (unit test in `host::null`).
  - **Tests:** every wait on a condition has one generous ceiling (`PATIENCE`, 30 s); a passing
    run never waits for it. A check that something did not happen first waits for an ordering
    barrier rather than a fixed window: a probe round trip for input (the Stage handles its
    control ring in order, so everything earlier input caused is out by the answer), the applied
    transaction counter (`StageStatus::txns`) for transactions. An input that must follow a
    transaction waits for the counter (the modal test sent its key 30 ms after the modal and lost
    that race under load). A rate is judged against the vblanks that actually passed: the frame
    callback flood runs until twenty answers instead of counting them in 300 ms.

- **DS-38 — An element is grabbed between its controls in edit mode through an opt-in body region,
  `hit_flags::EDIT_BODY`** (the Program's restart check: a press between the pinned toolbar's
  buttons went through to a graph card, which was dragged and selected instead; the coordinator's
  choice among the options, approved 25 November). An element with gaps between its controls — a
  toolbar, the corner controls, a panel — publishes one `EDIT_BODY` region over its box beneath its
  controls. In edit mode it is the element's body by DS-29: a press there selects (DS-35) and
  moves it, its edges resize it, and a `Ctrl` + right click selects it; the controls above it keep
  their presses, and elements above it win by stacking. Outside edit mode the region is skipped
  like `PASS`, so the gaps pass the pointer through, as before. **Rejected:** the whole box as the
  body in edit mode for every element, which would take a large Area's empty interior and break
  panning there (DS-28 keeps a frame's interior for the canvas); a handle only, or `Mod` + drag
  only, which hide how to grab the defaults the owner wants removable and customisable. An element
  meant to be solid in both modes keeps a plain body region (`DRAG`, `05d` §2). The default
  elements' regions are the Elements workstream's next round. Test: `select_null`'s toolbar over a
  card (a press and a `Ctrl` + right click in the gap reach the card outside edit mode; in edit
  mode the gap selects and moves the toolbar, and its buttons keep their presses).

- **DS-39 — Input to programs: a motion over a program's window costs a rectangle test however
  full the canvas; the interface's own hover work runs once per turn; a window that locks or
  confines the pointer gets relative motion with no hit test** (the owner: programs in park mode
  keep native performance, from games to video, with mice of 1,000–8,000 Hz, and no per-event work
  grows with the canvas; the Compositor's `pointer_relative_motion`).
  - **The event:** `ProgramEv::RelativeMotion { delta: [f64; 2], unaccel: [f64; 2], time_us }`
    (the Compositor's shape; it was f32 with `delta_unaccel`, and nothing outside the Stage read it),
    for every relative motion while the pointer is over a program window or a program holds a lock
    or a confinement.
  - **The cache:** a full hover test that finds a program window keeps that window's box on the
    output (device px, clipped to its view) and the boxes of what lies above it there: rows above it
    in its view, and rows of the views above that one, such as elements pinned to the screen. That
    costs O(visible rows), at most once per frame. It holds while the output has not flipped since
    (the screen shows the same), the window's bounds and its view's camera are unchanged and the
    window is still there; a new hit map or a pointer constraint ends it. Rotated views and windows,
    and spatial views, are not cached.
  - **A motion with no grab:** inside the box and under none of the boxes above, it is
    `ProgramEv::Motion` at the window-local point, at once: O(boxes above), however full the canvas.
    Otherwise, when a full test already ran in this frame and found no window, the motion waits for
    the end of the turn, where the interface's own hover work (hit test, hover enter and leave,
    cursor, reveals, tooltips) runs once, at the newest point; else the full test runs now, so that
    a window under the pointer loses none of its motion. A button, the wheel or a gesture handles a
    waiting motion first. While the pointer is over a window, a full test runs at most once per
    frame of its output: over a 1–8 kHz mouse, O(1) per event.
  - **Relative motion:** a window that locks or confines the pointer, and has it, gets the motion
    directly; otherwise the window with the pointer (from the cache), and none while the last full
    test of this frame found no window. A relative-only event (from a host that reports the absolute
    motion apart, the nested host) moves nothing else; under a lock the cursor stays.
  - **The nested host** binds Niri's `zwp_relative_pointer_manager_v1`, whose motion it reports as
    `PointerCtl::Relative` with its µs time, and `zwp_pointer_constraints_v1`: when the window with
    the pointer takes a lock, the Stage asks the host to lock the parent's pointer on its window
    (`Host::set_pointer_lock`, new; nothing for hosts that own the pointer), so the parent's cursor
    stays and only relative motion comes, until the constraint ends.
  - **Measured** (the ignored `measure_the_cost_of_a_pointer_event_for_a_program`: release, the
    null host at 240 Hz, 20,000 motions over the window per run, three runs; 25 November 22:35,
    under the lock but not quiet — another workstream's compile at 270 % of a core, load average
    7.7, package 93–100 °C, powersave): the Stage's CPU per motion event is 0.45 µs [0.14–0.46]
    over an empty canvas and 0.41 µs [0.39–0.46] with 1,000 cards in view — the same, so nothing per
    event grows with the canvas; every motion was delivered.
  - Tests: `tests/program_input_null.rs` (every motion over a window reaches its program, none
    coalesced, with 0 and with 1,000 cards; a motion off the window is not the program's and the one
    back in is; a locked window gets every relative motion and the cursor stays); the measurement is
    an ignored test there. Not run yet: the nested host's relative pointer and lock against Niri (a
    nested run).

- **DS-40 — A program window hears the pointer leave; absolute motion obeys its constraint; the
  parent's pointer is confined like the program's; an unmapped window lets go; a program's cursor
  shows while its window has the pointer** (the Compositor's four findings while wiring game input
  in the glue, round 4; the coordinator's approval, 26 November).
  - **Leave.** `ProgramEv::Leave {}` (new) goes to the window that had the pointer when a full
    hover test finds no window or another one — before the new window's first `Motion` — and when
    a press on a window gives that window the pointer with no motion before it. A window holding
    an implicit grab gets it after the grab's release off the window; if the router held that
    release past the leave (C12.2), `Leave` follows the release again, since the glue enters the
    window for a button. `PointerCtl::Leave` (new: the nested host's `wl_pointer.leave`, the
    parent's pointer left our window) ends native hover, reveals and tooltips as well, and is
    ignored during a grab. The glue leaves its pointer focus only while that focus is still in the
    window's surfaces, so an early `Leave` costs nothing.
  - **Absolute motion under a constraint.** A nested host's parent reports absolute motion apart
    from relative motion, and some arrives before the parent's own constraint holds. Under the lock
    of the window with the pointer (under it, or holding its implicit grab) absolute motion no longer
    moves the Stage's pointer and the program hears no motion; under its confinement the point is
    clamped into the region. O(1): only that window's constraint is read.
  - **The parent's pointer.** `Host::set_pointer_lock(o, bool)` became
    `Host::set_pointer_constraint(o, Option<HostConstraint>)`: `Lock`, or `Confine(rects)` — the
    program's region through the placement and the camera, in device px of the output (each
    rectangle's bounds when either is rotated), cut to the window's box in its view. The nested host
    confines the parent's pointer with `zwp_confined_pointer_v1` to those rectangles in the window's
    logical px, rounded inwards, and moves them with `set_region`, which the parent applies with
    the window's next commit — the frame that shows the move. While a confinement is active the
    Stage maps its rectangles once per turn into a reused buffer and asks the host only when they
    change; with no constraint the turn costs one test.
  - **Unmapping** (`Stage::unmap_window`; one line in render's file, granted): the window's
    constraint, implicit grab, pointer focus, motion cache and cursor go, and the parent's pointer
    is let go. An unmapped window is never hit, not even before the frame that hides it flips (as a
    removed element, DS-36): it has no program to take the input, and what lies below it does.
  - **Cursors.** `Stage::set_program_cursor(window, ProgramCursor)` keeps each program's request:
    `Hidden`, `Shape(CursorShape)`, or `Surface(id)`, its own cursor surface. While its window has
    the pointer the cursor is that — none, the shape, or the default arrow standing in for a
    surface until render's cursor path takes a program's surface (queued with render) — and the
    arrow before the program asks. `CursorShape::from_css_name` maps the protocol's names to the
    nearest of wire's 17 shapes (a two-way resize shows its first direction; `help`, `copy`, the
    zooms and unknown names the arrow). A host whose parent compositor draws the cursor gets
    `Host::set_cursor_shape(o, Option<CursorShape>)` when the shape changes (one comparison a
    turn): the nested host sets it through the window toolkit, with the cursor-shape protocol
    where the parent offers it. The nested host thereby shows region cursors as well.
  - Tests: `program_input_null` (a window hears the leave before anything else, and nothing more
    after; a press dragged off the window leaves it after its release; absolute motion under a lock
    and a confinement; an unmapped window gets nothing more, and its lock no longer holds the
    pointer; the cursor hidden, a shape, off and back on the window, a surface's stand-in); wire's
    unit test of the names. Not run yet against Niri: the parent's confinement and the cursor.

- **DS-41 — The tutorial's cut-out is four rows of the Stage's own with no content; Content can
  hide a tooltip** (`05ac` §8, Elements' TU13–TU15, `ShellRequest::Highlight { target }` and
  `ShellRequest::HideTooltip`, the coordinator's queue).
  - **The dim.** The output that shows the control is dimmed (`screen::HIGHLIGHT_DIM`, black at
    55 %) everywhere but over what shows of the control: its box (`rect` in inner slot `slot` of
    `anchor`) through its node, its item and the view that shows it, cut by the clip its hit region
    names (a control scrolled half out of its panel shows half a hole), by that view's rectangle
    and by the output. While nothing of the control shows — its element hidden or removed, panned
    or scrolled off — there is no dim (TU14). It is placed once per turn, after the input of the
    turn (the frame that shows a pan shows the dim following it), and at a request.
  - **How it is drawn.** Four placements of the Stage's own in the screen workspace of that output
    — above, below, left and right of the cut-out — with no content (`ContentRef::None`). The view
    draws such a row as a flat box of its colour through the workspace's proxy stream, and the hit
    test passes through it, so the dim takes no input (gating it is the tutorial's, TU26–TU28).
    They lie at the bottom of the tutorial layer: above every element of a lower layer, below the
    tutorial's own elements (its card, which fills the output at that layer) and the call UI.
    Placing them writes four roots; a change of their sizes re-encodes the screen workspace's proxy
    stream, a few dozen prims at most (`resize_row` now marks the stream of a row with no content).
    Nothing runs while the highlight is off; one comparison a turn while it is on and still. The
    rows are kept, hidden, for the next highlight (one set per screen workspace).
  - **Rejected:** a shader mode drawing the whole dim from the control's own transform (exactly
    the design's "follows through the placement record", no CPU per frame) — render's work, and
    the four rows cost a few µs per turn only while the control moves; a Content element for the
    dim, which would need a round trip per frame to follow the control.
  - **`HideTooltip`** hides every shown tooltip as a press does: the one of the control under the
    pointer comes back only once the pointer has left the control and returned. Content asked, so
    no `Tooltip { on: false }` comes back for it.
  - Program windows under the dim keep their native-rate motion: a row with no content is not
    counted above a window in the motion cache (DS-39).
  - Tests: `elements_null` (the dim around the control in the screen layer, following a pan, gone
    while the element is hidden and while the control is off the output, cut to what shows at the
    edge, taken away; a press on a dimmed part reaches the element; a tooltip Content hid comes back
    only after the pointer left and returned, with nothing sent for it).

- **DS-42 — File grants by gesture: the Stage is the gate, the Program mints** (`05u` #40, the
  coordinator's approval of the shell's proposal with two safeguards, 26 November; the Backend's
  `engine::file_grants`, 5db1d61c). No component names a path; `lince_wire::files`,
  `shell::files`.
  - **The session.** Content opens the interface's picker — an ordinary element of trusted
    built-in code (Elements builds it; the Program lists folders for it) — and tells the Stage
    with `ShellRequest::FilePicker { picker, requester, name, mode, scope, keep }`. `name` is the
    requester as Content's registry names it, so the picker shows who asks and for what ("Code
    editor wants to read and write a file").
  - **Nothing covers the picker** (safeguard 1). While its session is open the picker lies in the
    screen layer of the output that shows the requester, in `layer::PICKER`, above every other
    element but the call UI (`layer::CALL`, now 12). The layers above the tutorial's are the Stage's
    to give: a layer Content asks for stops at `layer::TUTORIAL`, so no element can ask to lie over
    the picker (the call UI, when it exists, will be placed by the Stage like the picker). Each turn while a picker is open the Stage puts it back above
    anything restacked, pinned or declared over it since (one pass over that screen's stacking
    order; nothing while no picker is open). It is opaque to the pointer over its whole box — a
    press or the wheel between its controls is its own, never passed to what lies below — and it
    takes the keys (`Modal`). So no composition can draw over its Open button or take a press meant
    for it.
  - **The gesture.** The picker's confirm controls carry `hit_flags::PICK` (its Open or Save
    button; its entries, for a double click). A click released on the PICK control the press went
    to (within 4 px), or `Return` / the keypad's `Enter` pressed while the picker takes the keys,
    opens a window of `files::PICK_WINDOW_NS` (1 s) in which one `ShellRequest::FilePicked
    { picker, paths }` is honoured. Anything else — no gesture, a stale one, a second choice for one
    gesture, an unknown picker — is ignored and counted. Paths travel picker → Stage → Program (the
    coordinator's answer (a)): the picker is trusted, the Stage is the gate, the requester never
    sees a path.
  - **Minting.** An honoured choice becomes a `FileGesture { requester, name, paths, mode, scope,
    origin: Picked, kept }` that the Program takes each turn (`Stage::take_file_gestures`); `kept`
    is `keep` for a requester pinned to the screen (a pinned element may keep its grant across
    restarts; storing it is the Program's). The Program canonicalises and mints each path and
    answers `Stage::file_granted(requester, Vec<FileGrant { source, name, mode, scope }>)` or
    `Stage::file_refused(requester, reason)`, which reach Content in the ordered stream as
    `UiEvent::FileGranted` / `FileRefused`. No engine type enters the Stage.
  - **Drops onto the canvas grant reading only** (the coordinator's ruling): a drop is not consent
    to overwrite. The Program mints them from the drop's `file://` URIs (its own path, Origin
    Dropped); `Stage::item_at(output, pos)` names the element a drop lands on.
  - `FilePickerClosed { picker }` (or the picker's removal) ends the session; the keys go to the
    next open picker, if any.
  - **Not covered:** another overlay view added above the screen layer on the same output would
    draw above the picker (none exists today: each output has one screen layer).
  - Tests: `files_null` (a choice without a gesture, after the window, or twice is ignored; a click
    on the PICK button and `Return` each let one through, with the session's mode, scope, name and
    `kept` for a pinned requester; the picker stays above an element restacked over it and takes a
    press between its controls; `file_granted` and `file_refused` reach Content).

- **DS-43 — Native content dragged into programs rides the program-drag mode** (the coordinator's
  approval, 26 November; the Compositor's X-09 `start_canvas_drag`). `lince_wire::drag`.
  - **Who decides.** Content: when its press on a control becomes a drag of content that may leave
    the canvas (its 5 px rule), it sends `ShellRequest::DragOut { item, node, offer: Vec<DragData {
    mime, data: DragBytes::{Bytes(Arc<[u8]>), Grant(source)} }>, actions: DragActions { copy,
    move_ } }`. It knows what can be dragged and builds the offer lazily; its round trip is well
    under a millisecond.
  - **The gate.** Honoured only while the Stage still holds that press's implicit grab
    (`Grab::Content` of the same item and control): a drag the user is really doing. Otherwise,
    or with an empty offer, ignored and counted.
  - **The drag.** The press ends for Content as a `Cancel`; the pointer then drives the drag through
    DS-14's mode, one routing path for programs' drags and canvas drags: `ProgramEv::CanvasDrag
    { offer, actions }` first (window `NO_WINDOW`; the glue calls `start_canvas_drag`, and
    `set_program_drag(false)` if it cannot start), then `DragMotion`, `DragRelease`, or
    `DragCancel` on `Escape`. The cursor shows `Grabbing`.
  - **The end.** Content hears `UiEvent::DragOutEnded { item, dropped }`: `None` over a program
    (it took the drop or refused it) or when cancelled; `Some(DropAt { over_item, world, output })`
    on the canvas, where the native drop is Content's (the element under the release, the world
    point of the canvas view).
  - **Files.** A grant's source travels in the offer; only the Program turns it into a `file://`
    URI, and only on a drop the user makes onto a program, which is outside the component sandbox.
    The path never returns to any component (the coordinator's condition).
  - Content's `DragOut` and `DragOutEnded`, and the glue's `CanvasDrag` → `start_canvas_drag` with a
    worker writing the bytes for `CanvasDragSend`, are theirs.
  - Test: `elements_null` (the offer, the drag's motion and release to the glue in order; Content's
    press cancelled and the end on the canvas with its world point; a `DragOut` with no press held
    ignored).
  - **Added 26 November** (the coordinator's request, for the Program's read grant of a file
    dropped onto an element): `ProgramEv::DragRelease` names, off every window, the element under
    the release (`item`, from the drag event's own hit test). Tests: `shell_null` (a program's drag
    released over the panel and over the card), `elements_null` (content dropped onto a program
    window: `DragOutEnded { dropped: None }`; a drag the glue refuses ends at once).

- **DS-44 — The live rectangle selects; a selection moves together** (`05al` §1, §4, §5; the
  parts of `05al` that need no other workstream).
  - **The live rectangle.** A `Ctrl` + right press that travels 4 px or more becomes a rectangle in
    the world of the view it began in. At each motion the selection becomes the rows of that view's
    workspace whose boxes lie wholly inside it — one pass over the bounds columns, so a pinned
    element (another workspace), a hidden or removed row, or a row with no content (the tutorial's
    dim) is never taken — silently: Content hears `Selection` once, at the release, and only if it
    changed (`05al` §4: no Content turn while the rectangle moves). Starting it clears the keyboard
    focus. `Escape` (the binding step, before `Delete`/`Escape`'s own bindings), the pointer leaving
    the outputs, or the window losing the keyboard interrupt it: the selection it replaced comes
    back and nothing is sent. Groups made whole and the rectangle's drawing wait for groups and
    render's marks stream (HANDOFF's next steps).
  - **Moving together.** A move of a selected row takes the rest of the selection as its
    companions (groups, when built, will be the companions of an unselected row). They follow by the
    same distance on screen, through each view's zoom and rotation, so one pinned to the screen moves
    in screen terms: O(companions) per motion, roots only. At the release the moved rows are saved
    as one batch and one undo group (`placements_changed_by_user`), owners' Areas following their
    owners. Not yet: graph cards among the companions are moved, not held in Dynamics; resizing a
    selection together (`05al` §6).
  - Test: `select_null` (a rectangle over two cards selects both and not the pinned toolbar, heard
    once; a rectangle over part of a card, interrupted by `Escape`, changes nothing; in edit mode a
    press on a selected card keeps the selection and the drag moves both by the same distance, saved
    as one batch).

- **DS-45 — A window that confines the pointer keeps it; a constraint activated in the turn of a
  motion keeps that motion from the program** (the Compositor's nested game-input check, round 4:
  one confinement ended where a card covered the window, and one absolute motion reached the probe
  at its lock's first instant).
  - **Confinement.** While the window with the pointer (under it, or holding its implicit grab)
    holds a confinement, the pointer is that window's: a motion — absolute and clamped into the
    region (DS-40), or a relative device motion's new point — goes to it at once as
    `ProgramEv::Motion`, with no hit test and no hover work. Native content covering part of the
    window (a card, an element pinned to the screen) used to take the pointer there, which sent
    `Leave` and ended the confinement in the Compositor (a constraint is active only while its
    surface has the pointer). Presses and the wheel at the pointer reach the window too
    (`confined_hit`), and the release of a program's grab keeps the pointer there: a press on a
    covering card would take the keyboard and end the confinement as well (I-04), and a program
    that hears motion at a point must hear the button there. The pointer-move binding (`Mod` +
    drag) still decides on the window. **Reading:** the queue named motion; presses and the wheel
    follow from the same rule.
  - **The lock's first instant.** The loop routes a turn's input (steps 1 and 3) before the
    extension's dispatch (step 4) and hands program input over after it, so a constraint the
    Compositor activates in its dispatch — its `locked` already sent — was followed by the motion
    routed earlier in the same turn. `set_pointer_constraint` now goes over the input not yet
    handed over: under a lock the window's absolute motion is dropped (`zwp_locked_pointer_v1`: no
    `wl_pointer.motion` while locked), under a confinement it is clamped into the region; relative
    motion stays. **Not covered here (the Compositor's):** a constraint activated while the glue
    delivers one batch (`pointer_motion` activates after its motion, and later motions of the batch
    follow `locked`), and the motion the glue sends before each button and scroll frame; the
    Compositor's `pointer_motion` should send nothing to a surface whose lock is active.
  - **Cost.** While no window holds a constraint (almost always), a motion looks nothing up for
    either rule (`constraints.is_empty()` first), so DS-39's per-motion cost is unchanged.
  - Tests: `program_input_null` (a card pinned over the window takes the pointer without a
    constraint and not with one — motion, press, wheel, a motion off the window clamped into it,
    no leave; a test extension activates a lock, then a confinement, in its dispatch after a motion
    of the same turn).

- **DS-46 — A pinned box stays inside the usable rectangle** (the coordinator's queue, for
  Elements' toolbar overflowing into a "More controls" popup on narrow outputs; `05am`: every
  control reachable on a narrow viewport). `place_pinned` sizes the box after the pin's scale: on
  an axis where it is larger than the usable rectangle it gets the rectangle's size, and the row
  is resized, so Content hears `Configure` at that size (item units: the rectangle over the pin's
  scale) and lays the element out for it (`World::item_size`); a box the pin's offset puts partly
  outside is moved inside. The Stage remembers the element's own size while it is clamped and gives
  it back when there is room again (the output or its usable rectangle grows); a size set by
  anything else meanwhile (a declaration, a resize gesture) is the element's own from then on. The
  pin is neither changed nor saved: the clamp belongs to this screen. A redeclared pinned element
  is placed by its pin again. Fills are unchanged. **Reading:** moving the box inside is the same
  rule for position (a corner's offset on a narrow output); an element dropped partly off the
  screen is saved as dropped and moved inside at its next placement. Tests: `elements_null` (a
  toolbar 300 wide in a usable rectangle 200 wide gets 200, Content hears it, and gets 300 back),
  the unit test `a_pinned_box_stays_inside_the_usable_rectangle`.

- **DS-47 — An assistive-technology click on an open picker's confirm control is a confirm
  gesture** (`05u` #40; the shell's proposal, approved by the coordinator 26 November). AccessKit's
  actions reach Content's core straight from the adapter thread, and only Content resolves their
  hashed node ids. Content's core reports each click it ran in the turn's `Txn::access` (item,
  node): a field it fills itself, never through `World`, so no component can write it. A
  `ShellRequest` would not do: `World::shell` is public, so a component could push a forged
  activation and then `FilePicked`. The Stage applies those clicks before the transaction's shell
  requests: a click on a node named by a `hit_flags::PICK` region of an open picker's newest map,
  or of the map its output shows, opens the same 1 s window as a click released on it, once per
  gesture, so the picker's `FilePicked` in the same transaction is honoured. Anything else changes
  nothing. **Accepted:** any client of the session's accessibility bus can ask for an action
  (AT-SPI's `DoAction`); the gate treats that bus as the user's, as Linux desktops do. Content's
  part (filling the field in `access_request`; taking `FilePicked` only from the picker's own code)
  was routed by the coordinator. Test: `files_null` (clicks on the picker's entry, on another
  element and on a picker that closed let nothing through; one on the Open control lets the
  choice of its transaction through, once).

- **DS-48 — Program windows in the selection, and closing them** (`05al` §1: a window is selected
  like any element; the shell's proposal, approved by the coordinator 26 November). `UiEvent::
  Selection` and `UiEvent::DeleteRequest` carry `windows: Vec<WindowId>` beside `items`, each in the
  order selected (mapped windows only). The delete dialog's Delete sends `ShellRequest::
  CloseWindows { windows }` for the windows it confirmed (beside `Remove { items }`); the Stage asks
  each mapped one's program to close with `ProgramEv::Close {}` (the glue's `close_toplevel`). The
  program may ask to save first; the window goes when it unmaps, and an unmapped window leaves the
  selection (Content hears it). **Deviation from a direct removal:** a window is a program's, so
  the Stage asks rather than removes, and nothing is saved here (the Program forgets a closed
  window's placement as it does for any window). The two new fields broke the literals that build
  these events in Content's and Elements' tests; they were given `windows: vec![]` in the same
  commit (the coordinator's one-off). Test: `select_null` (a window selected by `Ctrl` + right
  click is in `Selection` and `DeleteRequest`, `CloseWindows` asks its program, its unmap clears
  it from the selection, a window that is gone is not asked again).

- **DS-49 — The shell keeps the source of the marks stream: the selection's outlines and the live
  rectangle** (`05al` §2, §4; the split agreed through the coordinator: the shell owns
  `Workspace::marks_src`, render encodes it and culls by it). Each workspace's `MarksSrc` holds
  its selected rows in the order selected (`outlines`) and, while one is drawn, the live rectangle
  in its world units (`rect`). The shell sets `marks.dirty` when the selection changes, when a
  selected row is resized, and when the rectangle moves or ends.
  - **Damage.** Every change of the selection goes through `set_selected`, which damages the box
    of each row that gained or lost its outline (the outline lies inside the box). A resize of a
    selected row damages its box already. The rectangle damages four strips, 2 device px either
    side of its old and new edges, at the top rank.
  - **Colour.** The accent colour is `select::OUTLINE_COLOUR`.
  - **Render's part.** `encode_streams` writes one hairline outline prim per row, through the
    row's placement record (1 device px at any zoom, inside its box), skipping hidden rows, and one
    for the rectangle; the cull uses the rows' boxes and the rectangle. Until then nothing is
    drawn: the marks stream stays empty.
  - `ViewProbe::marks` shows the source to tests. Test: `select_null` (a `Ctrl` + right click
    outlines its card; a live rectangle is drawn while it moves, with both cards outlined, and is
    gone at the release; `Escape` clears both).

- **DS-50 — Groups: selected, moved and kept apart in Dynamics as one figure; grouping is a Stage
  command saved as one action** (`05al` §1, §7). `shell::select::Groups` keeps each grouped row's
  group (the Stage's ids, which Dynamics' collision groups take too) and a saved group's scene id.
  Nothing is drawn differently.
  - **Selection.** A `Ctrl` + right click, an edit-mode press on an unselected element and the
    live rectangle select each element with its whole group (`with_groups`; hidden members left
    out). The companions of an unselected row are its group, so dragging one member moves the
    figure; those of a selected row are the selection, as before.
  - **Commands** (`screen::command::{GROUP, UNGROUP, DETACH}`, run by `ShellRequest::Command`; no
    default chord yet). `GROUP` makes the selection, its groups made whole, one group. Groups it
    touches merge into the new one and end. It is refused for fewer than two items, items of
    several workspaces (the Stage's stand-in for `05al`'s "same room parent", until rooms reach
    the Stage), or items pinned to the screen; the refusal reaches Content as
    `UiEvent::CommandRefused { command, reason }` with the rule's sentence. `UNGROUP` ends every
    group the selection touches. `DETACH` takes the first selected grouped element out and selects
    it alone; a group left with one member ends.
  - **Saving.** One batch per command: `AddGroup` (when any member is saved), the saved members'
    `SetPlacement { Group }`, then `RemoveGroup` for the groups that ended. Unsaved members (derived
    cards, windows without an id) are grouped on the Stage only. The Program groups rows at load
    with `Stage::group_rows(rows, pid)`.
  - **Dynamics.** A graph card's body gets `BodyChange::Group` when it joins or leaves a group, and
    its group in its `BodySpec` when the body is added again. A removed row leaves its group.
  - **Not built:** a group's own pose in 3D (spatial views are package F's); resizing a group as a
    figure (the selection's resize, next).
  - Tests: `select_null` (a group made of two cards, saved with the saved card's membership; a
    `Ctrl` + right click selects it whole; dragging the unselected member moves both; detaching
    ends a group of two; grouping one item is refused with the rule; grouping again and ungrouping
    each saved as one action), unit tests of `Groups` and of the refusals.

- **DS-51 — A resize scales its companions as one figure; Content hears their sizes once a frame
  period** (`05al` §6). The companions of a resized row are its selection or its group, as for a
  move (DS-44, DS-50).
  - **The rule.** At each motion, each axis the dragged row's size changed on is scaled by
    `new / old` about the point that stays put (its fixed edge: `tl1 = X + (tl0 − X) · f` gives
    `X`). Each companion's size and its distance from that point are scaled by the same factors:
    the figure is resized as a whole. A companion in another view (pinned to the screen) is scaled
    about the same point on screen. Each motion costs O(companions).
  - **Content.** The ring to Content does not coalesce, and a `Configure` per companion per motion
    would flood it under a fast mouse (05al §6's 300 companions). So companions are resized
    quietly, each drawn as it was from its top-left, and Content hears their newest sizes at most
    once a frame period (16.7 ms, a deadline in the loop's timeout) and at the release. The dragged
    row keeps its `Configure` per motion.
  - **Saving.** At the release the figure is saved as one batch and one undo group: each changed
    row's natural size and place (a pinned one's `Pin`). Graph bodies have their colliders
    resized, and owners' Areas follow their owners.
  - **Not yet:** graph companions held in Dynamics during the gesture; rotated views (the scaling
    follows each view's axes).
  - Test: `select_null` (A's right edge dragged 50 px with B selected: A keeps its left edge; B is
    scaled by 1.25 in size and in distance from that edge; Content hears B's size at most twice;
    one saved batch).

- **DS-52 — The tutorial's gate: while a lesson's step waits, only what it lists takes presses**
  (TU26–TU28, Elements' proposal through the coordinator; `ShellRequest::Gate { allow }`,
  `hit_flags::NAVIGATE`). Elements decides when the gate holds and what it lists (TU28: on the
  practice workspace, the target found once, Assisted). While it holds:
  - **What takes a press.** A listed element, whole, or only on its node when one is listed. On
    any element, a region flagged `NAVIGATE` (an action that only navigates: the camera, a zoom,
    opening edit mode or its tabs, following a link). A pan of the canvas. A program window's own
    input ("other windows" stay usable).
  - **Swallowed.** Everything else, whole, before any side effect: no press to Content, no grab,
    no move, resize or selection, and no popup closed. The rule covers mouse presses, touch points
    going down and tablet tips. A wheel over a `WHEEL` region obeys the same rule; scrollers and
    the canvas zoom navigate and stay.
  - **Keyboard and selection.** Setting the gate clears keyboard focus on an unlisted element;
    the selection keeps only listed elements and windows. Tab inside elements is Content's
    (`Handlers::navigates`, and it knows the gate it sent). The Stage has no `Tab` traversal
    between elements yet, so "Tab visits only listed elements" is Content's order alone for now.
  - **Reading.** `NAVIGATE` counts on any element, not only listed ones: TU26 keeps navigation
    usable across the canvas and its pinned controls. Mod + drag and `Ctrl` + right on unlisted
    elements are swallowed (not navigation).
  - Test: `select_null` (the focus leaves an unlisted card; its button and body are swallowed; a
    listed card takes its press, the toolbar only on its listed button; a `Ctrl` + right click on
    the unlisted card selects nothing; a `NAVIGATE` control on it works; the canvas pans; lifted,
    the card takes presses again).

- **DS-53 — Fingers move the canvas; three fingers across the touchpad pan it; the nested host
  reads its parent's touch** (`05d` §10, §12; `02e` §10.2 "Touch"; supersedes DS-14's "a touch on
  the canvas is ignored").
  - **What a touch point takes.** A touch going down on a control (`CLICK`, `TEXT`, `FOCUSABLE`,
    `VALUE`, `WANTS_SAMPLES`, `PICK`) presses it, as before. One on a program window is the
    window's. Anywhere else on a canvas view — its background, an element's body, a drag handle —
    the fingers move the camera. **Reading:** at the overview the cards cover most of the view and
    show no controls (DS-28), so panning only on the bare background would leave nothing to grip;
    controls take taps, the rest moves the camera, as touch interfaces do.
  - **The gesture.** One finger pans: the world point it went down on stays under it. Two pinch:
    the world point under their midpoint stays under it, and the zoom follows their distance
    (clamped as the wheel's). A third finger is ignored. Whenever a finger goes down or lifts, the
    gesture starts again from where the fingers are, so the camera never jumps. A user camera
    change ends a follow. A cancel (the session going, the device) forgets the fingers. Edit mode
    does not change it yet (moving an element by touch is not built).
  - **The touchpad.** A swipe of three or four fingers is the Stage's. Its direction is undecided
    until one axis has travelled 12 units and one and a half times the other (`05d` §10's
    recogniser). Three fingers across then pan the canvas view under the pointer, from the swipe's
    start, following the fingers live. Vertical swipes (a workspace change) and four fingers
    (Overview) wait for workspace switching and Overview on the Stage.
  - **The nested host** binds its parent's `wl_touch` on its own seat (DS-5): down, motion, up,
    frame and cancel become `HostEvent::Touch` (device px) and `HostEvent::TouchFrame`; an up comes
    at the point's last position.
  - Tests: `shell_null` (a finger on the background pans by its travel; two fingers 200 → 300 px
    apart zoom × 1.5 about their midpoint; three fingers across follow the swipe once decided,
    nothing before; a finger on the card's control still presses it). The nested host's touch is
    untried against Niri (no touch screen on this machine; a virtual one could drive it).

- **DS-54 — A view switches workspace on the Stage; each workspace keeps its camera; what no view
  shows lets go** (`05m` §1–§2, `02a` §2.4 "Workspace switch", `02g` S7, `02` D1; the Program's
  workspace model, P-41, needs it). `Stage::set_view_workspace(view, ws) -> bool`;
  `shell::workspaces`.
  - **The switch.** The view joins `ws`'s viewers and takes the camera `ws` kept: the one a canvas
    shows it with now, else the one it was last seen with (a view leaving a workspace leaves its
    camera there), else the saved one the Program gave (`set_workspace_camera`), else the origin
    at zoom 1. It is set directly, not as a camera motion, so the first frame is at rest and its
    text exact; the output is redrawn whole. The next frame's view update recomputes the visible
    set: the old workspace's rows leave the view's demand (Content releases them 2 s later, D1),
    the new one's are asked for nearest the centre first. A switch is never motion
    (`DemandChange::moving` is false, even for a row a layout moved while hidden: DS-31).
  - **The screen layer.** The output's overlay view that showed the old workspace's pinned elements
    is pointed at the new workspace's companion, made empty when it has none, so no view is made or
    dropped per switch; its pinned elements are placed for this output. An output with no screen
    layer gets one only when the new workspace has pinned elements.
  - **What lets go.** Keyboard focus on an element or window no view shows, and those rows of the
    selection (Content hears `Focus` and `Selection`); a move or resize grab in the view ends where
    it is and is saved; a live rectangle gives back the selection it replaced; a pan ends; a native
    press, value drag, touch point or tablet tip on what is not shown is cancelled; a program gets
    its button or touch point back; fingers on that canvas stop moving it until they lift; open
    popups no view shows close (`PopupDismissed`); tooltips hide; a modal or capture held by an
    element no view shows no longer takes the keys (it cannot be seen, so it cannot be answered).
    The hover is found again at the end of the turn.
  - **Presses (C12.3).** Until the frame that shows the switch flips on its output, a press on the
    switched view is the new workspace's background (it can pan) and one on its screen layer
    passes through (`HeldKey::ViewWorkspace`). The hit test also skips rows of another workspace
    still in a view's visible list before its next classification.
  - **Dynamics (D1).** Nothing is sent: the old workspace's world keeps stepping until it settles,
    then sleeps. **Gap in render's sampling:** `sample_dynamics` writes poses only for rows shown
    on the output it composes, and a snapshot taken is not offered again, so bodies of a hidden
    workspace that move after the switch show at their old places when it returns, until they move
    again. Proposed to render through the coordinator: write the newest pose (no blend, no
    damage) of rows whose workspace no view shows.
  - **Who switches.** The Program (its panel's `SwitchWorkspace` and `OpenWorkspace`, a workspace
    it creates and shows, the shown one trashed after it shows another); the commands
    `WORKSPACE_NEXT`, `WORKSPACE_PREVIOUS` and `SELECT_WORKSPACE + k` over the user's order
    (`set_workspace_order`; no wrapping, `05d` §10), on the canvas of the output with the pointer,
    from a binding or `ShellRequest::Command`; the three-finger slide (DS-55).
  - **Telling.** `UiEvent::WorkspaceShown { output, workspace }` at start and after every change,
    whoever made it, once per turn (Content forwards it to its components as a shell event; routed).
  - **Refused:** a screen layer, a spatial view (its World, statics and 3D camera follow the
    workspace: the 3D workstream's), a workspace the Stage does not have, a screen workspace.
  - **Not built:** each output's own history (`05m` §2: "previous workspace" on that output; the
    order's previous is built); moving an element to another workspace ("Move item to workspace
    N"); saving the camera (the Program reads `workspace_camera` to save it).
  - Tests: `workspaces_null` (a switch shows the other workspace with its saved camera and its
    pinned panel, Content hears the new demand and the old withdrawn; each workspace comes back
    with the camera it was left at; the focus and the selection let go and a press right after
    reaches nothing of the old workspace; the commands without wrapping; a bound key).

- **DS-55 — Three fingers slide the canvas to the neighbouring workspace, following them; four
  fingers open and close Overview** (`05d` §10; `05u` #33's default: the slide follows the fingers
  and commits past a quarter of the way or on a fast release, else springs back).
  - **The slide.** Once DS-53's recogniser decides a three-finger swipe is vertical, the canvas
    view under the pointer follows the fingers: down brings the next workspace of the user's order
    in from above (`05d` §10: "down is the next"), up the previous one from below; towards no
    neighbour nothing moves. The canvas keeps its part of the output with its content moved by the
    travel (its rectangle shrinks, its camera keeps what it showed in place), and a second canvas
    view of the output, the strip, shows the neighbour in the rest as if attached to it, through
    the camera it will be shown with. Both are ordinary views of rectangles of the output: no draw
    path changes. The strip is listed below the canvas, so the output's topmost canvas view stays
    its own (zoom reports, camera actions, pinned elements); it is made at the first slide and kept,
    off the output, for the next. It asks Content for what it shows, so the neighbour's cards are
    built while they slide in.
  - **The end.** Lifted past a quarter of the output, or at more than 500 logical px a second
    towards the neighbour, the slide commits; otherwise, or cancelled, it springs back. A
    critically damped spring (`SLIDE_OMEGA`, about 0.25 s) carries the offset from the fingers'
    speed to the whole output or to 0, evaluated from presentation time in compose's slide hook;
    within half a pixel of its end the turn finishes it: on a commit the canvas switches (DS-54)
    with the camera the strip showed, so nothing jumps, and the strip is taken off. On a commit the
    strip's demand needs no withdrawing (the canvas's visible set covers it); on a spring back each
    row it asked for gets its coalesced demand again over the views still showing it.
  - **Meanwhile.** Nothing on that output takes the pointer (nothing is half-switched); a modal, a
    capture or a file picker keeps a slide from starting; the Program's switch ends a slide at once.
  - **Four fingers.** Overview is Content's element, so nothing follows them: down past a quarter
    of the output (or fast) sends `OPEN_OVERVIEW`, up `CLOSE_OVERVIEW` (new; Elements' Overview is to
    handle it, routed), when the gesture ends; short, slow or cancelled, nothing.
  - **Cost.** A slide redraws its output each frame it moves, as a pan does; at rest nothing runs.
  - Tests: `workspaces_null` (150 px down: the canvas 150 px lower, the strip with B's bottom
    150 px and B's card, nothing switched until the lift, then B; three fingers up bring A back; a
    short slow swipe springs back and withdraws what the strip asked for; a cancelled one springs
    back; a fast flick of 60 px commits; four fingers open and close Overview, short, slow or
    cancelled do nothing). Unit tests of the rectangles and the cameras through them.

- **DS-56 — A bound command the Stage does not run is Content's; chords with the logo key are taken
  whatever has the keyboard** (`02e` §10.2 key routing step 4; fixes DS-35's table, found while
  binding the workspace commands: the Program binds `Mod+Shift+Space` to `OPEN_OVERVIEW` and
  `Ctrl+K` to `OPEN_OPERATION`, which the table took and dropped).
  - A chord bound to a command the Stage does not run goes to Content as `UiEvent::Command
    { seq: the key's, item: None, command }`, in the ordered stream.
  - With keyboard focus on an element or a program, the table takes the chords that carry the logo
    key (`Mod`), except those `05d` §6 reserves for text editing (with A, C, X, V, Z, Y, BackSpace,
    Delete, Home, End or an arrow, without Alt); every other chord goes to the focus, as before (a
    field types its own `Delete`, `Escape` and `Ctrl+…`). A capture, a modal and a program's drag
    still take every key first.
  - **Known limit:** the table has no scopes (`05d` §6: Interface, Desktop, 3D canvas, Park). When
    the user sets `Mod` to another key, the Program's chords lose the logo key and stay with the
    focus.

- **DS-57 — Under `InAreas` a grid or groups owner lays each Area's cards out by its own arithmetic
  inside the Area** (`05y` §3–4; the rest of DS-13: a Kanban's columns as Areas of a grid owner).
  A card spawned `InAreas` belongs to one of the named Areas (all of the owner's when none is
  named), chosen by its Record (SplitMix64 of its key: the same Record lands in the same Area every
  time, as a graph's cards start in theirs). `place_cards` runs the owner's arrangement once per
  Area over that Area's derived cards, from the Area's top-left corner in the owner's space, and
  once over the cards in no Area from the owner's own corner; members stay where the user put them.
  The assignment holds across reflows (a reorder, a card's natural size, the owner moved or
  resized, another arrangement); a card spawned again keeps its Area, or takes one if it had none;
  when the Areas are replaced, a card whose Area left takes another of the owner's by its Record,
  and the cards are placed in the new rectangles. **Reading:** the Area's size does not change the
  arithmetic (columns, card width and gap stay the owner's): a column one card wide is a
  one-column grid, and cards may run past the bottom of an Area shorter than they are, as they may
  past the owner's box. Test: `cards_null` (eight cards in two Areas by Record, each Area a
  one-column grid from its corner; a reorder keeps every card's Area; the right Area removed, its
  cards join the left one).

- **DS-58 — `Tab` between elements: Content reports the end of an item's order, the Stage picks
  the next element in reading order** (`05d` §14; `05ac` §10: "focus order inside an item is
  Content's; between items, the Stage's"; `02e` §10.2 "Focus"). `shell::traverse`; Content's side
  under main's one-off.
  - **The protocol.** When `Tab` passes an item's last focusable control (`Shift+Tab` its first),
    Content no longer wraps inside the item: it reports `Txn::tab_out { item, back, seq }`. The
    Stage, if its keyboard focus is still on that item (a click may have moved it meanwhile; a
    stale report changes nothing), moves the keyboard to the next (previous) element and tells
    Content where to land with `UiEvent::FocusEnter { item, from_end }`, after the `Focus` that
    gives it the keyboard (by keyboard: the camera follows a canvas element, the focus ring shows).
    Content focuses the first control of `focus_order(item)`, or the last after `Shift+Tab`.
  - **The order.** Reading order over what the output's views show: the canvas's rows and the
    screen layer's (the strip of a slide left out), each element drawn Live, not hidden or removed,
    whose newest hit map has a `FOCUSABLE` region; sorted by the top of its box on screen, then its
    left. It wraps. While the tutorial's gate holds, only the elements it lists (DS-52: "Tab visits
    only listed elements").
  - **Wrapping inside.** An element alone in the order takes the keyboard back at its other end. A
    modal element (a dialog) or one that takes every key (the shortcut editor) keeps `Tab` inside
    it: Content wraps there itself (its `World` now keeps the items it made modal), and the Stage
    answers a report from one with `FocusEnter` on the same element.
  - **Cost.** O(visible rows · regions) once per `Tab` that leaves an item; nothing otherwise.
  - Tests: `tab_null` (three elements made in another order than they read: `Tab` from the top left
    reaches the top right, then the one below, then wraps; `Shift+Tab` lands at the last control
    going back; a stale report moves nothing; under the gate listing two, the third is skipped).

- **DS-59 — The Stage keeps each row's stored title, for the summary drawn without Content**
  (DS-13's gap, agreed through the coordinator: render draws it). `Placements::summary_title`
  holds a card's title from its Spawn row (fresh, re-spawned or a bound member) and from
  `ShellRequest::SetSummary`; a change marks the workspace's proxy stream dirty and damages the
  row's box. Render's proxy encoder draws, for a row a view classifies Summary with no summary
  chunk from Content, one line of that title in the view's label context, clipped to the box —
  so titles show before Content builds anything (start-up, a cold workspace). A row given back
  forgets its title (DS-60). The shell's part only; nothing is drawn until render's.

- **DS-60 — Placement rows are given back and used again** (the known issue since round 3: a
  removed element or a despawned card kept its row, and a long session of list or Kanban churn
  could run out of the table's 16,384 rows). `shell::recycle`.
  - **When.** A removed element (DS-36) and a despawned card queue their row; the next turn's input
    tick gives it back — after the whole transaction that removed them, since an update for an item
    with no row is skipped and Content's last updates of a removed item come in that transaction.
  - **What lets go.** The selection, its group, the keyboard focus, a grab, the hover and a focus
    slide on it; the rows of `GLIDE`; the arrows that end at it; each view's level, demand and
    where it saw the row (`View::forget_row`, the draw lists rebuilt); the coalesced demand; its
    workspace's stacking order, membership and outlines. The item no longer maps to the row: a
    late update for it is ignored, and declaring its id again makes a new element (DS-17, DS-36).
  - **Reuse.** `Placements::push` takes the newest row given back before the table grows, made new
    in every column.
  - **Not given back:** a Dynamics body's row (a graph card): a snapshot published before Dynamics
    dropped the body may still name the row, and compose would write that pose onto the next
    element; an element shown again or declared again before the tick; the tutorial dim's rows
    (the Stage's own, kept for the next highlight).
  - Tests: `cards_null` (a despawned card's row is given back, its item has no placement, the next
    card takes the row and the table does not grow), the unit test of `push` after `give_back`.

- **DS-61 — In edit mode a finger moves an element and resizes it at its edges, as the left button
  does** (the rest of DS-53). A touch going down in edit mode on an element — its body, a gap
  between controls (`EDIT_BODY`), an edge — when the mouse holds nothing and no other finger does,
  drives the pointer's own gesture (`TouchAt::Pointer`): the press decides move or resize by the
  edit-mode rule (DS-29), selects the element (DS-35), takes its companions (DS-44, DS-51), and the
  release saves it; a cancel ends it where it is. A control still takes the touch as a press, a
  window its own, the background pans; outside edit mode the body pans as before. **Reading:** one
  gesture at a time, shared with the mouse — the pointer's machinery (companions, held graph cards,
  saving) is reused rather than a second copy per finger.
  - Test: `select_null` (a finger drags A's body 50 px: moved, selected, saved; at its right edge it
    resizes A, the left edge staying; outside edit mode the same finger pans the canvas).

- **DS-62 — Graph cards among a selection or a group that moves are held in Dynamics** (the rest of
  DS-44 and DS-50). A move of a row takes its companions; each companion that is a graph card is
  held as the dragged one is (kinematic, pushing its neighbours, drawn where the Stage moves it,
  `Authority::Held` so sampling skips it), its newest target sent once per turn, and released into
  the layout with the drag's velocity at the end. The Stage now holds any number of bodies at once
  (Dynamics already did). **Not yet:** holding them while a figure is resized (they are resized as
  rows; their colliders follow at the release).
  - Test: `graph_null` (a live rectangle selects two graph cards; a right drag of one holds both,
    each last target 50 to the right, and releases both).

## Round 8: Stage · shell

- **DS-63 — A switch leaves 3D and enters it on the Stage; a canvas in 3D slides whole** (main's
  queue, round 8; DS-54 refused a spatial view, and the Program left and entered 3D around its own
  switch, P-47). `Stage::set_workspace_spatial(ws, Option<(world, Camera)>)`,
  `Stage::workspace_spatial_camera(ws)`; `shell::workspaces`.
  - **What a workspace keeps.** While it shows in 3D: its World and the 3D camera a view takes when
    it comes to it — the one it was last seen with (a view in 3D that leaves it records its
    camera), else the saved one the Program gave with `set_workspace_spatial` when it placed the
    workspace (as `set_workspace_camera` gives the flat one). `None` shows it flat. Each view takes
    the camera at its own aspect. The Stage is the 3D camera's one keeper (it owns the 3D cameras);
    the Program reads `workspace_spatial_camera` to save it.
  - **Every switch** — `set_view_workspace` (the Program's), the commands, a slide's commit — leaves
    3D first (the camera kept on the workspace left; `set_flat`: the layer retired past its frames,
    the World kept) and, when the new workspace is spatial, enters 3D (`set_spatial`) through the
    camera another canvas shows it with now, else the one it kept. `set_view_workspace` no longer
    refuses a spatial view; a view showing a spatial workspace flat goes into 3D.
  - **The slide from 3D.** The canvas keeps its size and its 3D camera, and its whole rectangle
    moves with the fingers, the part past the output's edge cut by the scissor (the viewport lies
    partly off the target; the shaders take positions relative to it). The layer's size is the
    same, so no new layer is made (DW-4), and with the camera still it is not drawn again: each
    frame of the slide blits it at its new place and draws the faces through the moved viewport.
    The neighbour comes in flat in the strip, a spatial one too, and goes into 3D at the commit.
    **Reading:** a spatial strip would make a layer and draw a whole world when a slide begins,
    often to spring back — two heavy frames per switch instead of the commit's one — and the
    slide's offset reaches the views through the strip's flat compose path today, so a spatial
    strip would need a hook in compose too. The commit's frame makes the view's layer and draws its
    world, as the Program's switch does.
  - **Until the Program uses it**, its `Spaces::show` still works (it goes flat before
    `set_view_workspace` and enters 3D after it with the camera it kept), but a 3D camera the Stage
    kept from its own switch is stale if the Program later leaves that workspace its own way and
    shows it again. Routed through main: the Program calls `set_workspace_spatial` when it places a
    spatial workspace, lets `set_view_workspace` leave and enter 3D, and saves
    `workspace_spatial_camera`.
  - Tests: `workspaces_null` (from C in 3D, `WORKSPACE_PREVIOUS` shows A flat, C keeps the camera
    it was left at and `WORKSPACE_NEXT` brings it back in 3D through it; the Program's switch does
    the same; a saved camera given while C shows is taken at once; `None` shows it flat; three
    fingers up slide the 3D canvas whole — its rectangle 150 px higher, the same camera, A flat in
    the strip — and commit to A flat, down bring C back in 3D, a cancelled slide springs back still
    in 3D); `slide_gpu` (a slab moves with the canvas 60 px up and down, A and B coming in flat;
    sprung back; switched to B flat and back to C in 3D) on lavapipe with GPU-assisted validation
    and on the GPU under the hang watcher; `spatial_records_null`'s switch test expects the switch
    accepted.

- **DS-64 — Tests wait for the condition, never for a duration; a focus slide ends only in a frame**
  (main's queue, round 8; DS-37's rule, applied to what a loaded machine broke). Each suite was run
  20 times with ten burners, each in its own idle-priority scope beside the tests' (as builds run),
  loads 6–20: the causes below are what those runs showed.
  - **`frames_null`** (1 run in 6 failed before): `settle` served as a barrier, but a Stage kept
    from a CPU looks idle before it has read a transaction or a camera change sent just before.
    A turn handles control messages before transactions, and DS-34 answers from the last
    classification, so a request could be answered before the frame that classifies the terminal
    occluded or out of view. Now `current()` waits for the transactions to be applied, a probe's
    round trip and a frame composed after them; the despawned card's request and despawn are
    applied before the camera comes back.
  - **`workspaces_null`** (7 of 20 under the burners): a swipe's speed came from the Stage's
    handling time (`StageCtl::Pointer` stamps `now_ns()`), so a starved Stage could turn the
    short slow swipe into a flick and the flick into a slow swipe; and `until()` dropped the events
    drained in the same batch after the one it waited for (the demand after `WorkspaceShown`).
    Now gestures go as the host's `HostEvent::Pointer` with device times, and `until()` keeps the
    whole batch.
  - **`input_null`**: a press waited for "a frame" — perhaps composed before the map's turn —
    instead of the frame holding the map flipping (`on_screen()` now); the presses right after a
    wheel step or a camera jump relied on two sends landing within one 100 ms period (now the
    output presents nothing meanwhile, P-1's `Presentable`); presses were read in a fixed 300 ms
    window (now after two probe round trips); a frame after a control message is two flips past a
    probe's round trip.
  - **The watchdog's unit tests:** a turn preempted past 4 ms between arming and disarming its
    deadline rightly woke the watchdog (short units now use a 60 s deadline); a watchdog kept from
    a CPU looked after the 12 ms or 40 ms unit had ended (units now run until recorded); the 200 ms
    wait for a thread to sleep (now the ceiling); and the kernel counted part of a 20 ms sleep as
    run-queue wait at load 9 (5.3 ms CPU, 54.9 ms waiting, 6.6 ms blocked), so the test bounds the
    two together, and `Overrun` says the split is approximate.
  - `harness::StageHandle::probe` gave up after 1 s; now 30 s.
  - Found later the same way: `shell_null` sent a camera change as a control message and then a
    transaction that depends on it (a zoom keeping the centre, `BringHere`), which a turn that had
    read its control messages could apply first; `cards_null` used `settle` as "the camera reached
    the screen" before presses. Both now wait on the condition.
  - **A bug the load showed** (`input_null::focus_with_follow`, 1 of 20): a focus slide (`05u` #35)
    could stop short of its target for good. Compose judges arrival at each frame's presentation
    time, but `continuous()` asked `sliding()` at the turn's time: a Stage kept from a CPU past a
    frame's vblank found the slide arrived by the clock while that frame had shown it at 599 of
    600, and no frame came after. Now a slide moves until a composed frame lands it: the frame that
    finds it arrived rests it at the target (`Slide::rest`), and `sliding` asks `Slide::landed`. It
    costs at most one frame more; the camera always ends on its target.
  - **Not exact yet:** `focus_with_follow`'s "on the way" sample needs the test thread to run
    during the 0.4 s slide (it samples as fast as the Stage answers); only a virtual clock for the
    null Stage would make it exact (`now_ns` has 184 callers).
  - **Results** (`target/next-shell/measure/flaky-1126/`, the scripts beside them): 20 of 20 for
    `frames_null` (load 10.2–13.8), `input_null` (14.6–19.1), `workspaces_null` (18.4–19.8), the
    camera unit tests (9.2–10.2) and the watchdog's (10.4–10.9).

- **DS-65 — Over a program, a drag of native content shows the program's answer; a drop on a
  program ends when the program finishes** (main's design for the Compositor, round 8; refines
  DS-43). `Stage::canvas_drag_target(Option<DropAction>)`,
  `Stage::canvas_drag_finished(Option<DropAction>)`; `lince_wire::DropAction { Copy, Move }`;
  `UiEvent::DragOutFinished { item, action }`.
  - **The cursor.** While the drag is over a program window, the cursor shows the program's answer
    (the Compositor's `CanvasDragTarget`, through the glue): a copy keeps the grabbing hand (the
    cursor shapes have no copy cursor), a move shows the move cursor, a refusal or no matching type
    the not-allowed one. Onto another window, or off every window, it is the grabbing hand until
    the next answer. One comparison per event, nothing per frame; a host with a cursor plane shows
    a change with a commit.
  - **The end.** A release over a program window no longer ends the drag for Content. The Stage
    keeps the item (`seat.canvas_drop`) and Content hears `DragOutFinished { item, action }` when
    the program finishes (`CanvasDragFinished`): `Some(Move)` — it took the content away, and
    Content removes what moved; `Some(Copy)` — it kept a copy; `None` — it gave up, or the source
    went. Before, Content heard `DragOutEnded { dropped: None }` at the release, before the program
    had the data, so a moved card never left. A cancel, the glue refusing the drag and a drop on
    the canvas end with `DragOutEnded` as before, so each `DragOut` ends with exactly one of the
    two. One drop at a time: a release over a program gives up on a drop still waiting
    (`DragOutFinished { action: None }`).
  - **Reading:** `DropAction` has no "ask": a program's ask resolves to a copy or a move before it
    finishes, and one never resolved is `None`.
  - Tests: `elements_null` (over the canvas the grabbing hand; onto the window grabbing until the
    program answers; refused: not allowed; a move: the move cursor; off the window and back; released
    there: the arrow, and nothing for Content until the program finishes; a late answer changes
    nothing; finished as a move: `DragOutFinished` once; the drop test finishing with a copy).
  - **For the Compositor:** the glue calls `canvas_drag_target` on `CanvasDragTarget` and
    `canvas_drag_finished` on `CanvasDragFinished`; the test in `interface/src/programs.rs` that waits
    for `DragOutEnded { item, None }` after a drop on a program waits for `DragOutFinished` now.

- **DS-66 — A workspace no view shows gives its Stage streams back 2 s after the last view left**
  (main's queue, round 8; `02` D1's 2 s, as Content releases its chunks; DS-54 kept everything).
  `shell::workspaces` (`note_unshown`, `release_deadline`, `release_hidden`).
  - **When.** The moment a workspace loses its last view (a switch's `point_view`, a strip taken
    off) while it holds encoded streams, it is marked; a view that comes back (a switch, a strip,
    a new view) clears the mark. The loop wakes once at the mark plus 2 s (`input_deadline`), and
    that turn's tick releases it: nothing runs at rest, nothing is scanned per turn.
  - **What.** Its proxy, edge and marks streams go back to the Stage's arena, retired past the
    frames that may still draw them, and are marked dirty: the first frame that shows the
    workspace again encodes them (streams are encoded only for the workspaces composed views
    show, so a hidden one is never encoded meanwhile). Its rows, edges, cameras, Dynamics world
    and World stay.
  - **Measured** (null host): a workspace of 1,000 cards and 2,000 links holds 3,000 prims, 93 KiB
    of arena (32-byte prims), until 2 s after the switch; the arena then has them back (free
    128,071 → 131,071 prims). This is the Stage's whole share of a hidden workspace; Content's
    chunks (released by Content after 2 s, D1), its text and its pictures are the larger part,
    measured on the real program with the switch (next).
  - **Not released here:** a hidden spatial workspace's World (its GPU buffers, the 3D
    workstream's `world_remove` releases them; a timed release on hiding is theirs to add).
  - Test: `workspaces_null` (the heavy workspace's 1,000 + 2,000 prims kept at the switch,
    released after 2 s with the arena's free prims up by 3,000 and the shown workspace's kept,
    encoded and drawn again when shown, kept when it comes back before its time).

- **DS-67 — A Dynamics body's row goes back once Dynamics says no snapshot names it** (main's
  queue, round 8; DS-60's exception). `DynEvent::Removed { rows }`, Dynamics → Stage;
  `shell::recycle` (`recycle_after_body`, `bodies_removed`).
  - **The hazard** (DS-60): a snapshot Dynamics published before it dropped a body may still name
    the body's row, and compose writes what a snapshot names onto whatever the row holds; the two
    snapshots the Stage keeps for blending may name it too.
  - **The rule.** Dynamics sends `Removed` after the first snapshot it publishes once the bodies
    went; its merge of unread snapshots already leaves out rows no world holds (`merge_unread`'s
    `keep`), so no snapshot taken after the event names them until a body is added at the row
    again. The Stage keeps a despawned or removed graph card's row (`awaiting_removal`) until the
    event; then it scrubs the row from its two held snapshots and gives it back at the next tick
    (DS-60's path). A card shown or declared again meanwhile keeps its row.
  - **Reading:** a timed quarantine would hold only while Dynamics keeps up (a starved Dynamics
    could publish a pre-removal snapshot late), and a snapshot's tick says nothing about when
    Dynamics read the command (one published before it read the command can carry a newer tick
    than any the Stage has seen): only Dynamics can say. Until it sends the event (routed), a body's
    row is kept as before — nothing regresses, the table only grows under graph churn.
  - Test: `graph_null` (a despawned graph card's row, named by a snapshot published before the
    removal, is not taken by the next card; after `Removed` the next card takes it and stays at its
    own place in the grid owner). Dynamics' side: 6ef2ac57 (under main's one-off; its
    `tests/thread.rs` checks that no snapshot after the event names the row until an `AddBody`).

- **DS-68 — The 3D camera's input is gathered by the shell and taken by its controller at a
  frame's start** (main's queue, round 8, the shape agreed with main; `05g` §15, `02e` §11 "Camera
  control"; for the 3D workstream's controller with collision). `input::camera3d`;
  `Stage::take_camera_input`, `Stage::camera_input_active`.
  - **Held commands.** `command::CAMERA_FORWARD … CAMERA_TURN_DOWN` (fly forward, back, left,
    right, down, up; turn left, right, up, down), bound by the Program (`W` `S` `A` `D` `Q` `E` and
    the arrows) and rebindable. The binding table takes them only while nothing has the keyboard
    (DS-35's rule: a focused field keeps its `W`) and the output with the pointer shows a canvas in
    3D: the press holds the command, the release lets it go whatever the modifiers then (keys kept
    by keysym, letters folded: `Shift` let go first turns `W` into `w`). Keyboard focus taken by an
    element or window, the keyboard lost (its held keys released through the table) and the canvas
    leaving 3D let go of every held command.
  - **Look.** A press that would pan the background of a canvas in 3D is `Grab::Look`: its motion
    adds device px to the look; flat canvases pan as before.
  - **Wheel.** Wheel steps and the touchpad's two-finger scroll over a canvas in 3D add up as the
    wheel total, and a pinch adds its scale as steps of the flat canvas's zoom (× 1.2 a step,
    fingers apart negative); the three- and four-finger swipes stay the workspaces' and Overview's.
  - **Taken at a frame's start** (`05g` §15: "added up at the moment the frame is started"):
    `take_camera_input(view, now)` gives the held bits, the look and wheel since the last take
    (then cleared) and when that was (or when the first command went down after none was held);
    the controller integrates with dt = now − since (capped at 50 ms), clamps pitch, sweeps its
    sphere (`lince_world::collide`), sets the camera, drops its own follow when a command is held
    and opens edit mode on a blocked start. Input for another canvas, or one not in 3D, is nothing.
  - **Frames.** Input asks its output for a frame; `camera_input_active(view)` (a command held or a
    look drag) keeps it composing (one condition in `continuous`), even when collision stops the
    camera. Nothing runs per frame otherwise; a key costs one comparison.
  - Tests: `camera3d_null` (W and D held then let go, with the take's times; D let go after Shift
    went down; the arrow turns; an element taking the keyboard lets go and types its own W; a drag
    on the 3D background looks, cleared by each take, and pans nothing; a wheel step and a pinch to
    1.2 as +1 and −1 steps, nothing zoomed; a flat canvas pans and gives the controller nothing).

- **DS-69 — A resized figure's graph cards are held in Dynamics while it is resized** (the rest of
  DS-62; main's queue, round 8). As a move holds them (DS-62), a resize at an element's edge now
  holds the resized card, if it is a graph card, and every graph card among its companions
  (DS-51): kinematic, drawn where the Stage puts them, `Authority::Held`. Each turn sends their
  newest poses (`Hold`) and, for those whose box changed, their sizes (`Resize`, coalesced:
  `hold_resized`, at most one a card a turn), so the colliders push their neighbours at their new
  sizes while the figure grows; at the release they join the layout again. Before, the layout
  could move a resized graph card under the pointer, and its collider took the new size only at
  the release.
  - Test: `graph_null` (two selected graph cards, the first's right edge dragged 40 px in edit
    mode: both held, both colliders' last width over 280, both released; the card 40 px wider and
    its centre 20 px to the right).

- **DS-70 — Each output keeps its own history of workspaces** (`05m` §2: "previous workspace" means
  the previous one on that output; main's queue, round 8). Every switch of an output's canvas
  (`switch_view`: the Program's, the commands, a slide's commit) makes the workspace it left the
  latest of that output's history (each once, at most 16). `command::WORKSPACE_BACK` shows the
  latest the Stage still has, so two go back and forth; the order's `WORKSPACE_PREVIOUS` is
  unchanged. `Stage::workspace_history(o)` for the Program to save with the output,
  `Stage::set_workspace_history(o, &[u8])` to seed it from the saved one (the shown workspace,
  screen workspaces and repeats left out). Test: `workspaces_null` (A then B: back to A, back to B;
  a seeded history followed).

- **DS-71 — A figure resized under views turned differently keeps its shape** (the rest of DS-51;
  main's queue, round 8). A companion in a view turned `θ` more than the view of the gesture (a
  pinned element in the screen layer while the canvas is rotated) took the figure's per-axis
  scaling along its own axes. Now the scaling is mapped into its view: `R(θ) · diag(f) · R(−θ)`
  (`figure_scaling`) moves its centre exactly, and its axis-aligned box takes the bounding extent of
  what the scaling makes of it. Views that turn alike (the common case) are unchanged. Unit test of
  the mapping (alike, a quarter turn swapping the axes, 45°); `select_null`'s figure resizes.

- **DS-72 — A workspace switch and a slide, measured on the GPU** (main's queue item 5, round 8;
  `slide_gpu::measure_a_workspace_switch_and_a_slide`, an ignored test). 26 November 15:46–15:52,
  the measuring lock held, quiet for 30 s after 42 s (others' capped builds in the idle slice), load
  2.4–5.0, package 86–98 °C, GPU 8–18 % busy; headless 1920 × 1080 at 60 Hz; two workspaces of
  1,000 cards drawn as their proxies (no Content) and 2,000 links each, the canvas at zoom 0.2;
  `target/next-shell/bins/slide_gpu-7360858d` built in the fast profile from a clean snapshot of
  7360858d, its tree beside it; three runs, median [range]; results in
  `target/next-shell/measure/switch-slide-1126/`.

    | | Frames | Late | Compose CPU p50 / max ms | GPU p50 / max ms |
    | --- | --- | --- | --- | --- |
    | The switch frame, streams kept (switched back within 2 s) | 20 a run | 0, 0, 0 | 0.545 [0.544–0.870] / 1.44 | 1.02 [0.95–1.11] / 3.28 |
    | The switch frame, streams released and encoded again (3 s) | 6 a run | 1, 0, 0 (GPU) | 0.563 [0.487–0.619] / 1.12 | 0.95 [0.87–1.18] / 3.26 |
    | Every frame within 0.5 s of a switch | 26 a run | 1, 0, 0 | 0.554 [0.531–0.724] / 1.44 | 1.11 [0.87–1.11] / 3.28 |
    | Every frame of 10 slides (fingers at 125 Hz, then the spring) | 488–490 a run | 2, 0, 0 (GPU, never two in a row) | 0.237 [0.225–0.241] / 0.77 | 1.06 [1.04–1.14] / 4.24 |

  A switch is one frame of about half a millisecond of Stage CPU and a millisecond of GPU here,
  and re-encoding a hidden workspace's 3,000 released prims (DS-66) costs nothing measurable; a
  slide is about 49 frames, 99.86 % of them on time. The process's memory around a switch away
  from the real 1,000-card view (Content's chunks released after 2 s) is the Program's
  measurement (main asked it for a switch phase in `lince-interface window`).

- **DS-73 — A locked window keeps the pointer as a confining one does** (`main`'s one-off for the
  Compositor workstream, round 5, while shell is paused; the Compositor's I-11). The Compositor's
  nested check took a lock in the middle of one batch of input: the click that gives the keyboard
  activated it, with motion in the same batch. Before the Stage heard of the lock, its pointer had
  moved onto native content pinned over the window and sent `Leave`, which ended the lock; later
  presses there went to the card. A native locked pointer never moves. Now:
  - `set_pointer_constraint(window, Some(Lock))` gives that window the pointer: a lock is active
    only while the pointer is on its surface (I-04). Native hover ends with its `Leave` to
    Content, and the window's queued `Leave` is dropped with its queued motion.
  - `confining_window` covers a lock: presses, the wheel, and a program grab's release go to the
    locked window whatever covers it. Under a lock `confined_hit` takes the held point even off the
    window's box, clamped into it, since a locked program reads no position.
  - No `Leave` goes to a window holding a lock: `note_pointer_target` and `pointer_left` keep its
    pointer. The lock ends through the keyboard, the program or unmapping, as before.
  - Cost: nothing while no window holds a constraint (`constraints.is_empty()` first).
  - Test: `program_input_null`'s `a_locked_window_keeps_the_pointer_where_native_content_covers_it`
    (onto a pinned card before the lock is known, a leave; then the lock; the press, its release
    and the wheel over the card are the window's, no leave; the lock over, the card has the
    pointer again).

## Round 9: Stage · shell

- **DS-74 — An element pinned to a program window follows the window as it shows; nothing runs
  while it stays still** (main's queue, round 9; for Elements' EL-46: the "not responding" notice
  on its own hung window). `ShellRequest::PinToWindow { item, window, anchor, offset }`,
  `Stage::pin_to_window`; `shell::screen`.
  - **Where.** The point at fraction `anchor` of the element's box sits at fraction `anchor` of
    the window's box as it shows on its output — the bounding box of the window's corners through
    the flat view that shows its workspace there, with its pan, zoom and turn — plus `offset`
    logical px (`ScreenPin`'s rule, with the window's box for the usable rectangle), the box kept
    inside the output and its top-left on whole device px (its text stays sharp while the window
    moves). Anchor `[0.5, 0]` with offset `[0, -h / 2]` centres an element `h` tall on the window's
    top edge. The element keeps its own size (a pin's scale does not carry over) and its stacking
    layer, and lives in the screen layer of the output that shows the window — the companion of
    the window's workspace, as a popup lives where its control shows — above the canvas and never
    scaled by it. A window pinned to the screen (full screen) shares that layer: in the same
    stacking layer the element stays above it.
  - **When it moves: on a change, never per frame.** A row taking part in a pin, the element's and
    the window's, carries `pl_flags::ANCHORED`. `damage_row`, which every change to a row's box
    or visibility goes through — a move, a resize, the program's new size (`set_window_tree`),
    hiding, a restack, a workspace move — marks the pins due for such a row with one bit test.
    The camera of a view showing a pinned window's workspace (`hold_back_camera`: the user's pans
    and zooms, the Program's `set_camera`, the focus slide), a view shown another workspace
    (`point_view`), a slide's rectangles (`apply_slide`, `end_slide`), a workspace turned flat or
    3D and an output's size mark them too. The pass runs once, before the next screen layer is
    composed — compose's per-view step (`slide_centre`) for an overlay view, after the views below
    it took their cameras for the frame — so the element moves in the frame its window moves in,
    a focus slide's and a slide's spring (evaluated in compose) included. A frame that moves no
    pinned window runs nothing for them (one flag looked at per screen layer composed); at rest
    nothing runs at all. `StageCounters::window_pin_passes` counts the passes. **Reading:** a
    popup is placed again every turn (`place_popups`); a pin to a window is not, because the owner
    asks that nothing run for a window that stays still.
  - **Hidden and unmapped.** While the window is hidden (minimised, a hidden rule) the element
    hides whatever its own rule says: `apply_visible` and the reveals see the window's state, and
    an element with no rule shows again with the window (only if the window's hiding hid it). When
    the window unmaps the pin is dropped, the element hidden (`Visible::Shown(false)`) and Content
    hears `UiEvent::PopupDismissed { popup: item }`, as for a popup the Stage closed; a request
    naming a window that is not mapped is answered the same way at once. While no output shows the
    window's workspace the element is not shown either (its screen layer is not), and it is placed
    again when the workspace shows.
  - **Replaced.** A `Pin`, `Fill`, `Popup`, `Tooltip` or another `PinToWindow` of the element
    replaces the window pin; `Pin { None }` lets it go back to the canvas where it shows; a removed
    or recycled element loses it. In edit mode the user can drag it: it stays where it was dropped
    against the window (the offset is taken at the release, for this run only: the scene saves no
    pin to a window, and the notice is made on demand).
  - **Not handled:** in a view in 3D a window's face moves with the 3D camera every frame; the
    element is placed against the output's rectangle there (visible and reachable) until the 3D
    workstream gives a face's projected box. A window that is a Dynamics body (none is today)
    would move through compose's sampling, which marks nothing; the proof's sweeps move a camera
    without marking the pins.
  - **Cost.** One pin placed is four corner transforms and a few comparisons; a pass is O(pins), a
    few at most; marking is a bit test per damaged row and O(pins) per camera change while a pin
    exists.
  - Tests: `window_pins_null` (centred on the window's top edge; the canvas panned and zoomed under
    it; kept inside the output at the top and at the right; the window resized by its program and
    moved by the user; the window pinned to the screen, the element above it, and back on the
    canvas; hidden with its window while Content shows it, shown again where the window went;
    unmapped: dismissed, hidden, following nothing; a pin to an unmapped window dismissed at once;
    twenty frames that move no window run no pass, five pan steps at most five).

- **DS-75 — The 3D camera's held commands pass a focused element that edits no text** (main's
  item from the 3D agent's report; refines DS-68 as DS-56 refined DS-35). After `Tab` reached a
  card on a canvas in 3D (the camera docking in front of it, DW-18), `W` went to the card: DS-68
  took the `CAMERA_*` keys only while nothing had the keyboard, so flying needed a look drag or a
  click on the background first. Now a key bound to a held camera command passes keyboard focus
  on an element to the binding table unless a text field of that element has the keyboard —
  which the Stage knows from Content's input-method state (`Txn::ime`: Content reports one exactly
  while its focus is a field). A focused field keeps its `W`; a program window keeps every key (a
  game flies itself); the logo chords pass as DS-56 says. The table then takes the key only over a
  canvas in 3D (`camera_key_pressed`); elsewhere it goes on to the focus as before. Keyboard focus
  that moves still lets go of held commands (DS-68), so a key held across a `Tab` is pressed again.
  **Reading:** an element that is not a field and binds letters itself loses them while the pointer
  is over a canvas in 3D; the camera's keys are the canvas's navigation there, as the arrows are a
  list's. Cost: one comparison of the focus and the input-method item per bound key.
  - Tests: `camera3d_null` (`Tab` from one card to another in 3D, then `W` flies and the card hears
    no `W`; a field of the card focused types its own `W`; the field let go, `W` flies again; the
    first test's focused element now types `W` through a focused field).

- **DS-76 — Overview's previews are views of rectangles: a workspace fitted into an element's
  rectangle, drawn over it, asking Content for nothing** (main's queue, round 9; `05t` §8 "several
  views of one scene", `05ac` §3; Elements' EL-27). `ShellRequest::Preview { item, key, slot,
  rect, clip, workspace }`, `Stage::set_preview`; `shell::previews`.
  - **The view.** The slide's strip machinery (DS-55) generalised: an ordinary view of a rectangle
    of the output — the rectangle of node `slot` of the element as the element shows it, cut by
    clip `clip` (a scrolled list's viewport) and by the output — showing `workspace` through a
    camera that fits the workspace's whole content with a margin of 5 % a side, fitted when the
    preview is first shown and when the rectangle's size changes; rows that move, move in it. The
    part of the rectangle that shows keeps the fitted mapping, so a card scrolled half out shows
    half its preview, not a smaller one. One visible list and one command list over the same
    chunks and tables.
  - **Placed once a turn while any exists** (as popups are): put on the output when its rectangle
    shows, moved with the element, taken off while nothing of it shows (scrolled away, the element
    hidden or removed); its view is kept for the next preview (`Previews::free`), as the strip's
    is. Nothing runs while there is none. An output's resize fits and places them again at once.
  - **Nothing built.** Its view asks Content for nothing (`View::preview`: its demand stays
    hidden, so the coalesced demand is the other views'): rows are drawn as they are — built
    content, summaries, the Stage's labelled boxes (DR-63), proxies — and opening Overview builds
    nothing for the inactive workspaces. A change inside a previewed workspace damages only the
    preview's rectangle (`damage_row` over the views that show the row).
  - **Stacking and input.** A preview is an overlay-kind view listed above the output's other
    views: it draws no background (the element's card shows around the content), no lookup of the
    output's canvas takes it, and it is never hit — presses reach the element under it (Overview's
    item buttons). Rows of a previewed workspace are not "shown" for the rest of the Stage:
    `row_shown`, `output_of_workspace`, a row's view (`control_on_screen`, `view_of_row`), Tab's
    order and the hit test skip previews. Every element stacked above the one that owns the
    previews is drawn above them: the screen layer splits around it (DS-77). The owner's own
    drawing over the rectangle is below them: Overview puts its item buttons in an element above
    its list (DS-77's contract).
  - **Not handled:** a spatial workspace previews flat (its rows as they lie on the canvas).
  - **Measured** (`preview_gpu::measure_previews_at_overviews_sizes`, ignored). 26 November
    18:24–18:26, the measuring lock held, quiet for 30 s after 30 s, load 1.6–2.3, package 100 °C,
    GPU 8 % busy (the owner's desktop); headless 1920 × 1080 at 60 Hz; an element filling the
    output over an empty canvas, five workspaces of 1,000 cards drawn as their proxies (no
    Content) and 2,000 links each; `target/next-shell/bins/preview_gpu-de58d258`, fast profile,
    from a clean snapshot of de58d258, its tree beside it; three runs, median [range] of the
    per-run p50; results in `target/next-shell/measure/previews-1126/`.

    | 120 whole redraws at 60 Hz (the list scrolling) | Late | Compose CPU p50 ms | GPU p50 ms | Per preview |
    | --- | --- | --- | --- | --- |
    | No preview | 0, 1, 0 | 0.137 [0.135–0.161] | 1.12 [1.06–1.15] | — |
    | 1 of 768 × 432 (the product's largest) | 1, 0, 0 | 0.156 [0.149–0.166] | 1.35 [1.32–1.37] | 0.02 CPU, 0.22 GPU |
    | 4 of 768 × 432 | 0, 0, 1 | 0.176 [0.167–0.178] | 1.59 [1.46–1.70] | 0.01 CPU, 0.12 GPU |
    | 1 of 960 × 180 (Overview's card today) | 0, 0, 0 | 0.140 [0.138–0.169] | 1.19 [1.12–1.28] | 0.003 CPU, 0.07 GPU |
    | 5 of 960 × 180 | 0, 0, 1 | 0.167 [0.147–0.215] | 1.27 [1.27–1.40] | 0.006 CPU, 0.03 GPU |

    A preview costs the Stage's CPU microseconds and the GPU 0.03–0.22 ms of a whole redraw at
    1080p (its pixels and its proxies); no phase had two late frames in a row, the baseline's
    lateness included. The frame that first shows a set (each previewed workspace's 3,000 prims
    encoded) took 0.25–0.44 ms of CPU and 0.5–1.8 ms of GPU, never late. A card moving in one of
    four previewed workspaces each frame, with nothing else redrawn: CPU 0.40 ms [0.40–0.43] (the
    1,000-row workspace's view classified again for the moved row, as on a canvas), GPU 0.14 ms
    [0.13–0.15] — only the preview's rectangle is redrawn.
  - Tests: `previews_null` (B fitted into the rectangle at 0.3, centred, its three cards drawn, on
    top of the output's views, no demand for them, a press over it reaching the element; the
    element moved and the preview with it; cut by a clip, the camera keeping the mapping; off while
    the element hides and back; taken away, its view serving the next preview; gone with its
    removed element; a workspace the Stage does not have refused); `preview_gpu` (the card fitted
    over the element, the element in the margin, the preview moved and taken away; lavapipe with
    GPU-assisted validation, then the GPU under the hang watcher); unit tests of the fit and of the
    shown part's camera.

- **DS-77 — A preview is drawn at its element's place in the stacking order: the screen layer
  splits around the element** (main's ruling on DS-76's gap, round 9: nothing may hide what it
  covers). `View::split`, `Previews::splits`; `shell::previews` (`split_screen`, `unsplit_screen`).
  - **The split.** While previews show on an output, its screen layer — the overlay view of the
    screen workspace that holds the element owning them — shows only the rows stacked at or below
    that element; the previews come next; an upper view of the same workspace shows the rows
    stacked above the element, listed above the previews. Whatever is stacked above the element —
    Overview's item buttons in their own element, a tooltip, a menu, a dialog, the tutorial, the
    picker, the call UI — is drawn above its previews. The hit test walks the views top down as
    before: the rows above the element, the previews never, then the element and what it covers.
  - **When.** Made by the placement pass that puts the first preview on the output, at the topmost
    element with previews there; whole again when the last preview there goes (the upper view off
    the output, kept for the next split, what it asked Content for withdrawn as the views still
    showing those rows ask) and at once when the output's canvas switches workspace (the screen
    layer follows the canvas, DS-54). A restack is seen by the next classification: the split
    compares stacking ranks, it lists no rows.
  - **Cost.** Nothing while no preview shows: no upper view exists, and a screen layer that is not
    split classifies as before (one branch on an empty option). With previews, one more overlay
    view, classified over the same rows, each row in one half.
  - **Demand.** A row the other half shows keeps what this view asked for it, so the coalesced
    demand over the two never dips while split; a row first shown while split (a tooltip) is asked
    for by the upper view, withdrawn when the split ends and asked again by the whole layer in the
    same frame — Content's releases wait 2 s (D1), so nothing is built twice.
  - **The stacking contract for Overview (Elements).** The previews draw just above the element
    that asks for them; anything of that element is under them, anything stacked above it over
    them. So Overview's list (its frame, titles and the cards' backgrounds) owns the previews, and
    its item buttons go in a second element stacked above the list — transparent fills over the
    previews, their borders, hover and focus ring drawn on top — kept over the cards as the list
    scrolls (one scroll offset driving both, Content's to keep).
  - **Not handled:** previews of an element on a canvas (not in a screen layer) stay above
    everything; two elements with previews on one output split at the higher one, so the lower
    one's previews are drawn above what lies between them.
  - Tests: `previews_null` (Overview's list with its buttons above it, a tooltip and a modal
    dialog over its preview: no split and no upper view while no preview shows; with it, the
    screen layer under the preview holds the list and the view over it the buttons, the tooltip
    and the dialog; the buttons keep the keyboard; a press over the preview reaches the dialog;
    whole again when the preview goes); `preview_gpu` (a yellow tooltip and a green dialog drawn
    over the preview's red card, on lavapipe and the GPU).

- **DS-78 — "Move item to workspace N": the Stage gathers and refuses what it can tell, the
  Program checks the scene and saves, the Stage carries it out** (main's queue item 4, round 9; the
  shape agreed with the Program on its J-25: `SceneOp::Stack`, `Scene::can_move`).
  `command::MOVE_TO_WORKSPACE + k` (`move_to_workspace(k)`); `shell::moves`
  (`Stage::take_workspace_moves`, `refuse_command`, `carry_out_workspace_move`).
  - **What moves.** The selection (elements and windows, groups as selected), else the element or
    window with the keyboard, towards the workspace at position `k` of the user's order (as
    `SELECT_WORKSPACE + k` reads it). The Stage refuses at once, with `UiEvent::CommandRefused`,
    what it alone can tell: nothing to move ("Select an item to move it to another workspace."),
    no workspace at that position, everything there already, a graph card (it stays with its
    owner). An element pinned to the screen counts as its canvas's.
  - **The ask.** The rest is queued as a `WorkspaceMove { command, to, to_pid, placements }`, the
    placements bottom to top in their stacking order with their persistent ids (none: an element
    made on demand, moved for this run only); `to_pid` is the destination's saved id (none: nothing
    to save). The Program takes the queue in its per-turn hook, asks `Scene::can_move(pid, to_pid)`
    for each saved one on a worker (the scene lives on the journal thread), and a few ms later
    either `refuse_command(command, reason)` — Content hears the rule — or journals one batch of
    `SceneOp::Stack { pid, workspace: to_pid, at: ZAt::Top }` in that order (one undo group) and
    calls `carry_out_workspace_move`. **Reading:** the Stage saves nothing for it (the Program
    journaled it), unlike its gestures' changes (DS-8): the check needs the scene, which only the
    Program holds.
  - **Carried out.** Each placement still there goes to the destination at the same world position,
    on top of its stacking order in the move's order; one pinned to the screen goes into the
    destination's screen layer with its pin, placed when that workspace shows. One gone meanwhile
    is skipped. Keyboard focus, the selection and popups on what no view shows let go, as after a
    switch (DS-54). Undo: the Program will call it with the old workspace when lince-interface replays
    undone ops onto the Stage.
  - **Bindings.** The Program's command table maps `item.move-to-workspace-1`…`9` (default
    `Mod+Shift+1`…`9`) to `move_to_workspace(0..8)`: the keysym of a shifted digit is the layout's,
    which the table already handles; the Stage's own defaults stay `Delete`.
  - Tests: `moves_null` (nothing to move, past the order, already there: refused at once; to B the
    Program gets the move with its ids; refused by the scene: Content hears the reason, nothing
    moves; carried out: the element leaves A with the keyboard and shows in B; an element with no id
    moves for the run only and one removed before is skipped; a pinned element goes into C's screen
    layer at its pin).

- **DS-79 — A virtual clock for tests, free in the product; the null Stage's frames do not follow
  it yet** (main's queue item 3, round 9). `lince_wire::time::test_clock` (`VirtualClock`,
  `install`, `current`), `time::real_ns`, `time::timer_ns`; the `test-clock` feature of
  `lince-wire`, enabled only by `lince-stage`'s dev-dependency.
  - **The clock.** Per thread: `now_ns` reads the virtual clock installed on its thread, else
    `CLOCK_MONOTONIC`. Time moves only when the test sets or advances it. Without the feature (every
    product build) `now_ns` has no branch, `install` does nothing and `current` is `None`.
  - **Timers.** A kernel timer for deadline `at` fires at `timer_ns(at)`: `at` itself, or under a
    virtual clock as far ahead of the real clock as `at` is of the virtual one, so a frozen clock's
    timers fire, find nothing due and are armed again — nothing spins (the frame clock's
    `set_timer`, the null host's vblanks, the watchdog's deadlines; the watchdog's thread takes its
    parent's clock). The null host flips a frame in the turn the clock reaches its vblank
    (`Host::wants_poll`, polled once a turn; the default is no) and re-arms a timer that fired early.
  - **Not exact yet:** the null Stage's frame pipeline still runs on real time where render's
    stand-ins wait: a simulated frame completes after a real-time delay (`compose::simulated_fence`),
    so a test that steps the virtual clock faster than frames complete sees none (a virtual
    `focus_with_follow` passed 5 of 20 under ten burners; the test keeps DS-64's real-clock form).
    Next: the simulated fence completing on the thread's clock (render's file), then
    `focus_with_follow` stepping one frame period at a time, its "on the way" exact.
  - Tests: the clock's unit test in `lince-wire` (frozen, advanced, never backwards, a timer as
    far ahead, another thread on the real clock).

- **DS-80 — Edit mode ends only from a clear camera in 3D** (main's request, the 3D workstream's
  C9.6, b10823b8): `set_edit_mode(false)` asks `spatial_may_leave_edit()` first; with no clear
  position for some spatial view, edit mode stays on and Content hears `CommandRefused` once (the
  3D workstream's message). Views without colliders, or with a clear camera, change nothing.

## Round 10: Stage · shell

- **DS-81 — Overview's drag between previews: the Stage drives the drag between views, Content
  draws what it means** (main's round-10 item 1; `05ac` §3 "a drag between views; on release one
  operation", parity OV24–OV34; the shape agreed with main). `ShellRequest::PreviewDrag { item,
  node, carry, follower }`, `UiEvent::PreviewDrag { item, over, at }`, `UiEvent::PreviewDragEnded
  { item, carry, moved }`, `lince_wire::PreviewAt { owner, key, workspace }`,
  `command::PREVIEW_MOVE`; `shell::preview_drag`.
  - **Who does what.** Content keeps its 5 px rule: a press on a control registered with
    `World::preview_drag` that travels 5 px asks the Stage, which honours it only while it holds
    that press's implicit grab (as `DragOut`, DS-43): the press ends for Content as a `Cancel`, so
    the release is no click (OV24). From then on the Stage owns the pointer: the cursor grabs, the
    follower (Content's floating card, made on demand) is shown and pinned in the screen layer with
    its top-left 12 px below and right of the pointer, kept inside the dragging element's box as it
    shows and inside the output (OV24), and `Escape` cancels the drag and nothing else (OV32,
    consumed before routing, as a program's drag's `Escape` is). What a target means on screen is
    Content's: the outline of the card under the pointer (OV26) and the floating card's text (OV25)
    are restyles of Overview's own nodes on `UiEvent::PreviewDrag`, as its hover highlight is
    (C-119) — one Content turn after the target changes, which happens at card boundaries only.
  - **The target** is the live preview under the pointer, any element's: a rectangle test against
    each preview view's shown rectangle on the pointer's output (already cut by the list's clip and
    the output), once a turn after the previews are placed (`input_tick`), so a list scrolling
    under a still pointer — Content's edge scrolling — changes it. Content hears the preview and the
    pointer in the dragging element's space (`at`, for edge scrolling: Overview takes the height in
    its list's viewport from it, C-120) at the start and whenever either changed, at most once a
    turn, newest only (as a value drag's moves, DS-33). A turn where neither moved sends nothing.
  - **The release** over a preview of another workspace queues DS-78's `WorkspaceMove` for the
    Program in the same turn, under `command::PREVIEW_MOVE`, with the carried element's and the
    destination's saved ids: the Program checks `Scene::can_move`, journals `SceneOp::Stack` and
    calls `carry_out_workspace_move` — or `refuse_command`, and Content's notice reads the reason
    under the drag's own command (OV30, source "Overview"). The active workspace and Overview stay
    (OV29). Over the carried element's own workspace or between previews nothing moves; a graph
    card is refused at once ("A card of a graph stays with its owner.", as the command refuses it).
  - **Abandoned** with nothing moved (OV31): the session going inactive (the pointer cancelled),
    the output's mode changing, the workspace its canvas shows changing, another element taking the
    keyboard (focus, capture or modal, an open picker — compared with the drag's start), or the
    carried or the dragging element going or hiding (Overview closing). Checked once a turn; each
    is one comparison.
  - **Ends once.** Every request ends with exactly one `PreviewDragEnded` — at once when it is not
    honoured — and the Stage hides the follower in the same turn; `moved` names the preview when the
    move was asked for. Overview then clears the outline, stops edge scrolling, and focuses the
    moved item's button once the Program's refresh shows it in its new card (OV29).
  - **Cost.** Nothing while no drag runs (one `Option` test per turn). During a drag: per turn, a
    rectangle test per preview on the output, one item-space transform, and a pin moved only when
    the follower's place changed.
  - **Not handled:** slots beside an item (OV27) — the Stage has no tiled workspaces; once it has,
    `PreviewAt` gains the item the dragged one would sit beside. A preview counts wherever its
    rectangle shows, also under an element stacked above its owner (Overview's own buttons are, by
    DS-77's contract). A touch's press does not start one (the pointer's implicit grab only). A
    file held over a card (OV35–OV39) and the four-finger gestures are separate.
  - **Content's side, under main's one-off (Content paused):** `World::preview_drag(node, start,
    hear)` (`lince_content::drag`: `PreviewDragStart`, `PreviewDragEvent`; the 5 px rule shared with
    drag-outs; the region carries `hit_flags::DRAG`); Overview's item buttons (`lince-workspace`'s
    `overview.rs`: the floating card `DRAG_CARD`, 220 px wide at most 80 % of Overview, surface
    colour, 2 px accent border, in the menu layer, never hit; the target's preview border
    `TARGET_BORDER` 3 px accent; `edge` from `at`; the moved button focused). The Program refreshes
    Overview's items after the move (main told it).
  - Tests: `preview_drag_null` (the follower 12 px below and right and kept inside, the preview
    under the pointer reported, a still motion silent, `Escape` cancelling only the drag and never
    reaching Content, the cancelled press with no release; a release over its own workspace or
    between previews moving nothing, over another asking the Program under `PREVIEW_MOVE`, a refusal
    heard under it, the move carried out with the canvas unchanged; refused with no press, abandoned
    by a modal, a switch of the canvas and the carried element's removal; the previews moving under
    a still pointer changing the target, the follower inside the moved element); content
    `protocol` `a_press_that_travels_5_px_drags_an_element_onto_previews`; lince-workspace
    `overlays` `ov_an_item_dragged_onto_another_cards_preview_moves_there_and_keeps_the_keyboard`.

- **DS-82 — A test's virtual clock is installed on the Stage thread before the host is made**
  (main's round-10 item 3; render's report: `virtual_gpu_null`'s stepped test failed about 1 run in
  30 with its binary's two tests in parallel, never serially). `NullStageConfig::clock`.
  - **Cause.** The tests installed the clock in `setup`, which `spawn_null_with` runs after it has
    made the null host and the Stage on the Stage thread. The null host anchors each output's
    vblank grid at `now_ns()` when it is made (`phase = start + offset`, no vblank before it): the
    real time then, a load-dependent distance after the clock's start (the real time
    `VirtualClock::new` read on the test thread) — loading the fonts, spawning the raster and Stage
    threads and making the Stage come between. One second of virtual time stepped from the clock's
    start then holds the frames between the grid's first vblank and its end: 59 while the grid
    starts within about 25 ms of the clock, 58 past that. The failing and passing tables are the
    same frame for frame, only shifted against the clock; two tests starting together beside
    burners crossed 25 ms about once in 30–60 runs.
  - **Now.** `NullStageConfig { clock: Some(..), .. }` installs the clock as the Stage thread's first
    act, so the host's grid, the frame clocks and every time of the Stage's life follow it from the
    start: the first vblank lies whole periods after the clock's start, whatever the load.
    `virtual_gpu_null` and `input_null::focus_with_follow` use it; a test that installs its clock
    in `setup` still runs, with the grid wherever the real clock put it.
  - **Measured** (27 November, debug builds, not under the lock; eight idle-priority burners in
    the build slice): before, 1 failure in 60 runs at load 12.6–13.2 (the same 58-frame table as
    render's); after, `virtual_gpu_null` 90 of 90 and `focus_with_follow` 90 of 90 at load
    10.6–13.0 (`target/next-shell/measure/vclock-1127/`).
  - Test: `virtual_gpu_null` checks the grid itself: the first frame's target vblank lies a whole
    number of periods after the clock's start.

- **DS-83 — Effect diagnostics reach the editor: the Program names the effect and the source, the
  Stage reports each check** (main's round-10 item 2; the 3D workstream's W-76 checker; main chose
  the event-driven shape). `lince_wire::EffectDiagnostic`, `lince_wire::source_revision`,
  `UiEvent::EffectChecked { effect, revision, diagnostics }`, `Stage::effect_checked`
  (`shell::effects`); the report keys in the 3D workstream's `spatial/effect.rs` under main's
  one-off.
  - **Shape.** `show_effect`, `set_effect_source` and `show_effect_on_material` take `report:
    Option<(effect, revision)>`: the Program's effect (its `nucleus::shader_effect` record) and the
    revision of the source it gives, `source_revision(text)` — a 64-bit FNV-1a hash of the text, so
    an editor showing that text recognises it with no counter shared between threads. **Reading:**
    the wire names it a revision; a hash is the revision that needs no coordination.
  - **When.** When the effects worker's check of a program lands (`Done::Compiled`, the device's
    own refusals included: a pipeline it cannot make, a program too dear for one slice), each effect
    whose candidate or shown program it is and whose report waits hears it once — no findings for a
    program that passed, its findings for one that failed. A program already checked (the same text
    again, or a second effect with that text) reports at once: a failed program keeps its findings
    (`ProgramState::Failed(findings)`).
  - **Content.** `ShellEvent::EffectChecked` for the components; the code editor showing an effect's
    source (document key `effect_doc(effect)`, `effect:<id>`) marks each line with a finding in
    `FINDING` red and says the first under the text ("Line 2, column 5: …", "(n more)") — only when
    the report's revision is its own text's; a passing check clears them.
  - **Cost.** Nothing while no check lands; one event per check per waiting effect; the editor
    hashes its text once per report.
  - **The Program's wiring** (queued by main; its HANDOFF has it): `Some((record id,
    source_revision(&source)))` to the three calls; editors of an effect's source opened with
    `effect_doc(record id)`.
  - Tests: `spatial_effect_null` `content_hears_the_check_of_each_effect_the_program_named`;
    components `editor` `an_effects_check_marks_the_lines_of_the_text_it_checked`; the wire's
    revision test; `shell::effects`' conversion test.

## Round 11: Stage · shell

- **DS-84 — Undo's Stage side: asked after the gesture's batch, replayed by persistent id, saving
  nothing** (main's round-11 item 1; the Program's design main approved, its P-71; `02f` §15, `05h`
  §1). `command::UNDO`, `command::REDO`; `shell::undo`: `UndoRequest { redo }`,
  `Stage::take_undo_requests`, `Stage::replay(&[SceneOp]) -> Replayed`, `ReplaySkip`,
  `Stage::remove_unsaved(&[Pid]) -> Vec<ItemId>`; the types agreed with the Program.
  - **Deviation from `02f` §15** (the Program's P-71): the Stage keeps no receipts. An inverse needs
    the old state of every op (a removed placement's whole record, its Area and settings), which
    only the journal's copy of the scene has; the journal keeps the receipts and applies the undo
    there, and the Stage replays what applied.
  - **Asking.** `UNDO` / `REDO` from a binding, `ShellRequest::Command` or Content's forward end a
    move or resize in progress where it is — its release path, so its batch is saved and its
    companions and held graph cards let go — and only then queue the request, taken by the Program
    each turn (`file_gestures`, as DS-78's moves). **Reading:** the request asks the journal through
    the lane the Stage's batches use (the Program's `SharedSink`, P-36): the journal drains every
    lane in a loop and handles lane 0's messages before lane 1's, so an undo sent on another lane
    could overtake the batch just pushed and undo the action before it. The Program holds an undo
    behind a workspace move it has taken and not yet journaled.
  - **Bindings.** The Stage's table binds `Ctrl+Z` → `UNDO`, `Ctrl+Shift+Z` and `Ctrl+Y` → `REDO` by
    default (the Program's table may bind the same). A chord's Latin letter now compares case-free
    (`bindings::fold_letter`): `Caps Lock` or `Shift` make xkb report `Z`, and a binding of `z`
    must still match (Shift itself still counts in the chord).
  - **Per feature** (`01`: editor, drawing, scene … each its own undo). With keyboard focus a
    `Ctrl+…` chord stays with the focus (DS-56): a text field undoes its own text (Content's
    `Edit::Undo`), and an element whose root takes `Ctrl+Z` keeps it. Content forwards a chord no
    element used as `World::stage_command(UNDO | REDO)` (shell's one-off in `crates/content`,
    `forward_undo`): without focus inside the item after its root's handlers, or after the focused
    control and the root left it (not `Escape`, not `Tab`).
  - **Replay.** By persistent id through a pid → row map beside `row_pids` in `shell::saved` (one
    id names one row: kept by `set_item_pid`, `set_window_pid`, a member's creation, `forget_pid`;
    a recycled row now forgets its id — a despawned member card's row kept it, so the next element
    on the row would have saved against it). In order, saving nothing:
    - `SetPlacement`: `Pos` (x, y and the height in 3D; a graph card held in Dynamics while it moves
      and let go there; an owner's cards follow; an element pinned to the screen is placed by its
      pin, so its saved position waits for its unpinning), `Natural` **about the box's centre** —
      the scene's position is the centre, so an undone resize (its position, then its size) lands
      where it was, where the Stage's own `resize_item` grows from the top-left corner —, `Depth`,
      `Orientation`, `Pin`, `Flags` (what the Stage shows of them today: filling the output or the
      usable rectangle, as the Program places them at load; the rest with C2), `Visibility` (a
      reveal by its trigger's id), `Layer`, `Group` (a saved group made on the Stage when its first
      member comes back). `Summary`, `Content`, `Room` are the Program's.
    - `Stack`: in another workspace, carried there by `carry_out_workspace_move`'s path; then inside
      its layer at the top, the bottom, or directly above the named placement when it is in the
      same stacking order (an element pinned to the screen is in another), else the top.
    - The group ops apply (nothing to do: membership follows the members' `Group` values).
    - `AddPlacement` of a `Member` whose owner's card with that key is on the Stage: the derived
      card becomes a member again with that id, at its saved place and size. **Reading:** the
      Program's path for an added member (a new item bound to its owner) is right only before the
      owner's cards are spawned; with the card there it would leave the old card drawn beside a
      new item. Any other addition and every removal are the Program's (`NotOnStage`); an addition
      whose id the Stage holds is refused.
    - Order (agreed): replay the whole list first; the Program applies what it left as
      `NotOnStage`, in order; then replays what came back `UnknownPid` (a removal undone in the same
      action places what a later op names: a reveal's trigger, the placement itself).
    - `Replayed::shown` (a change visible on an output, before or after: a visible row on a
      workspace a real view shows — previews do not count) and `workspaces` (canvas workspaces; a
      pinned element counts as its canvas's, a move as both) let the Program say an undo off screen
      with a notice and a Show action (main's condition: no silent invisible change).
  - **A removal that saves nothing** (`remove_unsaved`): an addition undone. Each placement goes as
    `ShellRequest::Remove` takes it (an owner with its cards) with no batch; the items that went come
    back for Content's `World::remove`, whose request then finds them removed and saves nothing. A
    member card only loses the user's change: it goes back to its owner's arrangement and is not
    returned. A program window keeps running, unsaved (undo never destroys user data).
  - **Not handled:** a tiled or filled placement's authored geometry while it is arranged (C2 keeps
    authored geometry apart, R23); restacking in the Stage follows layers, so a saved order across
    layers is approximate; a replay during a drag of the same row applies, and the drag's own batch
    then saves where it ends (the scene and the Stage agree after it).
  - **Cost.** Nothing at rest or per frame: one `Vec` test per turn for the queue; a replay is
    O(ops) map lookups plus the Stage calls each op makes.
  - Tests: `undo_null` (a move in progress ended and saved before the request, the pointer then
    moving nothing; `Ctrl+Shift+Z`, `Ctrl+Y` and a button's command; the replay of an undone
    resize, pin and unpin, visibility and a reveal by an unknown and a known trigger, layers and
    stacking, groups seen through the selection, a move to a workspace no view shows and back with
    `shown` and `workspaces`, what is not the Stage's, unknown and refused; an addition undone
    with Content's later removal saving nothing; a member card's addition undone and redone);
    `bindings` (the default chords, case-free letters); `saved` (one id, one row); content
    `protocol` `an_undo_chord_no_element_uses_undoes_the_scenes_change`.

- **DS-85 — Arrangement on the Stage (C2), first part: scrolling columns and Free, a row, a column
  and a grid, the Tiled view, directional focus and move; written anew rather than moved** (main's
  round-11 item 2; `01` "Layouts", "Focus" and the mode model, `02c` §6.1–6.2, `05m` §3–4, `05s`
  C2). `shell::tiling` (`Strip`, `arrange`, `column_width`, `tile_heights`, `scroll_to`,
  `next_width`, `Fit`); `Stage::set_arrangement`, `Stage::set_tile_fit`; `command::LAYOUT_FREE`,
  `LAYOUT_COLUMNS`, `LAYOUT_ROW`, `LAYOUT_COLUMN`, `LAYOUT_GRID`, `TOGGLE_TILING`,
  `COLUMN_WIDTH_NEXT`, `COLUMN_WIDTH_PREVIOUS`, `FOCUS_*`, `MOVE_*`, `TILED_VIEW`.
  - **The old arrangement model is not moved** (`05q` said it "moves as it is"; 07 lets the Stage
    depend on it if its model is right). `crates/host/src/layout/desktop*` is about 4,300 lines: two
    parallel structures for one workspace (columns for scrolling columns, rows for the Tiled
    mode), 16-byte ids in ordered sets and maps, serde and telemetry in the hot structure, a whole
    re-solve producing vectors per change, and `lince-host`'s dependencies (i18n, utils, serde
    JSON). Its data is not the scene's `Arrangement` (the Program's, from `02c` §6.1: columns of
    tiles with weights or pixels, per-item states as placement flags), so keeping it would mean
    translating three models — scene, old workspace, Stage rows — at every change. `02c`'s
    algorithm is a few dozen lines of arithmetic over the scene's own shape, so the Stage keeps its
    strip by rows in that shape. Taken from the product as rules: the width rule and its presets
    (`05m` §3), a new member's column after the focused one at a half, the smallest scroll that
    shows the focused column.
  - **The strip.** A tiled workspace's members sit in slots laid out in strip pixels, one world
    unit each, from an origin fixed when tiling starts: the world point at the work rectangle's
    top-left under the camera the workspace had, so the strip starts where the user was looking.
    The canvas camera maps strip x `strip_x` to the work rectangle's left edge and centres the
    strip's height in it, at the strip's zoom (1; a half in the Tiled view). **Scrolling the strip
    moves the camera only**: one view record per frame, nothing re-laid out, no member moved — as
    cheap as a pan.
  - **Slots** (`arrange`, O(tiles), arithmetic): with available = work width − 2·gap, a column of
    fraction f is f·(available + gap) − gap wide (n columns of 1/n and their gaps fill it exactly:
    1920 px with gap 8 gives 629.3, 948, 1,904 for a third, a half, full), pixels as given; tiles
    share a column's height (less the gaps) by their pixel heights first, then by weight. Row,
    Column and Grid flatten the same members in column order into equal slots (a grid of
    ⌈√n⌉ columns), never scrolled; the columns are kept for scrolling columns. The gap is at most a
    quarter of the work rectangle's smaller side. The work rectangle is the one tiling and
    camera-follow share: the usable one, less the edit panel in edit mode.
  - **A tile is the most a member may take; its own geometry is kept** (L3, R23, W3). The first time
    a member takes a slot its position, size, scale and turn are kept aside; it shows unscaled and
    unturned at the slot (`Fit::Fill`, the default: windows and containers) or at its own size cut
    to the slot at the slot's top-left (`Fit::Natural`, `set_tile_fit`, for small Sands); a size
    change configures it at once. Leaving the strip (hidden, moved away, pinned) or tiling ending
    gives it all back; a removed member gives nothing back. Nothing a tiled member does saves its
    own position or size (`change_ops` skips it); an undo's replayed position or natural size for
    a tiled member updates what is kept and its slot.
  - **Focus scrolls the strip.** Keyboard focus coming to a member (click, `Tab`, a command, the
    Program) makes it the strip's focus, its column shown whole with the smallest scroll, and the
    canvas slides there on the focus spring (`follow_target` aims at the strip for a tiled member,
    so the slide tracks the strip when it changes). A camera the user moves over a tiled canvas
    (`user_camera`: a pan, the wheel, a pinch) keeps the strip's zoom and height and scrolls
    sideways inside the strip, which takes the new scroll.
  - **Membership follows the workspace, once per turn, only where something changed**:
    `add_placement`, `move_to_workspace`, `free_row` and `set_hidden` (one additive line in
    `stage/mod.rs`) mark the workspace; `tiling_tick` (in `input_tick`) takes members that left,
    hid or went out (giving the living ones their geometry back) and gives a shown element or
    window of the canvas that is not a card, a graph body or pinned a new column after the focused
    one — at tiling's start, in the order of the elements' x. An output whose work rectangle
    changed (edit mode, bars, a mode change, a switch to another output) arranges again.
  - **Gestures on a tiled member** (revising DS-29's "a tiled item is not moved or resized": `05m`
    §3 has edge drags size the slot): a move, at its release, drops the member among the columns —
    before the first column whose middle lies right of its centre, its own column moving with it
    when it is alone, its tile becoming a column otherwise; over its own column it goes back. A
    resize sets its column's width (a left or right edge) and its tile's height (a top or bottom
    edge, in a column of several) in pixels; its own size stays. Tiled companions of either go back
    to their slots. One saved action each.
  - **Directional focus** (`05m` §4): in scrolling columns the neighbouring column's shown member
    at the same tile, or the neighbouring tile; on a free canvas (and in a row, column or grid) the
    nearest shown row in that direction (distance along it once, across it twice), one pass over
    the workspace; the camera follows. **Directional move**: a column trades places with its
    neighbour, a tile with the neighbouring tile; in a row, column or grid with the neighbour in the
    flattened order (a grid's up and down by its column count).
  - **Saved**: each user action on the arrangement — a mode, a width, the Tiled view, a drop, a
    resize, a move — is one batch of `SetWorkspace { Arrangement }` (mode, gap, columns by
    persistent id, zoom, the camera to restore, presets; the scroll and focus as of that action).
    Members that come and go by themselves are not saved: at load the listed members take their
    columns and the others new ones. **Reading:** no new scene operation is needed; the scroll is
    saved through the workspace's camera, which the Program already saves (while tiled the canvas
    camera is the strip's; the free camera is the arrangement's `saved_camera`). The Program calls
    `set_arrangement` at load; an undo's `Arrangement` replays through it (the scroll the Stage has
    stays).
  - **Not yet** (C2's next parts): per-item states (floating, maximised, fullscreen, windowed
    fullscreen, minimised; they need each placement's whole flags from the Program), compact groups
    as tabs with their tab strip, scratch items, the most-recently-used switcher, resize
    transactions for several windows (each shown at its last committed size until its new buffer),
    Overview's slots beside an item (OV27), elements anchored inside another element; tiled in 3D
    (the strip on a wall, `02c` §6.2 B); the strip snapping to a column after a swipe; tiles move
    to new slots at once (only the camera springs).
  - **Cost.** Nothing at rest; per turn, one map test (and per tiled workspace a flag and the work
    rectangle); an arrangement is O(tiles) plus the configures of the members whose size changed.
  - **Measured** (27 November, 21:11, under the lock after `wait-quiet`, load 6.2–9.9; the null
    Stage at 60 Hz, 1920 × 1080, the `fast` profile; `tiling_null`
    `measure_a_tiling_switch_a_column_scroll_and_a_resize_of_many`, three runs of three
    repetitions; `target/next-shell/measure/tiling-1127/`): turning tiling on 48–66 µs of Stage
    time for 30 elements (medians of the runs) and 201–299 µs for 300, each element configured;
    every member resized at once (to a grid) 45–55 and 210–379 µs; turning it off (every element
    given back) 39–50 and 197–330 µs; a column scroll across the strip 39 frames (30 elements) or
    48 (300), each frame's Stage time median 29–38 µs, p95 42–59 µs, max 166 µs, no late frame;
    nothing composed in 3 × 0.5 s at rest after it. The GPU side and the comparison with Niri nested
    are not measured yet (a nested run under the hang watcher).
  - Tests: `tiling_null` (columns placed, configured and saved, the camera kept; focus scrolling the
    strip; the wheel keeping the zoom; the next width with the strip following; Free giving every
    element and the camera back; a new element after the focused column and a removed one closing
    up; a drop reordering columns saving only the arrangement; directional focus and move; an edge
    drag sizing a column; row, column, grid; the Tiled view; the toggle; a saved arrangement loaded
    and an undo of it replayed); `tiling` unit tests (the width rule and the `05m` numbers, heights
    by weight and pixels, the forced layouts, the smallest scroll, presets, a member taken out).

- **DS-86 — Per-item states (C2 b) are placement flags the Stage applies and saves**
  (`01` "Layouts", `05m` §3's table, `02c` §6.1; the scene's `PlacementFlags`).
  `Stage::set_item_flags`, `set_window_flags`, `windowed_fullscreen`; `command::TOGGLE_FLOATING`,
  `TOGGLE_MAXIMISED`, `TOGGLE_FULLSCREEN`, `TOGGLE_WINDOWED_FULLSCREEN`, `MINIMISE`.
  - **The Program gives each placement's whole flags** at load (after its persistent id) and when
    it places one; the Stage applies them (replacing the Program's own mapping of maximised and
    fullscreen to fills) and saves a user's toggle as `SetPlacement { Flags }` with the whole word —
    only for a row whose flags the Program gave: a `Flags` op replaces every bit (physics, capture,
    input…), so the Stage never guesses the Program's. A toggle on a row without them shows and is
    not saved. An undo's `Flags` replays the same way.
  - **Floating** keeps its own geometry above the tiles (out of the strip; back in at the end, or
    after the focused column, when it stops). **Minimised** is hidden — no frame callbacks — and out
    of the strip. **Fullscreen** fills the output in the screen layer; **maximised** the work
    rectangle — except a member of scrolling columns, whose column takes the whole width instead (the
    product's column maximise). A filling row gives back what it had when it stops: a tiled member
    its slot (kept for it meanwhile, though it lives in the screen layer), an element pinned to the
    screen its pin and size, a canvas element its place, size, scale and turn.
  - **Windowed fullscreen** keeps the row's box; the Stage keeps the flag and answers
    `windowed_fullscreen(window)` — telling the program it is fullscreen is the glue's (queued).
  - The commands act on the element or window with the keyboard, else the one selected alone.
  - Not yet: scratch items (C2 d), restoring a minimised element through the switcher or Overview
    (the Program's `set_item_flags` does meanwhile), a minimised member's column position.
  - Tests: `tiling_null` `per_item_states_follow_their_flags_and_are_saved` (floating out and back,
    maximised widening its column and filling the work rectangle on a free canvas, fullscreen with
    its slot kept, minimised and shown again by the Program, each toggle saved, replayed flags
    saving nothing).

## Round 12: Stage · shell

- **DS-87 — Compact groups (C2 d): a tile's members share its slot, one shown; the tabs are an
  ordinary element in a band the Stage keeps** (`01` "Layouts", `02c` §6.1–6.2, `05m` §3; the
  scene's `Tile::members` and `active`). `shell::tabs`; `Stage::set_tab_strip`;
  `command::TAB_NEXT`, `TAB_PREVIOUS`, `TAB_JOIN_LEFT`, `TAB_JOIN_RIGHT`, `TAB_DETACH`,
  `TAB_MOVE_EARLIER`, `TAB_MOVE_LATER`, `TAB_DISSOLVE`; `UiEvent::TileGroup`;
  `ShellRequest::TabStrip`.
  - **The members that are not shown hide and stay members.** In a tiled workspace a tile with
    several members places the one at `active`; the others are hidden by the Stage (no frame
    callbacks, never hit) and kept apart from rows hidden for a reason of their own
    (`Tiling::tab_hidden`), so membership — which leaves out hidden rows — keeps them. Their own
    visibility rule cannot show them meanwhile, and they show again when they leave the tile,
    become the shown member, or tiling ends (on a free canvas every member shows at its own place;
    the tiles are kept, so the group is back when tiling is). The keyboard never stays on a member
    that hides: the shown one takes it.
  - **The keyboard coming to a waiting member shows it** (`tile_focus`): a click cannot reach a
    hidden member, but the switcher, `ShellRequest::Activate`, the Program's focus and the tab
    strip's request do.
  - **The tab strip is not the Stage's drawing** (deviation from `02c` §6.2 "a tab strip prim is
    drawn above the slot"; `05u` #38, the owner's rule: no separate class of interface elements).
    The Stage tells Content each group — a name that lasts while the tile holds several members,
    its members in order, the one shown — when it forms, changes or ends (`UiEvent::TileGroup`, sent
    only on a change). An element that asks (`ShellRequest::TabStrip { item, group, height }`) is
    kept in a band at the top of the group's tile, as wide as the tile and `height` tall (at most
    half the tile), the shown member taking the rest; it is a canvas row in strip coordinates,
    placed when the tile is arranged, so scrolling the strip moves it with the camera at no cost
    per frame. It takes no tile of its own, waits hidden while the shown member fills the output,
    and is hidden and dismissed (`PopupDismissed`) when the group ends. With no such element the
    member has the whole tile and the group works by commands and by focus: the Stage's part is
    whole without it. The default tab strip (titles as buttons that send `ShellRequest::Activate`)
    is an ordinary element for Elements or the Program to make.
  - **Commands** act on the tile of the element or window with the keyboard (else the strip's
    focus): the next or previous member, round the tile; joining the tile to the left or right (in
    scrolling columns the tile at the same height in the neighbouring column, else the neighbour in
    the order) as its shown member; leaving for a column of its own after it; moving one place among
    the members; ending the group, each member in a column of its own, in order. **Reading:** which
    member shows is not a saved action by itself — it is the tile's focus, as the strip's scroll and
    focus are the workspace's, and a tab switch should not be an undo step; the next saved action
    of the arrangement carries it (`Tile::active`). The other commands are one saved action each.
  - `Strip::take` keeps the shown member shown when a member before it leaves (it showed the next
    one).
  - Not yet: joining a group by dropping a tile onto another (a drop reorders columns), a member
    dragged out of the strip, the default tab strip element.
  - **Cost.** Nothing at rest or per frame; an arrangement pass also walks the tiles' members once.
  - Tests: `groups_null` `members_of_a_compact_group_share_a_tile_and_one_shows`,
    `a_tab_strip_is_an_element_kept_in_a_band_above_its_groups_tile`; `tiling` unit test (a member
    taken from before the shown one).

- **DS-88 — Scratch items (C2 d): parked until called, to wherever the user is** (`05m` §3 "parked
  off to the side until called"; the scene's `PlacementFlags::SCRATCH`). `shell::scratch`;
  `command::TOGGLE_SCRATCH`, `SCRATCH_CALL`.
  - **The flag is saved, the call is not.** `TOGGLE_SCRATCH` makes the element or window with the
    keyboard a scratch item — parked at once: hidden, out of the tiles, the keyboard back to what
    had it — or an ordinary one again, saved as its flags (DS-86's rule: only for rows whose whole
    flags the Program gave). At load every scratch item is parked.
  - **A call brings it to the canvas the user is at** (`SCRATCH_CALL`): the workspace of the output
    with the pointer — moved there on the Stage alone when it lives in another —, centred in the
    work rectangle (an element pinned to the screen: where its pin puts it, in that canvas's screen
    layer), above everything, with the keyboard. Called again while it has the keyboard, it is
    parked, back in the workspace and at the place it had, and the keyboard returns; several scratch
    items are called in turn, the one parked longest ago first. **Reading:** nothing of a call is
    saved — not the workspace, not the place: a parked item is in no particular place, and saving
    every call would fill the journal and the undo history with moves the user did not make. A
    called scratch item the user moves by hand keeps that place as its own.
  - A parked scratch item's visibility rule cannot show it; the switcher lists it and calls it.
  - Not handled: a scratch owner's cards do not hide with it (as a minimised owner's); the product's
    chooser of scratch items is an element's to make (the switcher lists them meanwhile).
  - Tests: `groups_null` `a_scratch_item_is_parked_until_called`.

- **DS-89 — The most-recently-used switcher (C2 d), and showing a placement on request** (`01`
  "Layouts"; the product's recent switcher). `shell::switcher`; `Stage::activate`;
  `command::SWITCH_RECENT`, `SWITCH_RECENT_BACK`; `UiEvent::Switcher`; `ShellRequest::Activate`.
  - **The order of use** is kept at every change of keyboard focus (one list of at most 256 rows
    reordered). The entries are the elements and windows of every canvas workspace by last use,
    then the ones never used from the top of each stacking order: not cards (their owner's), graph
    bodies, tab strips, anything pinned to the screen (always at hand) or that ignores input;
    hidden ones only when showing them brings them back — minimised, a parked scratch item, a
    compact group's waiting member.
  - **A session lasts while the chord's modifiers are held.** Run by a chord with `Ctrl`, `Alt` or
    the logo key, the command opens a session on the entry after the one with the keyboard (before
    it for `SWITCH_RECENT_BACK`); each further command or arrow key moves the choice; letting a
    held modifier go — or `Return` or `space` — shows the chosen one; `Escape` ends it with
    nothing changed, and so does the host losing the keyboard or a modal taking the keys. While it
    is open the Stage takes every key (the binding table first sees the session). Run with no such
    modifier (a button, the palette) it switches at once. Default chords: the logo key with `Tab`,
    and with `Shift+Tab` back (only chords with the logo key reach the table while something has
    the keyboard, DS-56).
  - **The list is an element's to show** (`05u` #38): `UiEvent::Switcher(Opened { entries, selected
    } | Moved { selected } | Closed { chosen })`; the session runs whether or not anything shows
    it. Content forwards it to components as a shell event when one wants it.
  - **Showing the chosen one** (`Stage::activate`, `ShellRequest::Activate` — also for a tab, a
    dock, a window list): no longer minimised (saved as its flags, the user's act); a parked
    scratch item called; its workspace shown on the output with the pointer when no output shows
    it; its workspace's tiles taken again at once, so a row just shown has its column before the
    keyboard comes; then the keyboard, which shows a waiting member and scrolls the strip, the
    camera following.
  - Also: `MINIMISE` no longer leaves the keyboard on the element it hid (it goes back to what
    had it), and clearing the minimised flag does not show a waiting member or a parked scratch
    item. An element shown again joins the strip as any row does, in a new column after the one
    with the keyboard (`tiling_null`'s per-item-states test expected it last: that came from the
    keyboard staying on the hidden element, whose column no longer existed).
  - **Cost.** One short list reordered per focus change; a pass over the canvas workspaces' rows
    when a session opens; nothing otherwise.
  - Tests: `groups_null` `the_switcher_steps_through_what_was_used_last_and_shows_the_one_chosen`;
    `switcher` and `bindings` unit tests.

- **DS-90 — Copy and paste: the Stage keeps who holds each selection, never the data; a program's
  pipe is read and written on a worker** (main's first item of round 12; `02e` §10.2, `01` §6
  "clipboard and primary selection shared between programs and native editors"). Before it, the
  Stage ignored `ShellRequest::SetSelection`, `SelectionData` and `Paste`, and the glue the
  Compositor's `SelectionChanged` and `SelectionRequested`: copy and paste did nothing in
  lince-interface, between native fields included. `shell::clipboard`; `Stage::share_selections`,
  `set_native_selection`, `programs_selection`, `paste`, `selection_requested`, `selection_data`,
  `selection_read`, `clipboard_counts`; `ProgramEv::Selection`, `ProgramEv::SelectionRead`;
  `ShellRequest::Paste { item, seq, mimes }` (Content's shape), `SetPrimary`, `PastePrimary`.
  - **Two selections, three owners.** The clipboard and the primary selection are each held by
    native content (Content's id and the types it offers), by a program (its types), or by nobody.
    The Stage is where both sides meet, so it keeps that — it is what a paste is decided against —
    and holds no data: Content keeps a native selection's text, a program its own.
  - **A native paste of native data never touches a pipe** (a copy in one field pasted into
    another, the common case inside Lince): the Stage asks Content for the data
    (`UiEvent::SelectionRequest`, the event a program's paste already used) and answers the paste
    with the same `Arc`. It works with no Compositor at all.
  - **Programs through the glue**, which owns the Compositor: `ProgramEv::Selection` announces what
    native content holds (`set_selection` / `clear_selection`) — only once the glue said it is
    there (`share_selections`, at its first dispatch, which also announces what is held by then),
    so a Stage with no glue queues nothing; `Event::SelectionChanged` → `programs_selection`;
    `Event::SelectionRequested` → `selection_requested`, the pipe kept until Content's
    `SelectionData`, then written by a worker thread of the Stage; `ProgramEv::SelectionRead` asks
    the glue to read a program's selection: it makes the pipe, calls `request_selection` and reads
    on a worker, which wakes the Stage's loop through the glue's wake pipe; `selection_read` answers
    the paste. **Reading:** the events ride `ProgramEv` (as `CanvasDrag` and `Close` do) rather than
    a new per-turn hook: `program_input` is already delegated by the Program's extension, so the
    one-off stays inside `programs.rs`.
  - **Limits** (main's rules). A read takes at most 64 MiB (`PASTE_LIMIT`, carried in the event; a
    byte more fails the paste — a cut picture or text is worse than none), gives up when the
    program writes nothing for 5 s (`PIPE_IDLE`) and after 60 s in all (`PIPE_TOTAL`); a write gives
    up the same way (`read_within`, `write_within`: non-blocking descriptors and `poll`, no
    `unsafe`). Content has 2 s to hand a native selection over; the Stage waits 70 s at most for the
    glue's answer. The waits are deadlines of the input tick (one comparison while nothing waits).
    The 64 MiB are never copied on the Stage thread: the worker makes the `Arc`.
  - **Every paste is answered exactly once** with `UiEvent::Paste`: the type as the paste named it
    and the data, or an empty type and no data when the selection is empty or offers none of the
    types asked, its owner does not answer in time, the read fails or passes the limit. Types are
    compared without case; the owner is asked with its own spelling. A paste that names no type asks
    for text: `text/plain;charset=utf-8`, `text/plain`, `UTF8_STRING`, `STRING`, `TEXT`.
  - **The primary selection** has the same machinery and two requests of its own (`SetPrimary`,
    with no types when nothing is selected any more; `PastePrimary`, a middle click). The Stage and
    the glue are complete for it; Content does not announce a field's selection nor paste on a
    middle click yet (it took the shapes for after its current item), so until then only
    programs exchange primary selections with each other.
  - **Gaps.** The clipboard is not bridged to the parent compositor when lince-interface runs nested in
    a window (copy in Niri, paste in a field inside the nested lince-interface: nothing; main's "not
    now"). The Compositor reports no `SelectionChanged` when the program holding a selection
    disconnects, as far as the Stage relies on it: a paste then asks the glue, whose
    `request_selection` fails, and is answered with nothing. Text is taken as UTF-8 whatever the
    type says.
  - **Cost.** Nothing at rest and nothing per frame; a copy is one small event for the glue; a
    paste one request and its answer; a worker thread lives for one pipe.
  - Tests: `shell::clipboard` unit tests (the type choice; a pipe read to its end, past its limit,
    left idle, past its whole time; a write to a reader, to one that never reads, to one that
    went); `clipboard_null` (field to field with no pipe and no glue, both selections, the time-out;
    the glue's part with a stand-in glue, a program's paste written to its pipe); in lince-interface,
    `programs` `end_to_end` `native_content_and_a_program_paste_from_each_other` (a real Wayland
    program, the test as Content, both selections both ways, a missing type, the program's source
    cancelled by a new native copy) and `a_field_and_a_program_copy_and_paste_each_others_text`
    (real Content: Ctrl+C in a field pasted by the program, the program's copy pasted with Ctrl+V).

- **DS-91 — The sizes asked of programs, and layout transactions (C2 g, parts 1 and 2): a program
  window's box is the size its program committed; the Stage asks, never stretches, and a layout
  that asks programs to resize is shown when they have answered** (`02c` §6.2 "Program windows",
  `05m` §3 "Several windows resized at once"; main's round-12 rules). `shell::sizing`
  (`WindowStates`, `Stage::window_configured`, `Stage::layout_transactions`);
  `ProgramEv::Configure { serial, size, states }`; the glue lines in `crates/interface/src/programs.rs`
  under main's one-off.
  - **What was missing.** The Stage had no way to ask a program for a size: `resize_row` changed a
    window row's box and told nobody, and render's `set_window_tree` set the box back to the size
    the program committed at its next tree change. A tiled program kept its own size, a window the
    user resized by an edge was a box with the old content in a corner, and a fill by flags was
    never told to the program.
  - **The model.** A window row's size is what its program committed (`set_window_tree`, as
    before). `resize_row` on a window row no longer changes the box: it *asks* —
    `ProgramEv::Configure` to the glue, which configures the toplevel (an X11 window through its
    window manager) with the size and the states: a tile on every edge, maximised, fullscreen (the
    flag, or windowed fullscreen: told it is fullscreen in its own box — DS-86's queued part),
    resizing while the pointer drags an edge; active follows the keyboard (`ProgramEv::Focus`, the
    glue). Meanwhile the window keeps its committed size with its top-left corner where the new
    box's is, and the corner follows the window when it moves. The glue answers
    `window_configured(window, serial)` when the program's commit that acknowledges that configure
    arrived (an X11 window's next commit; at once when the program already has what is asked):
    the box is then whatever the program chose, from the same corner. **Reading** (main's rule): a
    program that commits another size than asked — a terminal's cell steps, a size limit — keeps
    it: in a tile it shows at that size from the tile's top-left corner, as a native member shown
    at its natural size does; nothing is ever stretched.
  - **Once per ask.** An ask equal to the last (size in whole pixels, states) sends nothing —
    unless the program changed its size since its answer (by itself, or told by the glue, as for a
    fullscreen it asked for): then it is asked again. A window that already has the size, with
    nothing to tell it, is never asked at all. While the pointer resizes a window its asks go at
    most once a frame period, and once more at the release, no longer resizing.
  - **A layout transaction** (part 1): `arrange_ws` computes the slots and asks each program
    member for its slot's size; while any ask is unanswered no member moves — native ones
    included, compact groups' shown members and tab strips too — and all take their slots in one
    pass (`place_members`) when the last program answers, or 150 ms after it was first asked
    (`TRANSACTION_NS`; a deadline of the input tick). A new arrangement meanwhile replaces the
    wait: programs are asked again only for what changed, and each ask keeps its own deadline, so
    repeated arranging cannot hold a stuck program's neighbours for ever. A window that unmaps
    ends its part. The strip's slots, scroll and focus are those of the new arrangement at once:
    the camera's slide starts while the members wait.
  - **What is saved** is the box asked for: a resize's `Natural` and `Pos` are the size asked of
    the program and the centre it will have, not the committed box of the moment.
  - **Gaps.** (3) An early committer's new buffer shows in its old place until the others answer
    (its box already has the new size): the latch hold in render's commit path is the next step
    (main's one-off, DS-92). A program whose minimum size is larger than its slot overlaps its
    neighbour (no clip per placement yet). Free windows put back when tiling ends are asked each
    on its own, with no transaction. A size a program takes by itself keeps the box's centre, as
    before.
  - **Cost.** Nothing at rest or per frame: an ask is a map lookup and at most one event; a
    transaction is a short list and one deadline.
  - Tests: `sizing_null` (tiled programs asked once and every member placed together; a program
    that never answers and one that chooses another size; a window that unmaps; a pointer resize
    throttled, saved as asked and anchored at its corner; fullscreen by flags); `sizing` unit
    tests; in lince-interface, `programs` `end_to_end`
    `a_tiled_program_is_configured_to_its_slot_and_shown_there` (a real Wayland program: one
    configure with the tiled states, shown in its slot after its commit, told when it is no longer
    active).

- **DS-93 — Cards anchored to points of their owner (C2 i): Content gives each card's point, the
  Stage its place, clear of the owner's disc and of the other cards** (the Time Castle's floating
  cards, Life's TC39–TC46; `05ab`; agreed with Life and Content). `Arrangement::Anchored
  (AnchoredLayout)`; `ShellRequest::CardAnchors { owner, points: Vec<CardPoint> }`;
  `shell::arrange::anchored`; `stage/cards.rs` (`set_card_anchors`, `place_anchored`).
  - **The rule** (the product's, without its per-frame simulation): each card rests on its *side*
    of its point — away from the owner's centre at first — `reach` from it (30 px), pushed out
    until its box is `clearance` beyond the owner's disc (18 px), and `gap` from the cards placed
    before it (8 px), in the order of the row keys: a card that comes too near another steps away
    along the axis of least overlap, and one that finds no place in 32 steps takes the first free
    place on a spiral. Plain arithmetic, O(n²) box tests for a few dozen cards; the same input
    gives the same places. **Changed from the product (TC41), agreed with Life:** no Dynamics
    bodies and no forces running each frame — the places are computed, and nothing runs at rest.
  - **When the places are found again:** when the points change (`CardAnchors`, the whole set),
    when a card's size changes (its content's natural size: a card that grows makes room), when
    the owner's box changes, when the layout's node changes, and — in the same turn, a few dozen
    moves — while the owner is dragged, so the cards ride with it. A card with no point is hidden;
    a point with no card waits for it.
  - **The points live in a node of the owner** (`AnchoredLayout::node`; 0: the owner's own space):
    Content sends them once, in that node's space, and a node that turns carries them — the cards
    go round with it, each keeping its side relative to the node. `PropPatch::SetLocal` does it
    today; a node the Stage turns itself (DS-94) does it with no transaction at all.
  - **Dropped by the user** (a move of a card): it rests from then on on the side of its point it
    was dropped on, kept while it keeps a point. Nothing is saved and the card never becomes a
    member (TC42, TC46: `make_member` and the save both leave an anchored card alone).
  - **Strings** (TC43): with `AnchoredLayout::string`, one `Edge` from each point to its card in
    the point's colour — the Stage's edges, so nothing is encoded when a card moves. Their ends at
    the points are rows of the Stage's own, with no size and no content (never drawn, never hit),
    in an edge set apart from the owner's `SetEdges` (`owner | 1 << 31`); they go back to the
    table when the owner stops being anchored or goes.
  - **Not yet:** `AnchoredLayout::slide` is carried and not honoured — cards jump to their places;
    the Stage's row springs are the next step (Life agreed the first cut may jump). TC42's 5 px
    drag out of a card is the Stage's own move gesture (`ShellRequest::StartDrag` is still not
    handled). No opacity ramp (Life dropped it).
  - **Content's side, under main's one-off (Content paused):** `World::card_anchors(owner,
    points)`, `World::inner_slot(node)` for `AnchoredLayout::node`, the types re-exported from
    `content::place` (with DS-94's commit).
  - **Cost.** Nothing at rest or per frame. A placement pass: the arithmetic above and one row
    move per card whose place changed; a string's moved end damages its line's box.
  - Tests: `anchored_null` (cards beside their points and clear of the face and of each other, one
    with no point hidden, a card that grows, the points replaced, the owner dragged with its cards
    riding and only the owner saved; a node that turns, the side a card was dropped on kept and
    nothing saved); `shell::arrange` unit tests of the rule.

- **DS-94 — A node the Stage turns at a constant rate: Content describes the turn once, and the
  Stage writes the node only when the turn would show** (`PropPatch::Spin`, the wire shape
  approved by main; `05ab`: the Time Castle's dial as "its own node … rotated by a periodic
  animation on the Stage"; busy spinners later). `shell::spin`; `Stage::set_spin`, `spins_due`.
  - **The shape.** `PropPatch::Spin { slot, xf, pivot, rate, epoch, radius, upright }`: at time t
    the node's local transform is `xf` — its transform at `epoch`, as `SetLocal`'s — turned by
    `rate × (t − epoch)` radians about `pivot` (the parent node's space; positive is clockwise on
    the screen). `epoch` is on the clock both threads read (`lince_wire::time::now_ns`) and may lie
    in the past or the future. A later `SetLocal`, `Spin` or `Remove` of the slot replaces it; a
    rate of 0 leaves the node at `xf` and keeps nothing.
  - **Upright** (`upright: true`; asked by Life for the dial's labels, approved by main): only
    the node's origin goes round the pivot and its axes stay `xf`'s to the bit — a translation, so
    what the node holds is never drawn turned and its text keeps the exact rasters. A label is a
    node beside the dial (not inside it) with the dial's rate, epoch and radius: the same write
    rule gives it the dial's deadline, so it is written in the dial's turn, at the same instant
    and angle. **Reading:** a counter-turn inside the turning dial was the other way; it leaves a
    label upright only to within its own write cadence (0.7° at 41 px, drifting and snapping back)
    and almost never exactly upright, so always on the turned-text path — soft labels that wobble,
    and thirteen deadlines for one.
  - **The angle is computed from the rate and the time each time** (main's condition): never
    accumulated, so whatever was skipped it cannot drift. A day of a dial turning once an hour is
    24 turns to a nanoradian (unit test).
  - **Written only when it would show.** A node is written when a point `radius` px from the
    pivot would have moved half a device pixel since the last write on the largest view that
    shows the item at Live (device scale: the view's zoom and output scale, the item's own scale,
    the scale of the node's parents), and no more often than that view's output refreshes — a fast
    spinner is one write per refresh. A 240 px dial turning once an hour: one write about every
    1.2 s at zoom 1, each a table entry, the item's box (and the disc the node turns in) damaged,
    and the cards beside the node's points moved (DS-93). Nothing is encoded again; hit regions
    in the node follow because a hit maps the point through the node.
  - **The wake** (main's condition): the next write due is one more deadline of the input tick
    (`input_deadline`), no timer of its own and no polling. Between two writes nothing runs for a
    spin except, in a turn that happens anyway, one look at whether and how large its item shows.
  - **Nothing while no view shows the item at Live** — hidden, in a workspace no view shows,
    outside every view's margin (the classification's fat bounds), below Live, or wholly behind
    something opaque (read from each flat view's last classification, looked up again only when a
    view has classified since: `View::updates`): no write and no deadline. The look that first
    finds it shown again writes the angle of now. That look runs at the end of `on_mail`, which
    every turn runs and every frame begins with, before the frame classifies its views: the frame
    that shows the item again draws the current angle. For a flat view the test is the
    classification's own rule with the camera of now (`classify`), so it does not wait for a
    frame; a view in 3D lists what it draws, so there the node is written one frame after its face
    comes into view (**gap**).
  - **Shared files, additive:** `stage/mod.rs` — the `Spin` arm, one statement in the `SetLocal`
    and `Remove` arms (a node Content sets or removes is turned no more), one line in `on_mail`
    (`any |= self.spins_due()`: one branch while nothing turns); `shell/view.rs` — `View::updates`.
  - **The rounding the clock found.** A write due exactly when the rim reaches the step was put
    off by one nanosecond whenever the arithmetic rounded just under it, and each such write
    moved the cadence off its grid; a remainder under a microsecond now counts as due.
  - **Content's side, under main's one-off (Content paused):** `World::spin(node, Option<Spin>)`
    for an owner node (`owner_node`: its own chunk and inner node), sent as `PropPatch::Spin` when
    the turn or the node's place changes, and as `SetLocal` when it ends; the pivot is given in the
    node's own box (for an upright label: the dial's centre, usually outside its box). Notes in
    Content's HANDOFF.
  - **Cost.** No spin: one branch per turn. A spin whose item shows: the look, per turn; a write:
    one node's subtree recomposed (a few table entries), a damage rectangle, and DS-93's placement
    when cards rest beside the node. **Measured** (28 November, under the measuring lock, the
    `fast` profile, `spin_null` `measure_a_look_and_a_write_of_a_node_the_stage_turns`: three
    runs of 200,000 looks and 2,000 writes, the median [range]): a look with nothing due 41 ns [41–50] and a write 0.13 µs [0.13–0.15] with no card beside the
    node; with 12 cards resting beside its points, a look 40 ns [39–53] and a write 8.69 µs
    [8.52–8.98] — each card placed again, about 0.7 µs a card (load 12 during the run, the builds
    capped to one core). A 240 px dial at zoom 1 is one such write about every 1.2 s. The Time
    Castle's tick itself (147 µs about every 1.7 s before) is Life's to measure when it adopts
    the turn.
  - Tests, on the virtual clock (`spin_null`): no write before one is due, then one per half
    pixel, each the rate times the time; the cadence follows the view's zoom (0.5 s, 0.25 s, 1 s;
    below Live nothing; the angle of now at once when it is Live again); an item no view shows is
    not written however long, and has the angle of now in the turn that shows it (hidden; the
    camera elsewhere); a rate of 0, a turn whose epoch lies back, a later `SetLocal`, `Spin` and
    `Remove`; an upright node beside its dial, written at the dial's instant and angle at each of
    twelve writes with no rotation at any; hit regions and an anchored card follow each of 90
    writes of a quarter turn. `shell::spin` unit tests (the angle, the turn about a pivot, the
    upright turn, the time for an angle).

- **DS-87 and DS-89, additions asked by Elements for the tab strip and the switcher's list it
  builds** (28 November; `groups_null`).
  - **`SwitcherEvent::Opened` says the output and is sent again when the list changes.** `output`
    is the pointer's output — the one whose canvas shows the chosen entry's workspace when no
    output shows it — so the list can be made where the user is. While a session is open, an
    entry that goes (removed) or can no longer be shown leaves it, and Content hears `Opened`
    again with the entries and the choice as they then stand, once a turn at most (`Opened`
    while open is a refresh); the choice stays on its entry when that one remains, and a session
    left with no entry ends (`Closed { chosen: None }`). Before, `Recent::forget` dropped the
    entry silently and the Stage's index and an element's rows could disagree. Cost: one test per
    turn while no session is open; a look at each entry per turn while one is.
  - **`ShellRequest::JoinTile { members, into }`** (the product's "+" on a strip and "Create a
    compact group"): each listed member that is a tiled member of `into`'s workspace leaves its
    tile and joins `into`'s after the members it has, in the order given; that tile keeps showing
    the member it shows, and a joined member that had the keyboard gives it to that one as it
    hides. One saved action (the arrangement). What is listed and is no tile there — floating,
    minimised, elsewhere, `into` itself — is skipped, and a request that moves nothing saves
    nothing.
  - **A tab strip is never moved by the pointer, and stays removable.** A press on a strip's row
    always goes to its content: no gesture moves or resizes it, in edit mode either (the row is
    `tiled` for `gesture::decide`), so a tab can be clicked while editing. It stays selectable by
    the rubber band, so Delete can ask to remove it: the owner's rule is that such controls are
    ordinary, removable elements. When its item goes, its band goes; the group works by commands
    and focus until another `TabStrip`.
  - Tests: `groups_null` `tiles_join_into_one_group_by_a_request_as_one_saved_action`,
    `a_session_whose_entry_goes_tells_its_list_again_and_ends_when_none_is_left`, and in
    `a_tab_strip_is_an_element_kept_in_a_band_above_its_groups_tile` a right-button drag on the
    strip that leaves it in its band.

- **DS-92 — The latch hold (C2 g, part 3): a window that resized early for a layout keeps its old
  picture in its old place until every member takes its slot** (`05m` §3 "Several windows
  resized at once"; approved by main, with its test cases). `shell::sizing`
  (`hold_window_tree`, `latch_held`, `release_window_trees`); two hooks in render's
  `stage/windows.rs` under main's one-off.
  - **What part 1 left.** In a layout transaction (DS-91) a program that committed its new size
    before the others showed its new buffer at once, in its old place, at its new size: a window
    that jumped in size a few frames before it moved.
  - **Both are held: the tree and the latch.** While a workspace's tiles wait for programs, a
    tiled window's new tree — its size, its surfaces' sizes and offsets — is kept aside when it
    changes the window's size, is its first, or one is kept already (the newest wins): the box,
    the prims and the surfaces stay as they show. And the commits of that window's surfaces stay
    pending: the latch passes them by, so the old buffer stays current and on screen. When the
    wait ends — the last program answered, or the 150 ms are up — the kept trees go through, the
    passed-by surfaces are queued for the latch again, and the frame that places every member
    latches every new buffer: sizes, places and pictures change together.
  - **Whichever comes first, the commit or the tree.** A commit is also passed by when its
    buffer has another size than the one its surface shows and its window takes a tile of a
    workspace that waits (`Surfaces::pending_resizes`, a read-only accessor added in render's
    file): a program's resize can reach the Stage commit first and tree after, and a window no
    output shows is latched at its commit, not at a frame. The test found this: with the commit
    first and the window not yet counted on a view, the new buffer showed in the old box.
    `ask_window` reads a held window's size from its kept tree, so a re-arrangement during the
    hold does not ask its program twice.
  - **Nothing is lost while held.** A second commit during the hold replaces the pending one as
    any commit does (`supersede_pending`): the superseded buffer goes back to its program, the
    newest shows at the end. A window mapped while its workspace waits has its first tree kept:
    it draws nothing until the wait ends, then appears with the others (it joins the tiles and is
    asked for its slot like any member, with its own 150 ms). A window that leaves the workspace
    or the tiles meanwhile, or whose workspace stops tiling, has its tree put through at once (a
    sweep in the tick when no workspace waits any more).
  - **Input matches what is shown.** The box and the tree are the old ones while held, so a press
    hits the window where and as large as it shows; after the release, the new ones.
  - **A held program is not told its frame was shown** until it is: its frame callback and
    presentation feedback wait with its commit — at most the transaction's 150 ms. A program that
    paces itself by frame callbacks draws nothing more meanwhile; one that does not has its
    commits superseded, each superseded buffer released.
  - **The cost while no transaction is open** (main's condition) is one test: `transacting()` —
    whether any workspace waits — read once per latch pass and once per tree change; nothing is
    added per surface. While one is open: a map lookup per latched surface.
  - **The hooks (render's file, main's one-off; render paused):** `set_window_tree` begins with
    `if self.shell.sizing.transacting() && self.hold_window_tree(window, size, tree) { return; }`;
    `latch_surfaces` reads `let holding = self.shell.sizing.transacting();` before its loop and,
    in it, `if holding && self.latch_held(surface) { continue; }`. A note is in the render section
    of the HANDOFF.
  - **Tested and not.** `latch_null` (3 tests: two windows that resize at different times, one
    commit-first and one tree-first, shown together, with presses hitting what is shown before
    and after; a program that never commits holding the other 150 ms, two commits during the
    hold, the superseded buffer released and the shown one kept; a window mapped while a layout
    waits) and `sizing_null` passed with this code, `latch_null` 20 of 20 alone and 20 of 20
    beside eight burners. **Not run** (the owner stopped testing and measuring on 28 November):
    the shell's other suites with the hold in the tree, clippy on the final test file, lince-interface
    with it, and the cost measurement main asked for — `latch_null`'s ignored
    `measure_windows_committing_every_frame_with_and_without_a_transaction_open` is written
    (30 windows committing every frame, free and with a transaction held open) and has never
    run; a fast-profile binary of the test from before the hooks was built for the comparison
    and is gone with the build output.

- **DS-110 — Pointer chords: moving and resizing with the mouse are bound like keys** (the port of
  28 November, code only, never run; gap: `05d` §3 fixes "Mod + left / right" and says nothing of
  the product's rebinding, SK42–SK44). A mouse button is a chord's key: `command::pointer_key(button)`
  takes the keysym's place in `Stage::set_binding`, bound to `POINTER_MOVE` or `POINTER_RESIZE`
  (`Super` + left and `Super` + right by default; "back" and "forward" are either evdev code).
  `gesture::decide` takes what the press's chord drags (`Bindings::drag`) instead of reading the
  logo key. During a move or a resize another button is swallowed, press and release
  (`Seat::drag_button`), and `Escape` puts everything back — the dragged element, its companions,
  tiled members to their slots — with nothing saved (`cancel_manipulation`).
  - *Numbering:* the numbers right after DS-94 are used by the Compositor's one-off in shell's
    files (a program's own move, resize and dialogs); the port's decisions start at DS-110 so the
    two never collide.
- **DS-111 — Size steps and the tile-height cycle** (`shell/tiling/steps.rs`; gap: the design
  names the commands, not their rules). `ITEM_WIDTH_SHRINK/GROW`, `ITEM_HEIGHT_SHRINK/GROW` and
  `ROW_HEIGHT_NEXT` act on the element with the keyboard, else the one selected. A tiled member
  in scrolling columns: its column's width or its tile's height in pixels, one step
  (`Stage::set_resize_step`, 64 px by default; the product's `resize_step`); the cycle takes the
  next height of the workspace's width presets read against the work height (deviation: the
  product kept a second list of height presets with the same defaults; the scene's arrangement
  has one list). Free or floating: its own box, the top-left corner staying put, saved as a
  resize. A lone tile, a row, a column or a grid, a filled or pinned element: refused with the
  rule (`UiEvent::CommandRefused`).
- **DS-112 — Pin to screen / Unpin and the stacking order as commands** (`shell/screen/stacking.rs`;
  parity EM28). `PIN_TOGGLE` acts on the selection with its groups (else the keyboard's element):
  all pinned → each back to the canvas at the point under it (`Pin(None)` and its `Pos` saved);
  else each one not pinned is pinned where and as large as it shows (`pin_where_shown`: the
  anchor is the fraction of the free room its box sits at, so it keeps its place on another
  screen; the scale is its size on screen over its natural size). `BRING_TO_FRONT`,
  `BRING_FORWARD`, `SEND_BACKWARD`, `SEND_TO_BACK` reorder them inside their layer of their
  workspace's stacking order (`restacked`), saved as `SceneOp::Stack` bottom to top. A graph's
  card, a filled element and one that follows a window cannot be pinned.
- **DS-113 — Focus rules beside the click: the toggle, memory per workspace, the pointer**
  (`shell/focus.rs`; the product's `FocusPolicy` and keyboard rules live in `lince_wire::input`,
  unchanged). `FOCUS_TOGGLE` gives the keyboard up, or gives it to the first selected element,
  else the workspace's last (the switcher's order of use read per workspace — no second list),
  else the one nearest the view's middle. A workspace switch that hides the focus gives the
  keyboard to the shown workspace's last (was: to nothing). `pointer_follow`: what the pointer
  crosses onto takes the keyboard, only at the crossing (so a key's focus is kept while the
  pointer rests), never in edit mode, a gesture, a capture, a modal, the switcher, with a key
  held, or for what the switcher would not list. `warp`: after a key command's focus and once the
  view rests, the pointer goes to the element's middle through `Host::warp_pointer` (default:
  cannot; the physical session's host can). `click` off: a press focuses only a control that
  takes text or focus. A chord with the logo key that text editing keeps (`Mod+Backspace`, the
  product's "Focus / Unfocus") passes to the bindings when no text field has the keyboard
  (deviation from `05d` §6's reservation, which made the default binding unreachable while
  anything was focused). `Stage::set_keyboard_settings` applies the product's keyboard rules.
- **DS-114 — The monitor commands** (`shell/monitors.rs`). The output on a side is the nearest
  one whose middle lies that way in the host's plane (`Host::output_origin`; default: a row in
  index order). Focus: the pointer there when the host owns it, the keyboard to that workspace's
  last. Item and column (the product's "row"): the move to another workspace (DS-78), to the
  workspace that output shows. Workspace: the two outputs trade the workspaces they show.
- **DS-115 — Compact groups from chosen items** (`shell/tabs.rs`, `tab_gather_command`). The
  product chose members in a chooser; on the new core the selection is the choice: `TAB_GROUP`
  ("Create a compact group") and `TAB_ADD` ("Add items to this compact group") put the selected
  tiled members into the tile of the element with the keyboard (else the first selected) through
  `join_tile`; the first needs a tile that is no group yet, the second one that is. Refusals in
  the product's words where it had them.
- **DS-116 — A drag resting over a workspace's preview opens that workspace** (OV: the Overview
  hover delay; `shell/preview_drag.rs`). While a program's drag is under way, the preview under
  it is noted with the time it came over it (`drag_over_previews`, from `drag_event`); after the
  hover delay (`Stage::set_preview_hover_delay`, 100–2,000 ms, 400 by default) the output's canvas
  shows that workspace and Content hears `CLOSE_OVERVIEW`, the drag going on. One deadline in
  `input_deadline`; nothing runs without a drag over a preview. No outline is drawn on the
  hovered preview (that is drawing; left).
- **DS-117 — Touch screens and tablets: the preferences are the host's to apply** (the product's
  `AbsolutePreference`, in `lince_wire::input` with its rules). `Stage::set_absolute_preferences`
  checks them and hands them to `Host::set_absolute_preferences` (default: nothing). The
  physical-session host (`crates/host-drm`, edited under the port's order) keys every touch and
  tablet event by its device (`device_key_of`: the name with the vendor and product ids — two
  devices of one model share a preference; the product's udev serial and path need `unsafe`,
  which that crate denies), maps the device to the output its preference names when it is on
  (else as before), applies the calibration to the normalised point (on top of libinput's own),
  and sends a tool's button as a pointer button at the tool's point — the preference's choice,
  else right, middle and "back" for the stylus's three (was: dropped). **Never run: only the
  owner can check it, on a TTY with such a device.** The nested host has no such devices.
- **DS-118 — A held chord repeats the commands the Program marks** (the old
  `host/src/external.rs`: brightness and volume; added by the Program workstream, round 15, the
  shell having no agent). `Stage::set_repeating_commands` marks command ids
  (`input/bindings.rs`, `Bindings::set_repeating`). A press that sends a marked command to
  Content (`bound_key`, the branch the Stage does not run itself) arms it: after the keyboard's
  repeat delay, then at its rate, the input tick sends `UiEvent::Command` again
  (`Bindings::take_held`; `input_deadline` wakes the loop for it). **Any other key event ends
  it** — a press, a release (the chord's own, a modifier's), the releases of a host that lost
  the keyboard: every key goes through `bound_key` first, which cancels before it decides. So a
  repeat never outlives its key, whatever the modifiers did to the keysym meanwhile. With the
  keyboard on native content the key's own repeat runs the chord again as before and re-arms
  this one, which then never comes due: one command per repeat, not two. Rate 0 repeats nothing.
  **Hardware keys are the desktop's whatever has the keyboard** (`bindings::hardware_key`:
  XF86's block and `Print`, in `desktop_chord`): before, a brightness, volume, media or
  `Print` key without the logo key went to the focused element or program and its bound
  command never ran. Unbound, such a key still goes on to the focus. **Never run.**
- **DS-119 — A workspace's background is set by the Program** (`Stage::set_background`, the old
  `canvas_background.rs`; same round). It sets `Workspace::background` (spacing, thickness, two
  colours) and damages the outputs that show the workspace when something changed; a value that
  is not finite, or a spacing or thickness that is not positive, keeps the one it had (the grid
  divides by the spacing). The pattern's strength is not in `Background`: `GridParams::strength`
  exists and fades the grid with zoom, so it is one field and one multiplication in
  `stage/compose.rs` — render's file, left to render.
- **DS-120 — The tiling window gap is one setting, set alone** (`customization/layout.rs`;
  `Stage::set_tiling_gap`, `shell/tiling/steps.rs`). The product has one gap (0–256 px) for every
  workspace; the Stage kept a gap per workspace, taken only inside a whole saved arrangement. The
  setter keeps the user's gap in `Tiling::gap`, gives it to every strip and rearranges the tiled
  workspaces at once. While it is set it stands over the gap of an arrangement given later
  (`set_arrangement`, an undo's replay) and is the gap of a strip made later (`tiling_on`); a
  Stage never given one keeps each arrangement's own. Nothing is saved by the Stage: the setting
  is the Program's (`tiling.gap` of the scene, `crates/interface/src/theme.rs`). **Never compiled or
  run.**
- **DS-121 — The gesture settings are the user's, live** (`05d` §10; `GestureSettings`,
  `Stage::set_gesture_settings`, `shell/workspaces.rs`). *Enabled:* off, the Stage keeps no
  swipe — three and four fingers go to the window under the pointer like any other gesture;
  turned off during a swipe, the swipe ends and a workspace slide springs back. *Sensitivity*
  (10–800 %): the fingers' deltas are multiplied where they arrive (`pointer_gesture`), so the
  direction's decision, the pan, the slide, the Overview swipe and the release speed all carry
  it (the constant `SENSITIVITY` is gone). *Threshold* (16–400 logical px): the travel past
  which a lifted slide or Overview swipe commits; **none keeps `05u` #33's quarter of the
  output**, which stays the Stage's default — the product's fixed 80 applies only once the
  interface file names a threshold (the editor writes one at its first save). The fast release
  commits as before. Overview's edge scroll speed is Content's
  (`lince_workspace::overview::set_edge_speed`), not the Stage's. **Never compiled or
  run.**
- **DS-122 — Placements slide to their places, stepped like a turning dial**
  (`AnchoredLayout::slide`, `time_castle/motion.rs`, TC41; `shell/slides.rs`). The note below
  left sliding for "a spring stepped at the frame latch". Reading: the Stage already moves
  placements outside the frame path in two ways — a pointer's drag writes a root per motion
  event, and a dial's turn writes a node at a deadline of the input tick (DS-94) — and a frame
  shows whatever the roots hold when it latches. A slide is the same: two critically damped
  springs in closed form (the camera's `Spring`, ω 12), evaluated at the clock's *now* at the end
  of `on_mail` (`Stage::row_slides_due`), at most once per refresh of the fastest output that
  shows the workspace; the next step is one more deadline of `input_deadline`. Nothing is
  accumulated, so a late or skipped step costs nothing but that step. Nothing runs at rest, and a
  placement nobody can see takes its place at once.
  - **Who slides:** an anchored owner's cards when its layout says `slide` (the Time Castle's
    "Card physics"): a changed point, a card's new size, a card dropped by the user. A card
    that appears (it was hidden) appears at its place. A place under 1 unit away is taken at
    once.
  - **Who rides:** when the owner moves under the pointer or its node turns
    (`anchors_ride`, `anchors_follow`), its cards go with it as before, and a card that is
    sliding has its springs carried as far as its place moved (`ride_row_to`) — it keeps
    sliding, relative to the owner.
  - **The pointer wins:** a card the user picks up stops sliding.
  - **What it is not:** card physics. The product let the cards push apart as bodies for 8 s; here
    the arrangement (`shell::arrange::anchored`, DS-93) already keeps them apart and the slide
    only carries each to its place. Tiles sliding to their slots can use `slide_row_to` the same
    way; not done.
  - **Not built: the bands' own motion** (TC37: a band falling in from 72 px and fading, falling
    out over 700 ms, blending to a new lane). The bands are strokes of one node drawn by Content
    (`crates/life/src/castle/mod.rs`); moving one needs each band in a node of its own and
    a node ease on the Stage (a `PropPatch` beside `Spin`: transform and opacity from one value
    to another on a spring, stepped by the same look as a slide), with Content keeping a leaving
    band's node for the 700 ms. No GPU-path code is needed; it is the Time Castle's drawing that
    has to be split. **Never compiled or run.**
- **DS-123 — A container of authored placements** (`layout/engine.rs`: a Sand that lays out the
  canvas items inside it; `lince_wire::container`, `shell/containers.rs`). The Stage arranged
  only what an owner spawned (cards) and tiled workspaces; nothing laid out elements the user
  placed. Reading of the product's engine on the new core:
  - **Two facts per element, both the Program's to keep:** its rules (`LayoutRules`: each axis
    Fixed, Fit or Fill with a minimum and a maximum; the flow of what is inside it — Free, Row,
    Column, Grid with its columns; padding, gap, overflow) and the element it is inside
    (`Stage::set_layout_rules`, `set_layout_parent`). Any element can hold others, not only a
    Sand: the Stage does not know what a Sand is.
  - **The solver** is the product's three passes (inside out, outside in, inside out) over the
    tree's boxes, as a pure function (`containers::solve`); a tree is solved whole, eight deep
    at most, only when a rule, a membership, a member's content size or a user's drop or resize
    changed it (`owner_moved`, `card_natural_size`). Placing is `resize_item` and `move_item`
    per member that changed: no frame-path code, nothing at rest.
  - **Fixed is the element's own box** (no size in the rules: a user's resize of a fixed member
    is its new size). **Fit** of an element that holds nothing is what its content reports.
  - **A dragged container carries what is inside it** (`layout_ride`, from `anchors_ride`):
    offsets added to its corner, no solving.
  - **Order is where the user drops:** members flow in the order they were put in, and a member
    dropped inside a row, a column or a grid goes before the first member whose centre lies
    past its own. The order is not saved by the Stage; the Program gives members in the saved
    scene's order (a dropped order is lost at a restart until the Program keeps one).
  - **Not built: overflow** (built since: DS-134). Clip and Scroll are carried and saved; every member shows whole. A
    member cut by its container's box needs the placement-level clip (`Placements::clip`, a
    `ClipGpu` slot in the root record), which no code sets today — render's shader path, never
    drawn with, so it is not switched on from here (the port's rule on unvalidated GPU paths).
    Scroll is that clip plus an offset the Stage owns, added to the members' corners in
    `layout_solve`, moved by the wheel over the container (`pointer_axis`). Program windows are
    not members (their size is asked, not set: DS-91's wait would join the solve).
  - **Never compiled or run**; the solver's cases are unit tests in the file.
- **DS-124 — A host's close reaches the Program, and a host can hide and show its windows**
  (`tray.rs`: the window closed to the tray; `Host::set_shown`, `host::Shown`,
  `Stage::take_close_request`, `Stage::set_host_shown`). `HostEvent::Close` only set a flag
  nothing read, so a closed window and the physical session's exit chord did nothing.
  - **The close is the Program's to decide.** The Stage keeps the flag and hands it over once
    (`take_close_request`); the Program's extension asks after every turn (one relaxed swap)
    and either hides the window or ends the run (`crates/interface/src/tray.rs`).
  - **Hiding is the host's.** `set_shown(false)` answers `Unsupported` (no window: the
    displays, a host without pictures, a lost surface), `Asked` (the parent may not obey) or
    `Done`. A host that really hides reports its outputs unpresentable until they are back,
    so nothing is composed for a window nobody sees.
  - **The nested host, gate closed (a normal start):** the toolkit cannot hide a Wayland
    window, so it asks the parent to minimise (`xdg_toplevel.set_minimized`) and goes on
    presenting; a parent without minimised windows (niri) leaves the window where it is.
    Showing passes on the activation token the desktop gave with the user's click
    (`xdg_activation_v1.activate`, bound on the tap's queue), else asks for attention.
  - **The nested host, gate open (`window-unmap`):** the window is unmapped by a commit with
    no buffer, under its live swapchain — no window, swapchain, present thread or seat is
    made again (the interface this replaces destroyed its window; here that would be the
    swapchain). Two orders matter, and both are the host's: no buffer may be committed after
    the unmapping commit, so the Stage is told first, in one `poll`, and the windows are
    unmapped in a later one, once every present on its way was followed by its acquisition
    (`Out::in_present`); and none may be committed before the parent's new configure is
    acknowledged, which the toolkit does when pumped and tells nobody, so the host counts
    three round trips after the commit that asks (`REMAP_ROUND_TRIPS`) before the outputs can
    present. A frame presented while unmapped would be a protocol error that ends the
    connection: `present` refuses it as never shown.
  - **Not done:** destroying and re-making the window (no need); the decoration mode and the
    app id are not set again after an unmapping (the window has neither).
  - **Never compiled or run.** The gated path must be validated on lavapipe, and on a parent
    compositor that is not the owner's session, before its first use on the real GPU.
- **DS-125 — Display magnification is the host's: the Stage composes the same picture**
  (`crates/host/src/magnification.rs`, `mapping.rs`, `crates/park/src/desktop/magnification.rs`;
  `lince_wire::magnify`, `Host::set_magnification`, `Stage::set_output_magnification`,
  `output_magnification`, `pointer_output`). The product enlarged an output by composing it
  again through a mapping. On this core that would touch every view's projection, the text
  contexts, the damage, the cursor and the hit tests. Instead:
  - **The rules are data** (`lince_wire::magnify`): the range (1 to 4), the step (0.25), the
    part of the picture a factor shows around a point, and the whole mapping between logical
    px, the picture and the display with quarter turns, both ways. Engine-free, with tests.
  - **The host shows the part.** The physical session sets its primary plane's source
    rectangle and lets the display scale (host-drm's H-27): no GPU-path code. A window host
    cannot (its magnification is its parent desktop's) and says so.
  - **The Stage** validates the factor, asks the host, remembers what was taken and redraws
    the output once so the host's next commit carries the part. Pointer coordinates stay the
    picture's, so input, hit tests and layout are untouched.
  - **Quarter turns are rules only**: no host turns an output yet.
  - **Never compiled or run.**
- **DS-126 — A display mode changes only as a trial with a deadline the Stage owns**
  (`crates/host/src/display.rs`, `layout/desktop/monitors.rs`; the Compositor's hand-off §6c;
  `Host::output_modes`, `Host::set_output_mode`, `Stage::try_output_mode`,
  `keep_output_mode`, `revert_output_mode`, `output_mode_trial`, `MODE_TRIAL_NS`).
  - **One way in.** `try_output_mode` is the only caller of `Host::set_output_mode` besides
    the revert. It picks a mode the host lists (the size, the nearest rate or the fastest),
    records the mode shown, arms the deadline (15 s, the product's), and only then asks the
    host. If the host refuses, the trial is dropped: nothing changed.
  - **The deadline is the Stage's**, not a component's or the Program's: `input_deadline` wakes
    the loop for it and `mode_trial_tick` (in `input_tick`) puts the mode before back. A
    Content thread that hangs, a component that is closed, a Program that forgets: the mode still
    goes back. A host that refuses the revert is asked again every second.
  - **Keep** only disarms the deadline. **Nothing is saved**: the Program saves no mode and
    no host is given one at start, so a mode the display cannot show can never be the mode
    the next start begins in.
  - "Test" of the product's contract is the trial's own check (a mode the display does not
    offer is refused before anything changes); the host's kernel test runs inside its mode
    set (host-drm's H-28).
  - **Not built:** rotation, colour mode, an output turned off, an arrangement of several
    outputs tried at once, Identify (ordinary content pinned to each output; no host call),
    position and adaptive sync while running. One trial at a time.
  - **Never compiled or run.**
- **DS-133 — A whole display arrangement is one trial with one deadline; a display's saved
  choices need none** (`crates/host/src/display.rs`, `layout/desktop/monitors.rs`; the
  Compositor's hand-off §6c; `stage/displays.rs`: `OutputAsk`, `plan`,
  `Stage::test_arrangement`, `try_arrangement`, `keep_arrangement`, `revert_arrangement`,
  `arrangement_trial`, `set_output_saved`, `output_state`; `host::OutputState`,
  `OutputChange`, `Host::output_state`, `Host::change_output`). What DS-126 left.
  - **The contract's shapes are kept.** `OutputAsk` is the old `OutputSettings` (on or off,
    mode, position, scale, rotation, adaptive sync) by output index; Test, Preview, Keep and
    Revert are the old `DisplayAction`s. The old request ids, responses and the snapshot are
    not: the Program asks on the Stage thread and has its answer at once.
  - **One deadline for everything that can leave a display dark or unreadable.** A display
    turned off or on, a mode, a turned picture, and any arrangement of several displays change
    only inside `try_arrangement`: it checks the whole arrangement first (`plan`, pure), arms
    the deadline (15 s, as a mode's), and only then asks the host, one change at a time, each
    with the change that puts it back recorded before it is asked. A change the host refuses
    puts back at once what was changed before it. The Stage's tick undoes everything at the
    deadline, newest first; a step the host refuses then is asked again every second, the
    others are not held up by it. One trial at a time, DS-126's single mode included
    (`try_output_mode` refuses while an arrangement is tried, and the reverse).
  - **Never the last display.** `plan` refuses an arrangement that leaves no display on, and
    orders the steps so that none in between does either: displays turned on first, turned off
    last. The host refuses it again on its own (host-drm H-29).
  - **"Test" changes nothing**: it is `plan` alone — the displays exist, none is named twice,
    one stays on, each mode is one its display offers, scales and places are in range. Whether
    the display hardware takes a change shows only in a preview (the host's own kernel tests
    run inside its changes).
  - **Scale, place and adaptive sync need no trial when they are the saved choice**
    (`set_output_saved`): a host takes each without a mode set — it lays out again, or tests
    the change with the display hardware and leaves everything as it was when that refuses —
    and they were given at start already. `OutputChange::needs_trial` names the two that are
    refused there (off or on, a turn). Inside an arrangement they go back with the rest.
  - **Nothing only tried is saved**, by the same reasoning as a mode's: the Program saves no
    mode, no display turned off and no turn, and no host is given one at start; "Keep
    arrangement" saves each display's scale, place and adaptive sync only.
  - **Identify needs nothing here**: it is ordinary content (`lince-desktop-settings`'s
    `identify`), one pinned element per display in the workspace that display shows.
  - **A turned picture is the host's** (a plane property after the kernel's test, H-29): the
    Stage composes the same picture and draws nothing turned, so there is no new GPU path.
    **Quarter turns are the host's too** (host-drm H-30, 28 November night): the host
    describes the output with its sides exchanged and the Stage draws that picture as it
    draws any output of that size; `plan` and the trial already carried every
    `QuarterTurn`, so nothing here changed. A turn drawn by the Stage (for hosts whose
    planes cannot turn) would be a GPU path: gated, validated on lavapipe first. Not built.
  - **The colour mode is stated by the editor, not carried here**: every host composes SDR
    sRGB, and the old page's HDR10 is a rendering path in another colour space, not written
    blind (`crates/desktop-settings/HANDOFF.md`, "The displays together").
  - **Not built:** putting a trial back at
    the Stage's shutdown (the next start begins from the saved choices, which hold nothing
    tried); a display that is off keeps its workspace, which is unreachable until it is on
    again.
  - **Never compiled or run**; `plan` has five unit tests beside it.
- **DS-130 — A drawn Area makes the canvas items in its reach bodies, and only while it is on**
  (the product's `area_effects.rs`; `shell/area_bodies.rs`, `stage/cards.rs`; numbered from 130
  because DS-124 and DS-125 were taken by other workstreams while this was written). Dynamics'
  Area rules act on bodies, and only an owner's cards were bodies, so a drawn Area's forces,
  sorting, size multiplier and immunity reached cards only. The product makes every canvas item
  a body (`01` "Canvas items are bodies and collide with each other, except within one group").
  Here an item is a body **only while a drawn Area that is on can reach it**: a workspace with no
  drawn Area runs exactly the code it ran before, and nothing is simulated for items no Area can
  touch.
  - **Who:** an element of a canvas workspace that is saved (it has a persistent id), shown, on
    layer 0, lying flat and unscaled, whose box meets a drawn Area's reach — the Area's rectangle
    grown by the reach radius (a square reach: the larger half-side plus the radius both ways);
    every such element for an unlimited reach. Never a program window, a card, an owner (an Area
    element is one), a container or its member, anything of a tiled workspace, pinned to the
    screen or to a window, minimised, maximised, fullscreen, a scratch item, a tab strip, or one
    that ignores input. An element fixed in the world (`WORLD_PINNED`) is a pinned body (R27).
    The saved-id rule keeps what Content declares for itself (popups, the drawing layer) out.
  - **When:** a drawn Area comes, goes, moves or changes (`set_owner_areas`, `owner_moved`, the
    owner's removal); an element is named, shown, hidden, declared again or moved to another
    workspace; tiling ends. Each only marks the workspace, and the marked workspaces are looked
    at once at the end of the turn's `on_mail` (`area_bodies_due`), after the Program's whole
    addition (its pin, its layer, its owner) is in. The user's drop is looked at at once
    (`placements_changed_by_user`). With no drawn Area on, every hook is one branch.
  - **Leaving at once** where the element becomes something an Area must not move: an owner or
    a card (`spawn_cards`, `set_owner_areas`, `arrange_cards`, `set_card_anchors`,
    `bind_member`), a container or a member, a row moved to another workspace, a workspace
    tiled. Otherwise at the next look, and when the world rests (a body no Area reaches any
    more).
  - **Authority:** `Physics` while a body (it glides like a card; the switcher still lists it),
    `Authored` again when it leaves. Only an `Authored` row is enrolled, so there is nothing
    else to remember.
  - **The pointer:** `is_graph_body` says yes for such an element, so `hold_body`,
    `release_body`, `body_resized`, an undo's replay, its group in Dynamics and the wait for
    `DynEvent::Removed` before its row is given back are the cards' code. The three refusals and
    the tile test that mean "a graph's card" ask `is_graph_card`. A released body keeps the
    drag's speed, as a card does; an element dropped out of every reach stops being a body at
    the drop and stays there.
  - **Leaving is finished by Dynamics' word** (`area_bodies_removed`): a snapshot published
    before the body went may still write its pose and the Area's scale, so the scale is put
    right again and the place saved when `Removed` comes.
  - **Saving:** `SetPlacement { Pos }` for the bodies that moved since they were last saved,
    when their world goes from awake to settled and when a body leaves: one batch with undo
    group 0 (`save_unattended`). The user's own drop is saved by the action as before.
  - **Records:** `Stage::set_item_record` (`ShellRequest::ItemRecord`, `World::item_record`)
    names the Record an element shows; the Program names it for the Record components' items. An
    element with none is sorted, scaled and shielded, never pulled (R44).
  - **What it costs the user to know:** bodies collide. Elements that overlap inside a drawn
    Area's reach are pushed apart when the Area is switched on, as the product's are; members
    of one group never collide (DS-50). An element standing in 3D, turned or scaled is left
    alone (Dynamics publishes a body's pose with the Area's scale only).
  - **Not done:** an element is not enrolled while the pointer drags it into an Area, so its
    crossing is not reported (appearing inside is no crossing): Record changes on entry fire for
    cards and for elements that are bodies already. An Area element moved to another workspace
    keeps its Area in the old workspace's world (`set_owner_areas` names the world once; older
    than this decision).
  - **Never compiled or run**; the reach arithmetic and the marks are unit tests in the file.
- **DS-131 — A node eases to its place, stepped like a sliding placement** (`PropPatch::Ease`,
  `shell/ease.rs`; the Time Castle's bands, TC37, the product's `time_castle/motion.rs`). DS-122
  left the bands' own motion: they were strokes of one node. A node can now be given a move
  once: its local transform and opacity at the start, the ones it ends with, a spring's
  frequency (1–120 per second) and the moment it starts.
  - **How it moves:** a critically damped spring in closed form from 1 to 0 (the camera's
    `Spring`) says how much of the way is left; the transform is weighed entry by entry between
    the start and the end, and the opacity likewise. A move and a uniform scale about a point
    are exact (a dial's band at another radius is its arc scaled about the dial's centre); a
    small turn is near enough. Computed from the clock each time, never accumulated.
  - **When it is written:** at the end of `on_mail` (`eases_due`), at most once per refresh of
    the fastest output that shows the item's workspace; the next step is one more deadline of
    `input_deadline`. Nothing runs once it has arrived (under 0.2 % of the way left: the end,
    exactly), and a node nobody can see takes its end at once. A step is the node's table
    entry, its opacity, and the damage of the item's box grown by the ease's `reach`.
  - **What replaces it:** a later `SetLocal`, `Spin`, `Ease` or `Remove` of the slot. The node
    keeps the end's opacity.
  - **Content:** `World::ease(node, Option<Ease>)` on an owner node, the transforms given over
    the node's own box (`Ease::PLACE`, `moved`, `scaled`, `turned`); `owner_props` sends it as
    it sends a turn, and again when the node's place changes (the move goes on from the clock).
    A node the Stage turns is not eased; a node inside a turned one is (a band on the dial).
  - **The Time Castle** (`crates/life/src/castle/bands.rs`): a node per band under its
    layer; fall-in from 72 px outside with a fade, fall-out the same way with the node kept
    700 ms, and a blend from the old lane or time. ω 12: done in about 0.7 s.
  - **Placement motion only:** two table writes per step, no shader, pass or device command.
    Whether a node's opacity fades what it draws is render's existing `SetOpacity` path.
  - **Never compiled or run**; the weighing and the spring's timing are unit tests in the file.
- **DS-134 — A container's overflow: Scroll is an offset of its members, Clip a rectangle in
  each member's root, and the clip is gated** (`shell/containers.rs`; the product's
  `layout/engine.rs`; what DS-123 left). Overflow is per axis (`LayoutRules::overflow`).
  - **Scroll is placement work.** A container keeps an offset (`Layouts::scroll`), taken from
    every member's place when the member is placed (`layout_solve`, `layout_carry`) and added
    back when a place is read from where a member stands (`layout_moved`, `set_layout_parent`),
    so a member's kept offset is always the unscrolled one. How far it goes is what the
    members' extent has past the container's size on its scrolling axes (`scroll_max`, found
    at every solve, which also brings the offset back inside it). The wheel: over a member or
    over the container, where no region of the element takes it, the nearest container outward
    that scrolls and can still move takes the step (`layout_scroll_by`, the rule scrollers
    inside an element follow); at every limit the wheel ends there and the canvas does not
    zoom. A container whose own box lets the pointer through is found by its box
    (`layout_wheel_in`: the topmost one under the point that its view draws at Live). A step
    carries the members as a drag of the container does: one root write per member, no solve.
    The offset is not saved, and the Program is told nothing.
  - **Clip is one rectangle per member, in the member's own space.** The shader reads a
    root's clip in that root's frame (`prim.wgsl`: `clips[root.m0.w]` against `rf`), so a
    container's box cannot be one record shared by its members, as DS-123 guessed: each cut
    element has a record of its own in the Stage's part of the clip table, holding the
    container's box seen from that element (`clip_rect`). Every container above that clips
    or scrolls on an axis cuts on that axis; boxes one inside another meet in one interval
    per axis (`cut_below`), so nesting needs no second record. An axis nothing cuts reaches a
    million px past the element. Because the record is in the element's space, dragging a
    container rewrites nothing: the cuts ride with the members. They are rewritten at a solve
    and at a scroll, only where the rectangle changed.
  - **The member under the pointer is lifted:** while it is dragged it has no clip (it can be
    carried out of the container and seen), and takes its cut again when it is dropped.
  - **A cut member is hit only where it shows** (`layout_shows`, one line in `hit_in_view`):
    the part cut away lets the pointer through to what lies below.
  - **Gated.** The root-level clip has been in the shader since the first rounds and no frame
    has ever drawn with it, so it runs only with `LINCE_UNVALIDATED_GPU=1`
    (`unvalidated::path::PLACEMENT_CLIP`). Off: `layout_clips` returns at once, no record is
    allocated, every root's clip slot is 0, members show whole — scrolled or not, which looks
    odd (they slide past the box) and is what the owner's order for this port asks for. The
    Layout panel says which holds (`layout_container::overflow_note`).
  - **Limits:** an element standing turned is never cut (its frame is not the container's);
    program windows are not members; a spatial view picks without the cut; when the Stage's
    clip slots run out an element shows whole (16,639 slots, shared with stand-in titles).
  - **Never compiled or run**; the arithmetic (`scroll_max`, `scrolled`, `clip_rect`,
    `cut_below`, `extent_of`) is unit tests in the file.
- **Was not built before DS-122: `AnchoredLayout::slide`** (`time_castle/motion.rs`). Cards jumping to their places
  is all the Stage does; sliding them needs a spring for placements stepped at the frame latch,
  which the Stage has for cameras only (the same gap as "tiles sliding to their slots"). A timer
  in the input tick would step off the frame clock. Left for the round that builds that spring.
- **DS-135 — The levels' hysteresis is the camera's, not each row's; a zoom that settles off its
  last classification is classified at rest** (`shell/view.rs`, one condition in
  `stage/compose.rs`; the camera bug's second cause, 29 November).
  - **What was wrong.** Each row's level remembered its previous one: Live stayed Live down to a
    content scale of 0.36, a row without Live needed 0.45. A row coming into view has no previous
    level, so in the band between the two it was a summary while the rows already in view, at the
    same scale, stayed Live: the Kanban capture zoomed 1 → 0.48 → 1 → 0.4 and the columns not seen
    at zoom 1 came in as dark summary boxes beside the Live ones, until a zoom past 0.45. The same
    zoom showed the same element two ways by where the camera had been. And a zoom that stopped
    within 3 % of its last classification (0.44 → 0.452, across the threshold) was never classified
    again: Summary at rest where Live was due.
  - **Decision.** A view keeps one reference zoom (`hyst_zoom`) that follows the zoom with the
    hysteresis as play — up with a zoom in, down only past `zoom / 0.8` — and every row is
    classified, and its demand decided, with no memory of its own, at its size and scale times
    `hyst_zoom / zoom` (1 to 1.25). For a row in view throughout this is exactly the per-row rule
    (Live from 0.45 up, kept down to 0.36, the label and demand thresholds the same); a row coming
    in gets what its neighbours of the same scale have. `View::settled_off_scale`: the frame the
    zoom settles (SCALING cleared) at another zoom than the last classification classifies once.
    `promote_core` and the spin's rate rule (`spin.rs`) use the same factor.
  - **Given up:** hysteresis against a row's own scale changing (an Area's scale, the governor's
    bias): it acts on the camera only. Neither jitters as a pinch does.
  - **Cost:** one multiply per row classified; one comparison per frame per view; one
    classification at the end of a zoom that stopped short of 3 %. Tests:
    `camera_cull_null` `columns_a_zoom_brings_into_view_are_drawn_at_the_level_their_scale_calls_for`
    and the level check at rest in its other two; unit tests
    `a_row_a_zoom_out_brings_into_view_takes_the_level_of_the_rows_already_in_it`,
    `a_zoom_that_settles_within_three_percent_of_its_classification_is_classified_at_rest`.

## Round 3: Stage · render (pictures, capture, explicit sync, the 3D world)

- **DR-1 — A picture is prepared on a worker: its texture, its upload buffer and its mips**
  (gap: C7 point 3 and wire's `ShellRequest::Image` say what lands, not where the work runs).
  The image worker allocates the texture (`R8G8B8A8_SRGB`, a full mip chain) and a host-visible
  upload buffer, copies level 0 and builds every further level on the CPU in linear light: each
  byte decoded through a 256-entry table, 2 × 2 blocks averaged, encoded through a 65,536-entry
  table; alpha averaged linearly; a last odd row or column folds into its neighbour's block. The
  Stage thread only places the texture in the array and records copies. Allocating tens of MiB
  and building a 4096² chain (tens of milliseconds) never runs on the Stage thread; a chain of GPU
  blits would put about 4 ms of copies for one such picture into a single frame.

- **DR-2 — The texture array has 4,096 elements** (was 256, D-67). Program buffers, shared-memory
  windows and Content's pictures share it; Content keeps hundreds of pictures resident under its
  256 MiB budget. The set is still rewritten whole when a texture comes or goes (D-04), at most
  once per frame: 4,096 image descriptors per rewrite. Start-up checks
  `maxPerStageDescriptorSampledImages`. Should the rewrite show in the frame time, the remedy is
  update-after-bind of single elements, with indices then reused only after their last frame.

- **DR-3 — Uploads are paced: at most 4 MiB of bands per frame, and the frame that records the
  last band switches the record** (C7 point 3, Content's needs 1, 2 and 5). Bands are rows of one
  level (at least one row, so a wide level still progresses), pictures in the order they became
  ready. While bands wait, output 0 composes even with no damage (an upload-only frame acquires
  and presents like a frame that only uploads glyph rasters). The switch and the damage of the
  slot's chunks happen inside the frame's recording, before its damage region is taken, so that
  frame shows the picture; a frame abandoned after recording bands undoes its switches and its
  bands are recorded again. A 4096² picture with its mips (85 MiB) lands in 22 frames. The old
  texture draws until the switch and goes after the last frame that sampled it; a newer request
  for the slot drops an older one still on its way.

- **DR-4 — Pictures are sampled through an sRGB view, trilinear, at a level of detail the vertex
  stage computes; the fragment stage encodes the sample again** (Content's need 4, with D-16).
  `SurfaceGpu` grows to 48 bytes: texture size, level count and a flag word beside the texture
  index. The level is log2 of texels per device px along the rectangle's two axes, a flat varying:
  exact in an affine frame and free of derivatives, so a partial redraw still equals a full one.
  The scene blends in encoded space (02d §9.2 for SDR outputs), so the decoded, filtered sample is
  encoded back to sRGB before the tint; a picture drawn 1:1 gives back its bytes. Program buffers
  keep their `UNORM` view, one level, pixel for pixel. A prim whose slot lies past the table's
  buffer draws nothing (the shader tests `arrayLength`), never another slot's picture.

- **DR-5 — Which chunks name a slot: Content flags them, the Stage reads them once** (gap; the
  coordinator's ruling, `chunk_flags::HAS_IMAGE`). Arena memory is write-combined on the
  reference GPU, so reading every applied chunk would cost about a millisecond on a large
  transaction. A flagged chunk is read when it is applied, for the slots of its `Image` prims;
  the index (arena range → item, slots) is pruned lazily when a slot is damaged. A slot that
  lands, is replaced, fails or is dropped damages exactly its chunks.

- **DR-6 — Counting and refusing** (Content's need 6). `StageStatus::image_bytes` counts picture
  textures with their mips (Σ over levels of w·h·4) from the moment they are placed in the array
  until they are dropped; `images_landed` and `images_failed` count. A side above
  `min(maxImageDimension2D, slots::MAX_IMAGE_SIDE)`, a pixel count that does not match the size, a
  slot outside Content's range, an allocation that fails or an array with no free element answers
  `UiEvent::ImageFailed { slot }` and leaves the slot empty (what it showed is dropped). A
  `DropImage` is answered with `FreeMsg::Surface` even for a slot that held nothing.

- **DR-7 — A captured frame is always a scene pass of its own; the copy shortcut is not built**
  (C7 point 5 allows a copy of the frame just rendered when every visible root carries
  `CAPTURE_OK`). The pass is recorded after the output pass of the frame that carries it, before
  the program buffers go back to their producers, with the view's `CAPTURE` flag: every root
  without `CAPTURE_OK` is culled in the vertex stage (edges unless both ends are allowed) and what
  lies beneath shows. It replays the whole list of every view of the output (not the
  damage-filtered subset): 0.5–2 ms at 1080p, the design's figure. The shortcut needs the host's
  target to be copyable and a per-output count of visible private roots; it is the next step if
  screen sharing shows in the frame time. Both kinds are 8-bit RGB (`B8G8R8A8` or `R8G8B8A8`
  pipelines, made by Prep with the others, G6).

- **DR-8 — A client's dmabuf is rendered into directly; shared memory goes through an image of
  the Stage's and a worker** (gap). A capture dmabuf is imported once per buffer as a colour
  attachment (only modifiers verified for that at start-up: `Stage::capture_dmabuf_formats`,
  which the Compositor should advertise as the capture constraints, rather than the sampling
  set), taken from the foreign queue family for its pass and given back after; `Done` follows
  the frame's fence. A shared-memory capture renders into a Stage image per session, copied into a
  mapped buffer in the same frame; once the frame completes, a worker writes the client's damaged
  rectangles (its `buffer_damage` with what changed, at most eight, else their box) into the pool
  and `Done` follows. One shared-memory frame per session is in flight at a time.

- **DR-9 — When a frame is filled, and its damage** (the Compositor's C-02). Immediate: the
  carrier output composes at its next vblank, damage or not. Otherwise an output's next frame with
  damage, or the next change of a window (a buffer latched, its tree changed). A window's carrier
  is an output that shows it, else output 0. A session's first frame reports its whole buffer;
  later output frames report the output's damage since the session's previous frame, mapped into
  the buffer; a window's frames are whole (its damage is not tracked by rectangle). `transform`
  is 0: outputs are not rotated yet. The cursor is not drawn: the Stage draws no cursor of its own
  yet.

- **DR-10 — A window is captured through a root of the Stage's own** (gap: "a window frame
  renders that window's tree alone"). Its surfaces are encoded as `Surface` prims through a root
  at the origin, in the first slot above the placement rows (C2.4), with `CAPTURE_OK`: so the
  capture is unrotated and unfaded whatever the window's placement, and works while no output
  shows it. Its rectangle is its root surface's; the scale is the buffer's width over that
  rectangle's, and a buffer whose aspect does not match is refused (`BufferConstraints`). A window
  whose placement lacks `CAPTURE_OK` is refused (`Stopped`), and forbidding it stops its queued
  frames.

- **DR-11 — Explicit sync: an acquire point becomes an eventfd in the Stage's `epoll` set; a
  release point is signalled from the CPU after the frame's fence** (the coordinator left the
  choice: a sync file at the point, or a Vulkan timeline semaphore). The Stage opens its device's
  render node, imports each timeline a commit names (`SYNCOBJ_FD_TO_HANDLE`, the handle destroyed
  at once: the kernel's entry holds the syncobj) and registers `DRM_IOCTL_SYNCOBJ_EVENTFD` for the
  acquire point (kernel 6.6 and later): the eventfd takes the place of the implicit readiness
  fence, so a buffer is never sampled before its point and the Stage never waits (K2). A sync file
  exported at the point needs the point's fence to exist already (or a wait for its submission); a
  timeline semaphore waited on by the GPU would put a slow program's work in front of the Stage's
  frames. Release: a commit replaced after it was shown is released once the last frame that may
  have read it completes (`SYNCOBJ_TIMELINE_SIGNAL`), whatever its buffer (the same buffer may come
  back with the next commit); a commit replaced before it was shown, a commit without a buffer and
  every `release_unused` point at once. A point that cannot be watched is treated as ready, as an
  fd that cannot be polled is; failures are counted.

- **DR-12 — Faces in 3D: the ubershader's spatial variant** (C5's "pipeline specialisation";
  C9.2). `prim.wgsl` is translated twice, with a constant `SPATIAL` set to false or true. The
  spatial variant projects every vertex through the view's camera (the World workstream's
  `Camera::rel_to_clip`, so faces and world share one latched camera), evaluates shapes in node
  units and anti-aliases them with screen derivatives taken in uniform control flow at the top of
  the fragment stage (the flat variant keeps D-16 bit for bit: every distance is multiplied by
  exactly 1), and discards a fragment behind the world layer's depth with a relative tolerance of
  2⁻¹⁴ (World W-20: a slab's front is coplanar with its face). Glyphs take the ladder while the
  camera moves and curves at rest (C6.3); summary labels keep their device size at the projected
  anchor and its depth. Relation arrows are culled in spatial views for now.

- **DR-13 — The world layer and the world's buffers** (C9.1). Colour is `R8G8B8A8_SRGB`, lit in
  linear light, with a `MUTABLE_FORMAT` view as `UNORM` that WorldBlit samples, because the scene
  blends in encoded space; depth is D32F, reversed Z. Both views sit in the scene's texture array
  as external entries (the layer owns the images), so faces read the depth by `textureLoad` and
  WorldBlit is an ordinary blit over the view. The world's vertex and index arenas and its tables
  are made at the first spatial frame, sized 1.5 times what the world holds then; mesh uploads go
  4 MiB per frame. Shadow maps exist and are cleared to "lit everywhere"; their passes are a later
  step, so shadows are off.

- **DR-14 — The spatial governor** (C9.3). The five tiers of the design; the prediction sums the
  World's triangles per tier at U10, the lit fill at U9 (one or four shadow taps) times the
  overdraw the visible spheres' coverage gives, and the view's composition at U5, times kappa (an
  EWMA of measured over predicted GPU time, from the frame's timestamps). Overruns raise a floor
  (one tier above the target, two above 1.3 × target; 30 frames under 0.7 × target lower it). At
  rest (150 ms still) the layer is redrawn once at the best tier that fits, if it shows a worse
  one. Frames of an output with a spatial view are of class `Spatial` for the lead (C10).

- **DR-15 — Which faces a spatial view draws** (C3 "spatial"). The render side computes them: a
  frustum test of each member's bounding sphere, far to near by view depth (C9.2), levels by the
  projected smaller side in logical px (under 14 a proxy, under 60 a summary, else live), and
  Demand for what changed. The flat visibility scan is not used for spatial views.

- **DR-16 — An overlay view draws no background** (Stage · shell's overlay views). Within each
  damage scissor the views of an output are drawn bottom up; an overlay skips the grid, so where
  it holds nothing the canvas below shows, and capture passes do the same.

- **DR-17 — The colour pickers are rectangles with a computed colour** (`05k`). `PickerHsv` and
  `PickerHue` take the Rect's geometry, style radii, clips and anti-aliasing. Their `colour` word
  is not a colour: its alpha byte fades the picker (the tint's alpha), and for `PickerHsv` its low
  16 bits are the hue in turns × 65,535 (byte B is 0). `PickerHsv`: saturation 0 → 1 left to right,
  value 1 → 0 top to bottom; `PickerHue`: hue 0 → 1 along the longer side. HSV is taken on encoded
  values, as the colours it yields are picked.

- **DR-18 — Scan-out images and the device of a DRM node** (the Seat workstream's KMS host).
  `Gpu::new_on_node(cfg, node)` picks the physical device whose primary or render node matches
  (an additive constructor: `DeviceConfig` is built by literal in other crates).
  `Gpu::scanout_modifiers` keeps, of a plane's modifiers, those this device creates as exportable
  colour attachments (compressed first, then tiled, then linear); `create_scanout_image` makes a
  DRM-modifier image with dedicated exportable memory; `ScanoutImage::dmabuf` describes it with
  one plane per memory plane. Its target is marked `foreign`: each frame takes it from the
  foreign queue family before the output pass (its contents discarded at age 0) and gives it back
  in `GENERAL` after, as program buffers are (D-68). `Host::render_done(o, serial, fence)` hands
  the host the frame's render-finished sync file just before `present`, for `IN_FENCE_FD`.

- **DR-19 — Every raster batch is uploaded by a frame, also one that names no placement** (C6.5;
  found by Content's real-Stage test). The next frame of any output uploads a batch, and a batch
  damages the placements it names. The curves of glyphs nothing draws yet name none (Content
  defines glyphs as it shapes, and a typed character whose exact rasters are present makes only
  such a batch): nothing composed, the batch stayed pending, and `text_quiet` stayed false with
  the Stage idle, so `settle` never returned. Such a batch now makes output 0 compose. Test:
  text_quiet_null.

- **DR-20 — The loop's re-check after arming covers the Stage's own workers** (`02a` §1.1's
  protocol). The picture, capture-write and shared-memory copy workers reply through rings that
  wake the Stage, but `has_mail` did not look at them: a result sent while the wake was disarmed
  (the Stage busy with the previous result) fired nothing, and the idle Stage then slept on it
  (a newer picture never landed in 7 of 25 runs of images_null). `Surfaces::has_mail` covers the
  three. Test: images_null's replacement runs four rounds.

- **DR-21 — A spatial view's world objects exist before its uniform names them; its layer is
  drawn again once mesh data lands** (C9.2). The world's buffers and the view's layer were made
  while recording, after the view's uniform had named texture 0 as the layer's depth, so the
  first frame's faces were tested against nothing. With nothing moving, no second frame came:
  the spatial_gpu test saw a face drawn over the box in front of it. `spatial_frame` makes them
  now. The cull runs before the frame hands mesh data over, so a layer drawn in the frame that
  uploads a mesh lacks it. The layer remembers the world's uploads count it was culled at, and
  an output composes again (full damage) while mesh data waits or while its layer is older than
  the last upload. Test: spatial_gpu (a face over its coplanar slab, hidden per pixel by a box;
  H2's first face on its slab).

- **DR-22 — No draw count can run away: proxy runs only grow upwards, and every count is bounded
  before it reaches the GPU** (the H2 GPU hang of 24 November).
  - **Cause.** The draw list covers consecutive proxies with one command over the proxy stream,
    and assumed its rows come in stacking order. A spatial view lists them far to near. When a
    later row ranked below the run's first, `last - first + 1` wrapped and the command asked for
    about four billion instances.
  - **Effect.** The GPU ran that command until the kernel's preemption timeout reset the
    context: every paced H2 run, at the doorway. Lavapipe reproduced it with no real GPU, with a
    still camera at path times 11.9 and 12.5 but not at 11.7 or 12.1.
  - **Fix.** A run now grows only upwards. In a spatial view (`contiguous_runs`) it grows only
    by the next rank, so each face is drawn once, far to near.
  - **Guards.** Every command entering a draw list is checked (four vertices, instances inside
    their block), and every world draw is checked against its buffers; a bad one draws nothing.
    The shader bounds the curve loops (256 curves a band) and the projected sizes behind
    `px_unit`, and culls roots whose position is not finite.
  - **Tests.** The draw list's `proxies_listed_far_to_near_make_runs_that_only_grow_upwards`;
    spatial_null (every world draw of the H2 path inside its buffers, every 50 ms, at every
    tier); lavapipe runs of the path.

- **DR-23 — The GPU-aware latch: a spatial output leads by its governor's prediction, and its
  measured p95 counts half again** (C9.3, C10).
  - The clock had a slot for the governor's prediction that was always 0, and it classed a
    spatial frame with full damage as FullFlat.
  - A spatial output is now always of the Spatial class. Its arming context and the
    look-ahead carry `spatial::gpu_hint_ns`: the governor's prediction for the last frame,
    which measured frames correct through κ, plus a quarter for the tail.
  - A spatial frame's GPU time swings with the GPU's clock as much as with its scene (H2 at
    60 Hz: p50 2.3 ms, p95 4.8, p99 7.5, max 12.9), so the estimate takes 1.5 × the measured
    p95 when that is larger than the prediction.
  - Other classes are unchanged: their lead is input latency.
  - **Known cost:** a spatial view's lead rose to about 12.3 ms in H2, from about 8, so camera
    input in a 3D view is latched that much earlier. Revisit when the tail gets cheaper (the
    splat compute pre-pass, the tier choices) or when variable refresh is available.
  - Tests: the clock's `a_spatial_frame_leads_by_its_tail_or_its_prediction`; the H2 figures
    in HANDOFF.md.

- **DR-24 — Start-up: a persisted pipeline cache, the first frame's pipelines before the first
  frame, the rest on a late Prep step** (G6; the Program measured 1.33 s, about 0.5 s warm, before
  the Stage's first frame).
  - **Cache.** Every pipeline is created through one `VkPipelineCache` loaded from
    `$LINCE_STAGE_PIPELINE_CACHE` or `$XDG_CACHE_HOME/lince/stage-pipelines.bin` (`off` disables
    it) and saved, atomically, once the late step has made everything (`gpu::cache`). The driver
    checks the blob's header and ignores a foreign or stale one. Read and written on Prep threads
    only (I1). Mesa keeps its own shader cache besides; the persisted cache is what makes a start
    cheap when that one is cold or evicted.
  - **Two steps.** The first frame needs the flat ubershader and the background for the host's
    formats: Prep translates and creates only those before the first frame. A thread `prep-late`
    then translates and creates the spatial ubershader, the world passes, the blits and the
    capture formats' pipelines while frames are drawn; the Stage takes them over with a channel
    poll per compose (`PipelineSet::poll_late`).
  - **Until they exist.** An output with a spatial view looks again a period later, with nothing
    changed and nothing counted as skipped; capture requests stay queued (they keep their output
    composing) and are recorded once their format exists; a world pass or a missing pipeline is
    never bound. If the late step fails, those draws are refused and the error is kept
    (`PipelineSet::late_error`).
  - **Measured:** the `startup` scenario and `measure.sh startup` (cold, cache alone, Mesa's alone,
    both): figures in HANDOFF.md.

- **DR-25 — A frame's fence carries its vblank as a deadline** (design issue 9: the GPU's clock
  follows its duty). After submitting, the Stage sets `SYNC_IOC_SET_DEADLINE` (Linux 6.4) on the
  frame's sync file with the target vblank, as a display commit with the fence as its input fence
  does in the kernel; a headless or nested host sets none. Drivers that implement the hook raise
  the GPU's clock for work that would finish late. **On the reference machine it does nothing:**
  i915 in Linux 6.18 has no `set_deadline` callback (its boost comes only from blocking waits on
  requests that have not started), and an A/B of H1 at 60 and 120 Hz differed within the run-to-run
  noise. Kept because it is one ioctl per frame and correct where the driver listens;
  `LINCE_STAGE_FENCE_DEADLINE=off` turns it off.

- **DR-26 — Cursor-only commits (P-6) on shell's split** (C4 step 7, C7 point 2; DS-20).
  - On a host with a cursor plane (`Host::has_cursor_plane`, P-11's trait items; the KMS host
    answers for each output), an idle clock whose output's plane has not been told the cursor's
    state (`cursor_pending(o)`) arms like damage (class Partial: latched late), and `compose`,
    finding no damage, offers `Host::present_cursor` and renders nothing. The commit flips like a
    frame, so there is at most one per refresh; motion during the commit goes with the next.
  - A frame's commit carries `take_cursor_update(o)` on such a host. On any other the change stays
    pending: whoever shows that host's cursor (the Program, through `take_cursor_update`) still
    gets it, and the cursor never arms its clock (no wake per motion on the headless and nested
    hosts).
  - An offer the host refuses (its display busy) is **given back** (the Stage's record of what the
    plane was told is restored) and goes with a later commit.
  - Tests: `tests/cursor_null.rs` (a null host with a cursor plane: commits at most once per
    vblank, nothing rendered, the last commit at the pointer; a frame composed anyway carries the
    cursor; a host without a plane is never asked, renders nothing, and the Program's `Cursor`
    query still gets the change); shell's `host_null` cursor test. Counted in
    `StageCounters::cursor_commits`.

- **DR-27 — The workload suite's fields** (`05-staged-plan.md` "Priority"; `05o` §4).
  - **Frames:** frame time at the display (between consecutive shown frames: p50, p95, p99),
    frames shown per second, late frames and the longest run of them, GPU time and submit to
    completion (p50 to p99), Stage compose time, the lead.
  - **Resources:** resident memory (`VmRSS`, the process's peak `VmHWM`, and its anonymous, file and
    shared parts), GPU memory from the kernel's per-client accounting (DRM fdinfo
    `drm-total-*`, `drm-resident-*`) for the Stage's device and for every device of the process
    (synthetic programs have their own), the bytes of pictures; the GPU's busy share three ways —
    the render engine's time on the Stage's device, on every device of the process, and the whole
    GPU's from its RC6 residency (which includes the desktop).
  - **Energy is not reported:** the RAPL counters are readable by root only on this machine; each
    record says so.
  - **Latency:** Stage · shell's trace (`StageCtl::Latency`, DS-23) per input class, split by stage,
    for the inputs of the window. To have inputs, pans can be dragged with the pointer
    (`--pointer HZ`: a press on empty canvas and motion at HZ) and the zoom is wheel steps about
    the pointer (the product's input) instead of camera jumps.
  - **New scenarios:** `images` (every card shows one of 200 pictures of 256², at zoom 0.42), several
    program windows (`--producers N`, ordinary or slow), `startup`; ablation switches for H1's GPU
    profile (`--no-grid`). A splat cloud in the flat view waits for FlatSplatLayer (package F).
  - **Batches:** `measure.sh suite-2d`, `suite-mix`, `hz`, `h1prof`, `h1ab`, `deadline`, `startup`;
    several batches run under one hold of the lock; the quiet wait is 10 minutes, then the batch is
    measured anyway and labelled with what was running (07 §4).

- **DR-28 — H1's GPU time: an arrow is its shaft and its head; a glyph outside its clip is culled
  before its text path** (the owner's 120 Hz bar; H1 measured at 2.7 ms GPU with 5.95 M fragments
  per frame on a 2.07 Mpx output, the GPU at 300–350 MHz).
  - **Profile** (`measure.sh h1prof`, parts taken away in turn, three runs): the arrows were 1.9 M
    fragments and about 0.53 ms, the labels 0.87 M and about 0.5 ms; the grid's lines cost nothing
    (the background's fill does). ANV's statistics (`INTEL_DEBUG=vs,fs`): the flat ubershader's
    vertex stage is 2,404 instructions with 38 spills and 79 fills (SIMD8), its fragment stage 857
    with no spills (SIMD16).
  - **Arrows.** C5 gives the arrow's rectangle a half width of the line's plus a pixel, which
    cannot hold the head; the code had widened the whole rectangle to the head (a 1 px arrow drawn
    as an 8 px band). The Stage's edge stream is now drawn as ten-vertex strips
    (`DrawCmd::edges`, first vertex 16): the shaft's rectangle at the line's width, two degenerate
    links, the head's rectangle from a pixel before its base. The fragment stage is unchanged (the
    whole arrow's distance in the segment's frame), the parts do not overlap, and any other Edge
    draw keeps the one wide rectangle (four vertices from 0). Two heads keep the wide rectangle.
    The draw-list guard of DR-22 accepts exactly these two shapes. Pictures are identical to the
    earlier ones within one step of 8 bits (interpolation rounding) on lavapipe and on the GPU.
  - **Glyphs.** D-17 culled a glyph wholly outside its clip at the end of the vertex stage, after
    choosing its path (exact, ladder or curve); at the overview most of a title's glyphs lie past
    its box. The same test now runs first, on the outline's box grown by two device px (hinting,
    sub-pixel bins, the ladder's border), for axis-aligned clip frames; the exact test after
    selection stays.
  - Figures in HANDOFF.md (before and after, interleaved: `measure.sh h1ab`).

- **DR-29 — An unpaced clock for measurements** (`05-staged-plan.md` "Priority": the unpaced frame
  rate is the measure of headroom). A 1 kHz headless output does not give frames back to back: the
  clock latches a frame only so that it can make its vblank after the GPU queue's predicted end,
  with p95 estimates taken at the low clock that the idle GPU then keeps, so H1 ran at about 90
  frames a second with the GPU idle three quarters of the time at 350 MHz. `StageConfig::unpaced`
  (`stage-proof --unpaced`) makes every clock compose as soon as it is armed, for the vblank after,
  on a 1 kHz output: one frame in flight, back to back (214 frames a second for H1 in a first run).
  Measurement only; never set in the product.

- **DR-30 — Pipelines specialised to the edge stream and the proxy stream; the ubershader's
  vertex stage without spills** (C5 "a pipeline specialisation"; the coordinator's suggestion
  after DR-28's profile).
  - `prim.wgsl` takes a constant `PRIM_CLASS` (every prim, the edge stream's arrows, the proxy
    stream's boxes), set when the Stage translates it, like `SPATIAL`. A specialised pipeline knows
    each prim's kind, so the other paths of both stages are compiled away; a prim of another kind
    draws nothing.
  - A command names its class by its first vertex (`DrawCmd::class`: 16 for the edge strip of
    DR-28, 32 for a proxy run, 0 otherwise), and the vertex stage takes its corner from the low
    two bits of the vertex index, so the general pipeline draws every class the same: the
    specialised ones are made by the late Prep step (DR-24) and used once they exist
    (`FormatPipelines::for_class`). `FrameEncoder::draw_prims_classed` binds per run of one class
    and keeps the commands' order.
  - The general vertex stage no longer spills (ANV: 2,404 instructions with 38 spills and 79 fills
    became 1,991 with none): the border colour is computed only for rectangles, and the second,
    late clip test of glyphs went (DR-28's early test replaces it).
  - Arrows' shafts are half a pixel wider than their stroke on each side (exactly as far as
    coverage reaches); heads keep a pixel (the slanted edges' distance reaches a little further
    near the base).
  - Pictures equal DR-28's within two steps of 8 bits (lavapipe and GPU); proxies drawn by their
    pipeline checked on lavapipe with GPU-assisted validation. Figures in HANDOFF.md.

- **DR-31 — The plane step (P-11): a fullscreen program is scanned out directly** (C4 "the plane
  step in `compose` remains as the hook", C7; the owner's "programs' windows keep their native
  performance").
  - **The host's side** is the KMS host's (`lince_host_drm::host::planes`); the Stage reaches it
    through additive `Host` items with defaults (approved 25 November): `PlaneCandidate`,
    `PlanePlan`, `plan_planes`, `present_direct`, `take_released`, `forget_buffer`, and
    `has_cursor_plane` (DR-26). Hosts without planes take nothing.
  - **The candidate** (`compose::direct_candidate`, O(views of the output) per frame): every view of
    the output is flat and its list is not being rebuilt; the bottom view draws one program window
    last and any screen layer draws nothing; the window has one surface, latched to a dmabuf
    without alpha (XRGB/XBGR), not y-inverted, its placement unrotated, unscaled and opaque, whose
    rectangle on the output is the whole output at one buffer pixel per device pixel (within half
    a pixel); no capture, picture band or glyph upload is due on the output.
  - **The frame:** the plan is asked for that one candidate; if the host takes it as direct,
    `present_direct` commits the program's buffer to the primary plane (with the cursor, on a host
    with a cursor plane) and the Stage composes nothing: no target, no GPU work, a frame record with
    no passes, `StageCounters::direct_frames`. `OutputDamage::frame_scanned_out` records that every
    composed target missed a frame that changed everything, so the next composed frame redraws all
    of it, and nothing is pending until something changes. A refused frame is composed instead; a
    composed frame first clears any plan the host still holds.
  - **The buffer's life:** a dmabuf keeps a copy of its description with the Stage's own
    duplicates of its fds (for the host's framebuffer). A buffer a plane shows is given back to
    its program — and its explicit-sync release point signalled — only once the host reports it
    released after the flip that replaced it (`take_released` at every flip); a destroyed buffer
    is forgotten by the host too.
  - **Not built yet:** overlay planes (video in a window), which need the composed frame to leave
    the window out and to commit the overlay alone when only the program changed; tearing and
    variable refresh for fullscreen games; dmabuf feedback's scan-out tranches (the Compositor's).
  - Tests: `tests/planes_null.rs` (a null host with planes: a fullscreen opaque program goes direct
    with nothing composed, frame callbacks still come, a buffer goes back only after the display
    lets it go; a buffer with alpha or a window off by a pixel is composed; composition resumes and
    the plan is cleared when the window no longer covers the output); host-drm's 96 mock tests.

- **DR-32 — The program-surface path, audited** (the owner's "programs' windows keep their native
  performance"; the coordinator's audit list).
  - **Zero copy:** a dmabuf is imported once per `wl_buffer` and sampled where it is (D-67, D-68);
    shared memory alone is copied, by a worker, only its damaged rows (D-69).
  - **Constant time:** a commit is hash lookups, the pending buffer replaced, and the outputs that
    show the window armed (`commit_with_release`: no scan over items, no allocation that grows with
    windows); a latch touches only the committed surfaces. Nothing waits on Content, Dynamics or
    layout: commits are handled at step 4 of the Stage's loop.
  - **Shown at the next frame its output can show:** a ready buffer is latched by the next compose
    of the outputs that show it; one with a fence once the fence signals (K2, D-70).
  - **Damage limited to what the program damaged — fixed:** a commit's rectangles reached the
    outputs as their bounding box; up to four now go one by one (a video and its progress bar are
    not the window), more as their box (`MAX_SEPARATE_DAMAGE`).
  - **Opaque regions — added:** `Stage::set_opaque_region(surface, rects)` (and
    `SurfaceCtl::OpaqueRegion`), called by the glue before the commit it belongs to; double-buffered
    as Wayland's, it takes effect when that commit's buffer is latched (at once for a commit without
    a buffer). A surface whose region covers it counts as opaque whatever its format — what Vulkan's
    WSI and most toolkits do for opaque windows (an alpha format plus an opaque region) — so such a
    fullscreen program is scanned out directly too (DR-31). The Compositor and the Program's glue
    have to pass it on.
  - **Opaque windows hide what lies below — added:** a window whose root surface is opaque (format
    or region) is an occluder of the view's occlusion pass (02a §2.2), exactly over that surface
    (not when rotated, translucent or hidden): items wholly behind a maximised or fullscreen program
    are not drawn. Each window keeps its `occluder`, re-derived in O(1) at latch, detach, a new tree
    and unmap; when it changes, the views showing its workspace re-run their occlusion and the
    window's box is redrawn, so what it hid shows again the moment it stops hiding it.
  - **Plane buffers a host lets go without a flip** (an output paused or unplugged) go back to
    their programs after the host's events.
  - **With a program fullscreen the Stage composes nothing else:** by direct scan-out (DR-31) where
    the host has planes; on a host without them the frame is the background and the window's quad
    (what lies behind is occluded). Leaving the background out behind an opaque window is open.
  - Tests: `occlusion_null` (an opaque window holds a terminal's frame requests behind it until it
    detaches; a window with alpha hides nothing until its opaque region covers it, and stops when
    the region goes); `planes_null` (an alpha buffer with a covering opaque region goes direct; a
    region one row short is composed); `surfaces_null`, `frames_null`, `capture_null` unchanged.

- **DR-33 — The surface API's commit carries the viewport, the transform, timing and hints** (the
  Compositor's audit, 225c66bc: S-10, S-12, S-13).
  - `surfaces::Commit` gains `source: Option<[f32; 4]>` (buffer px as drawn, before the transform
    is undone), `transform: BufferTransform` (`wl_output.transform`'s numbering), `target_time:
    Option<Ns>`, `fifo_barrier`, `fifo_wait`, `presentation_hint` (Vsync | Async) and
    `content_type` (None | Photo | Video | Game). The glue's literal ends in
    `..Default::default()` (1161f11a), so each field defaults to what the Stage did before.
  - **Crop and transform:** latched with the buffer; a commit without a buffer applies a new view
    at once and redraws the surface. The crop, the transform and the rows' order fold into
    `SurfaceGpu.uv_xf` (`SurfaceView::uv_xf`): no shader change. Damage in buffer px maps back
    through the crop and the inverse transform (`SurfaceView::unit_rect`): damage in a decoder's
    padding rows reaches nothing.
  - **The plane step takes the crop:** an untransformed buffer cropped to whole pixels is a direct
    scan-out candidate when the crop is the output's size, with the crop as the plane's source: a
    1920×1088 decoder buffer cropped to 1080 rows goes direct with `src = [0, 0, 1920, 1080]`.
  - At a crop edge of a scaled surface, bilinear filtering may read half a texel of the padding
    (1:1 it reads none); clamping to the crop is open, if a program shows it.
  - Not honoured yet: `target_time` and `fifo_*` (next), `presentation_hint` (an async flip on the
    KMS host), `content_type` (the overlay step).
  - Tests: `surfaces.rs` (each transform against weston's mapping and its inverse, a decoder's
    crop, a rotated buffer's damage), `planes_null` (a decoder buffer cropped to the output goes
    direct; uncropped, it is composed).

- **DR-34 — `fifo-v1` and `commit-timing-v1` in the latch** (S-10; the Compositor's audit, item 2).
  - A commit with `fifo_wait` or a `target_time`, and any commit behind one, waits in its
    surface's queue, in order. Other commits keep the newest-wins replacement of a pending commit
    not yet latched (mailbox, as before).
  - **Admission:** a `fifo_wait` commit becomes the pending one once nothing is pending and no
    barrier stands; a timed commit once the frame being composed is presented no earlier than its
    time (1 ms of slack for the program's rounding of presentation times).
  - **Barrier:** latching a `fifo_barrier` commit sets it; it stands for that latch only, and right
    after the latch the next commit becomes pending (its fence watched or found signalled), to be
    latched at the next frame: one commit per refresh, in order, none replaced — Mesa's FIFO
    present mode.
  - **A fence that has signalled already** makes the buffer ready at once (a zero-timeout poll)
    instead of one epoll turn later, for every commit: shown at the next frame its output makes.
  - A held-back timed commit wakes the outputs a period and a half before its time (the clock's
    one-shot wake; the wake makes the output compose), and the latch of the first frame presented
    no earlier than its time admits it; between those, nothing is composed. A detach or a
    destroyed surface drops held-back commits, discarded, their buffers and release points given
    back.
  - Not done: a surface no output shows paces at the composing outputs' refresh (fifo-v1 allows
    ignoring the barrier there); with two outputs the next FIFO commit may be latched by the other
    output's frame.
  - **Presentation feedback's `seq` is the output's vblank count** (MSC), not the Stage's flip
    count (the Compositor's probe saw 33 and 50 ms intervals with gaps of 1): the last sequence
    reported plus the refreshes since, from the output's period, at least one; a gap of two means
    one refresh was missed. Hosts do not report their own counter yet (DRM's sequence, the
    parent's MSC when nested, the headless clock's index); with variable refresh the derived count
    is an estimate.
  - Tests: `fifo_null` (three FIFO commits shown one per refresh in order, none discarded, their
    sequence gaps counting refreshes; a timed commit not shown before its time and shown within
    three periods of it; a detach discards and releases a held-back commit).

- **DR-35 — The scan-out hint and tearing for direct scan-out** (the Compositor's audit, items 4
  and 5; additive items in shell's `host/mod.rs` and a one-off host-drm delegation, approved).
  - `PlaneCandidate.tearing` (the commit's `presentation_hint` is Async) and
    `Host::scanout_tranche(o)` (`ScanoutTranche { device, formats }`, default `None`).
  - **The hint:** the surface whose window covers an output exactly (`covering_surface`: the
    geometry half of the direct test, before any buffer check) is told so with
    `SurfaceEvent::Scanout { surface, output, candidate: true }`, and told again
    (`candidate: false`) when it stops; `SurfaceCtl::ScanoutTranche { output, reply }` gives what
    the output's primary plane scans out, for the glue's `set_surface_dmabuf_feedback`, so a
    program can reallocate to a format and modifier the plane takes. Only on a host with display
    planes; an event only on a change. It is decided in the plane step of each composed frame; a
    frame that rebuilds a view's list says nothing, so the next frame decides (a program that
    draws keeps making them).
  - **The DRM host:** the tranche is the primary plane's `IN_FORMATS` on the node's `dev_t`. A
    tearing program's direct frames flip asynchronously when the device has
    `DRM_CAP_ATOMIC_ASYNC_PAGE_FLIP`, the plane already shows its buffers and neither the cursor
    nor an overlay rides on the commit; a refused async commit is retried vsynced, and the plan
    stays vsynced until composition resumes.
  - `content_type` is kept per surface for the overlay step (Video and Game first).
  - Tests: `planes_null` (told it covers the output, the tranche, told again when it no longer
    does); host-drm's mock tests (async flips with the capability, a refusal falls back, none
    without it; the tranche).

- **DR-36 — No per-frame work over every surface** (the Compositor's audit, item 3).
  - Frame callbacks and presentation feedback: a surface that asks for either is pushed on an
    `owing` list (duplicates allowed); `surfaces_shown` (each flip) and `surfaces_want_frame`
    (each clock decision) look at that list only, and keep the surfaces still owing (not shown on
    that output, or feedback for a later frame).
  - Shared-memory copies: `copying` (copies for the next frame) and `reading` (copies a frame in
    flight reads) replace the walks over every surface in `record_uploads`, `requeue_uploads`,
    `record_uploads_null` and `surfaces_completed`. The copy commands themselves are unchanged.
  - The foreign set (the dmabuf textures every frame takes from their producers) is updated in
    O(1) where a surface's shown dmabuf changes — latch, detach, destroy — with a count and a
    position per texture, instead of rebuilt and sorted at every latch.
  - Watches take a free entry from a list instead of searching for one.
  - Not done: explicit sync still imports the timeline on every commit (3 ioctls); caching it
    needs a timeline identity from the Compositor (syncobj files share one anonymous inode).
    The acquire barriers still name every shown dmabuf texture each frame (O(windows) on the
    GPU side), not only those this output samples.
  - **Measured** (`measure.sh statics`, 26 November 01:37–01:47, quiet, three runs, median): the
    Stage's CPU per program frame beside 1, 10 and 50 windows was 0.441, 0.452 and 0.511 ms before
    (5535fcc6), 0.446, 0.447 and 0.504 with this alone (7a2aa493), and 0.433, 0.427 and 0.469 with
    DR-37–DR-41 (178e9ebe): the growth from 1 to 50 windows halved (+0.070 → +0.036 ms), DR-39's
    share; the GPU's p95 went from 1.14 to 0.48–0.52 ms and the fence's p95 from 1.7 to 0.85–1.0 ms.
  - Tests: the surface suites unchanged (`surfaces_null`, `fifo_null`, `planes_null`,
    `occlusion_null`, `capture_null`, `explicit_sync_null`, `frames_null`, `host_null`).

- **DR-37 — A program's frame callback goes out with the frame, not at its flip** (deviation from
  02d §9.2 and C7, "frame callbacks at flips"; render's queue item 1: programs missed refreshes
  while the canvas panned).
  - **What was wrong.** The late latch puts a frame's latch `lead` before its vblank, and a
    program that draws on its frame callback, sent at the flip, had `period − lead` (less the
    host's delay in reporting the flip) to commit before the next latch. The lead covers the time
    from submission to the fence (D-47), so it grows when other programs load the GPU: lince-interface
    nested in Niri latched 10.5–12.6 ms before the flip while the canvas panned with Firefox
    playing video (its own records, 25 November 22:08–22:22), which left the pacing probe 3–5 ms
    after its callback; it missed 4 refreshes in 8 s, against none under Niri. A game whose frame
    takes longer than `period − lead` would miss every other refresh.
  - **Now.** `FrameDone` goes to the surfaces visible on an output when a frame of that output
    goes out: composed and submitted (right after `Host::present`), scanned out directly, a
    cursor-only commit, or found to need nothing (the idle path, as before). A program's next
    commit then has a whole refresh until the latch of the frame after, whatever the lead.
    Presentation feedback stays at the flip; `time_ms` is the vblank before the frame's target,
    never later than now. Every major compositor sends its callbacks when it composes (Weston's
    repaint window, Mutter, KWin, wlroots), for the same reason.
  - **What it costs.** A program that samples its input at its callback shows it `lead` later than
    it did when its commit made the latch after a flip-time callback. Nested, a program-only frame
    is no longer composed at once on its commit (the commit now arrives while the previous frame
    waits for its flip, so it is latched late), which adds up to a host refresh there. In return a
    program may use the whole refresh to draw.
  - **Not done:** a late latch for program surfaces alone (the canvas latched at its lead, a
    window's record and acquire taken just before submission): the window between latch and
    submission is the compose CPU (0.3–0.5 ms), too small to matter without splitting the frame.
  - **Measured** (`measure.sh programs-ab`, 26 November 00:20–00:34, not quiet: other workstreams'
    compiles at 7.5 cores, load 8–12; three runs, median): a program that draws 13 ms after its
    callback went from 29.6 to 59.9 fps, one that draws 8 ms after from 36.1 to 59.0; a fast
    program is unchanged (59.9 idle); commit-to-shown p50 16.2 → 21.3 ms (the lead).
  - **Evidence for `05u` #37 (thread and GPU priorities):** while panning under that load the
    Stage's own frames were late 10–11 times in 10 s in both arms, and the program's misses were
    exactly those; and nested, every probe miss of the Compositor's classified hold was a
    program-only frame late by its GPU behind Firefox's video (DR-40). Measured runs now start in
    a scope of CPU weight 1000 (`measure.sh`), builds run at 10.
  - Tests: `callbacks_null` (with the host's flips held back, a commit's callback arrives while its
    frame's flip is held and its feedback only after; a frame request with nothing new is answered
    with no frame and no flip). Figures in HANDOFF.md (`measure.sh programs-ab`).

- **DR-38 — A program's timeline is imported once** (DR-36's open item; the Compositor's audit,
  item 3).
  - `Surfaces::timelines` keeps the Stage's syncobj handle per timeline, keyed by the address of
    the `Arc<OwnedFd>` the Compositor makes per `wp_linux_drm_syncobj_timeline_v1` object (every
    point clones it, and so does the glue). The entry holds a clone, so the address cannot be
    reused while it lives. A point costs one ioctl (`SYNCOBJ_EVENTFD` for an acquire,
    `SYNCOBJ_TIMELINE_SIGNAL` for a release) instead of three (`FD_TO_HANDLE`, the call,
    `DESTROY`).
  - **Letting go.** A handle is destroyed once the entry is the `Arc`'s only holder: the timeline
    object is gone and no point on it is queued, pending, shown, or waiting for a frame or a
    plane. Checked when a release point is signalled (the last point of a destroyed timeline lets
    go at once), on a miss and when a surface is destroyed. Agreed with the Compositor through
    `main` on 25 November: no id and no event, since a new field on `SyncPoint` would have broken
    the glue's literals. The contract is one `Arc` per timeline object, cloned into each point.
  - Tests: `explicit_sync_null` (two timelines over five commits imported once each; both let go
    once the program drops them and destroys its surface).

- **DR-39 — A frame acquires only the program buffers it samples** (DR-36's other open item).
  Every frame took every shown dmabuf from its producer and gave it back (a queue-family transfer
  and a layout transition each, in two barriers), whatever it drew: with 50 windows, 100 image
  barriers in a frame that redraws one window. Now `Surfaces::frame_foreign_into` names the
  textures of the windows the output's views draw (`WindowContent::views`), and in a
  damage-filtered frame only those whose box meets the damage, through the same test as the
  command filter (`owner_world_rect`, `device_rect` grown by 2 px). A frame that carries a capture
  or draws a spatial view still takes all of them (captures sample windows of other outputs; the
  spatial lists are not filtered). O(windows) of CPU per frame instead of O(windows) barriers for
  the GPU and the driver. Tests: the surface suites; lavapipe with GPU-assisted validation
  (`program` with still windows: a texture sampled without its acquire would be in the wrong
  layout). Figures in HANDOFF.md (`measure.sh statics`).

- **DR-40 — Nothing is drawn under an opaque window, and a frame that changed only that window
  draws its quad and the ring of damage around it** (render's queue item 1, the cause the
  Compositor's classified hold found; DR-32's open "leaving the background out behind an opaque
  window").
  - **What was wrong.** Every probe miss in the Compositor's hold of 25 November (23:26–23:31) was
    one of lince-interface's own frames, late by its GPU: program-only partial frames of 546,016 px
    (the probe's 900 × 600 box grown by 2 px) whose time to the fence, 1.9–5.7 ms with Firefox's
    video on the GPU, passed the 7 ms lead; two came in a row. Most of that work was the
    background's fill under the window (a third of an H1 frame's GPU time) and whatever lay
    below the window, all hidden by it.
  - **Now.** `record` finds, per flat view, the device px that opaque windows cover fully
    (`opaque_holes`: the occlusion pass's rule of DR-32 — the root surface shown and opaque by
    format or region, the placement unrotated, fully opaque and shown, the view unrotated —
    rounded inwards; at most four, the largest first). The background is drawn only around
    them (`pieces_around`, at most 16 scissor rectangles; past that the rest is drawn as before).
    In a damage-filtered frame, the window that covers most of the damage splits the subset
    (`DrawList::filter_each` reports where its commands begin): what lies below it is drawn only
    in the damage outside it (`subtract`, four rectangles), the window and what lies above it
    over the whole damage. A frame that changed only that window's buffer thus draws the
    window's quad and the 2 px ring of background and neighbours around it.
  - **A surface's damage is its rectangle, not its window** (a fix of DR-32): `damage_surface`
    went through `damage_row`, which grows any rectangle to the placement's whole box, so a
    video's rectangle damaged its whole browser window. `damage_in_window` maps the rectangle
    through the placement and pads it by 2 px only for windows that are not opaque or are
    rotated: an opaque window's damage is exactly its pixels (textures carry no blended fringe),
    so for a pixel-aligned window the hole covers the damage and nothing below it is drawn.
  - **Streams below the window are drawn once.** A stream command (the arrows, the proxies: many
    items in one command) is always kept by the filter; drawn once per piece of the ring it cost
    four times its vertices (a program frame's GPU p50 went from 0.33 to 0.71 ms in the first
    run, 26 November 00:20, with 3 times fewer fragments). When one lies below the covering
    window, what lies below is drawn once over the damage, as before; otherwise per piece.
  - Pixels are unchanged: inside a hole the window's opaque surface covers every pixel it would
    have covered. A program that marks translucent pixels opaque gets the repaint artifacts the
    Wayland specification promises it (its opaque region is a hint the compositor may trust).
  - Tests: unit tests of `subtract` and `pieces_around`; lavapipe with GPU-assisted validation
    (`program`, idle, panned and with still windows; pictures compared with the run before).
    Figures in HANDOFF.md (`measure.sh programs-load`, `statics`).
  - **Measured** (`measure.sh programs-load`, 26 November 01:37–01:47, quiet, three runs, median;
    one 480 × 270 program over the idle H1 canvas, alone and beside a back-to-back H1): GPU p50
    0.331 and 0.391 ms before DR-40, 0.708 and 0.833 with its first version, 0.353 and 0.435 with
    the refinement; fragments 437 K, 145 K, 302 K. The refinement removes the first version's cost
    but a program-only frame is no cheaper than before: the arrows' stream lies below the window,
    so what lies below is drawn once over the whole damage. Next: streams culled to the damage and
    nothing below a window whose pixel-snapped box holds the damage (HANDOFF, the coordinator's
    choice).

- **DR-41 — Programs' presentation feedback reports the light, also when nested** (the
  Compositor's FIFO check of 25 November, 23:38–23:41: mpv inside lince-interface at 60.1 fps with
  75 late intervals per run and a vsync jitter of 0.40, against Niri's none and 0.00).
  - **What was wrong.** Feedback went out at the Stage's flip. On a nested host the flip is the
    parent's frame callback (the parent took the frame), aligned to its vblank, a refresh or
    less before the parent shows it, and by how much depends on whether the parent was idle.
    mpv's display-resample locks to presentation times, and these were not the screen's.
  - **Now.** `surfaces_shown` (the feedback) runs from `on_presented`: at the flip on a host
    whose flip is the presentation (the KMS host, the headless and null hosts, as before), at the
    host's own presentation report where it makes one (`reports_presentation`: the nested host
    forwards the parent's `wp_presentation` time). A commit latched by a frame that composed
    nothing is reported at that frame's vblank plus the host's presentation latency. The
    sequence is still derived from the times (the last one plus the refreshes since): with real
    presentation times its steps are the parent's; the parent's own MSC is not passed through yet
    (it needs a field on the nested host's event, shell's).
  - Tests: the null suites (feedback at the flip there, unchanged); the Compositor's mpv check to
    rerun.

- **DR-42 — Overlay planes, the Stage's side (P-11): a video or a game in a window goes on an
  overlay plane, and its frames go to the display alone** (DR-31's "not built yet"; the host side,
  `Host::present_overlays`, came with DR-41's commit).
  - **Candidates** (`compose::overlay_candidates`, O(windows + the commands above each candidate),
    at most four, bottom first): a mapped window whose one surface's program says it shows a video
    or a game (`wp_content_type_v1`) in a latched dmabuf without alpha (`Surfaces::overlay_buffer`:
    XRGB/XBGR; untransformed, not y-inverted, cropped to whole pixels as for direct scan-out),
    drawn by the output's bottom view (flat, unrotated, not a screen layer), its placement
    unrotated, fully opaque and shown, its rectangle on the output inside the view. No command
    after the window's own in the bottom view's list, and nothing in any screen layer, may meet
    that rectangle (grown by 2 px, as the damage filter sees commands; a stream command counts as
    meeting it): the planes show above the composed frame. None while a list is about to be
    rebuilt, while a capture of the output runs or one is carried by its frames (they read the
    composed image), or with a spatial view.
  - **Snapped to whole pixels.** A window at a fractional position goes on the plane at the
    nearest pixel (at most half a pixel off). The hole DR-40 cuts for it (rounded inwards) always
    lies inside the snapped rectangle, so no pixel the composed frame leaves out is left uncovered.
  - **Alpha formats are not offered**, even with an opaque region over the buffer: an overlay plane
    blends the buffer's alpha over what the primary shows below it, and the composed frame leaves
    that out; a program's opaque region does not make its alpha 1 (Vulkan's opaque swapchains may
    hold any alpha). Offering them needs the plane's `pixel blend mode` set to None for opaque
    candidates (host-drm's `plane_rect` sets none), an item for the Seat workstream.
  - **The composed frame** (`plane_step` → `plan_overlays`, when nothing is scanned out directly)
    asks the host for the candidates; the windows it takes are left out: their commands are staged
    with no instances (a full frame copies its list for that) and their buffers are not taken from
    their programs (`frame_foreign_into`). The commit carries the overlays. A window that leaves
    its overlay, or moves on it, is damaged where the plane showed it, so the same frame draws
    what is there now. A plan the host would scan out directly is refused here (that is
    `direct_step`'s).
  - **An overlay-only frame** (`overlay_step`): a window on an overlay plane latched new pixels
    (`damage_in_window` sets `overlay_due` for its output instead of damaging it) and nothing else
    changed: the same windows must still qualify where they were and the host must take them all;
    `present_overlays` commits their buffers with the primary plane untouched — nothing composed,
    no GPU work, a frame record with no passes (`StageCounters::overlay_frames`), frame callbacks
    with the commit (DR-37), feedback at its flip. Otherwise the windows' rectangles are damaged
    and the frame is composed, which plans them again.
  - **Buffers.** A buffer is held from the plan that puts it on a plane until the host gives it up
    after the flip that replaced it (as DR-31's). A composed frame's overlays are committed only
    when its GPU work is done, so a buffer it was the first to plan is remembered with the frame
    (`overlay_flight`); if the frame is discarded the display never showed it and no host reports
    it, so the Stage lets it go then (`overlays_flipped`, called from `on_flip`).
  - Not done: the overlay planes' formats in the program's dmabuf feedback (a scan-out tranche per
    overlay, so a video decoder can allocate what the plane takes); YUV buffers (the Stage samples
    RGB only); a window under a stream command (the arrows, the proxies) is composed.
  - Tests: `planes_null` (a video window on an overlay, its next frames committed alone with
    nothing composed, buffers given back after the display let them go, frame callbacks each
    frame; no video, alpha, or a host without overlay planes: composed; a window mapped above it
    over its rectangle takes it off its overlay, one elsewhere does not, and it returns when that
    window goes); host-drm's mocks for the host side.

- **DR-43 — The static colliders of a spatial world go to Dynamics** (Dynamics' D-31 and D-35:
  the Stage holds World's model, so it is the sender; `scene::statics`, `stage::spatial`).
  - **What:** each World object as Dynamics' `StaticShape`: slabs and room proxies as oriented
    boxes (a unit box under the pose about its mesh's centre, as `Colliders::from_world`); model
    meshes as their finest level's triangles in model space under the pose, its scale the pose's
    largest (uniform); terrain tiles as height grids from their 65 × 65 vertices (rows along y,
    heights along z; a turned or scaled tile is skipped). Shader meshes and splat clouds have none.
  - **Ids are stable:** a World object's slot; a terrain tile's key with the high bit set
    (`tile_id`), so a tile rebuilt under another slot keeps its id.
  - **When:** once when a view becomes spatial (`set_spatial`) for its workspace's Dynamics world,
    then at each new `Colliders.version` (`Stage::set_colliders(world, Arc<Colliders>)`, the
    owner's snapshot of the static geometry, kept for the camera's collision), never per frame.
    Each sync diffs against what that Dynamics world holds: what appeared or changed is sent with
    its shape, what went, hid or can no longer be built with `None`. O(objects) per sync.
  - **Each mesh once:** a mesh's vertices and triangles are built once (keyed by its id and arena
    ranges, so a reused id is told apart) and shared by every instance (the same `Arc`s); an
    unchanged shape is not sent again (equal values, the same arcs).
  - **The Dynamics world is made first** (`Stage::ensure_world`, shell's, made `pub(crate)` with
    the coordinator's approval): Dynamics drops commands for a world it does not have.
  - Tests: `scene::statics` (everything once, then nothing; a moved model, a hidden slab and a
    removed proxy are exactly three commands; two instances share one mesh; tile ids distinct and
    apart from object ids).

- **DR-44 — Streams culled to the damage, and an opaque window's damage held by the px it paints**
  (the coordinator's choice after DR-40's refinement was measured: a program-only frame drew
  302 K fragments and took 0.353 ms of GPU, no less than before DR-40).
  - **What was wrong.** Two things kept DR-40 from cutting a program-only frame down to its window.
    The damage filter keeps every stream command whole (the arrows: one command for all 2,000 of
    H1), and when a stream lies below the covering window the refinement draws what lies below once
    over the whole damage. And the window's damage was rounded outwards while its hole was rounded
    inwards, so at a fractional position 1 px strips of damage lay outside the hole and the below
    part was always drawn.
  - **The px a surface paints** (`compose::painted_box`): a surface's quad has hard edges
    (`MODE_TEXTURE` draws with full coverage), so it paints exactly the px whose centres it covers
    (the left and top edges included, as the rasteriser's rule). Opaque windows' holes are those
    px (they were the px covered wholly, a strip smaller); and an exact window's surface damage is
    cut to its surface's painted px (`damage_in_window`): nothing outside them changes when only
    its content does. A frame that changed only an opaque window therefore lies inside its hole,
    and nothing below it is drawn — no background, no item, no stream: the window's quad alone.
    The filter then starts at that window's first command (`filter_culled`'s `from_owner`), so
    nothing below it is even looked at. The window is sampled where it is (nothing is snapped).
  - **Streams culled** (`DrawList::filter_culled`, for damage-filtered frames): an edge or proxy
    stream command becomes the runs of its instances whose boxes meet the damage — an arrow's box
    is its two ends' boxes together grown by how far its shaft and head reach (`edge_reach_px`, for
    styles up to 8 units wide, the shader's own head rule), a proxy's its row's box grown by 2 px.
    At most 16 runs per stream (runs fewer than 8 instances apart are one; past the cap the last
    run grows to the last instance kept), and never at the cost of a later command: each stream's
    room leaves one entry per command after it. A stream nothing of which meets the damage is left
    out. The marks stream (empty until shell's marks land) is kept whole. CPU: O(the streams'
    instances) per damage-filtered frame, a few µs for H1's 3,000.
  - **Measured** (`measure.sh programs-load`, 26 November 02:30–02:34, not quiet (no 30 s
    without a compiler in 5 minutes; load 4.3 → 1.1), three runs, median [range]; one 480 × 270
    program over the idle H1 canvas, alone / beside a back-to-back H1): GPU p50 **0.115**
    [0.115–0.123] / **0.160** [0.135–0.200] ms, against 0.403 / 0.416 before DR-40 and 0.355 /
    0.508 with DR-40 refined; p95 0.39 / 0.26 against 1.15 / 0.77; fragments 131 K (the window's
    129.6 K) against 437 K and 302 K; the fence's p95 alone 0.90 ms against 1.75. The Stage's CPU
    per program frame went from 0.44 to 0.48 ms with the culling over H1's 3,000 stream
    instances; so the filter now starts at the covering window when it holds the damage (nothing
    below is looked at). Measured again (02:46–02:54, not quiet: other workstreams' compiles at
    the start; load 6.9 → 1.4): with the filter's start, the Stage's CPU per program frame is 0.343
    / 0.294 ms alone / loaded against 0.460 / 0.392 before DR-40 and 0.462 / 0.389 with the culling
    alone, the GPU unchanged (0.139 / 0.160); beside 1, 10 and 50 still windows the CPU is 0.291,
    0.302 and 0.414 ms against 0.436, 0.442 and 0.489 with DR-40 refined, the GPU's p50 0.113–0.140
    against 0.352–0.360 and its p95 0.19–0.47 against 1.19–1.24 ms.
  - Limits: an arrow style wider than 8 units at a large zoom could be culled at its fringe; the
    marks stream needs bounds per instance once it has content (its rows' boxes, the live
    rectangle's world box).
  - Tests: unit tests (`painted_box`; `cull_runs` inside its command and under its cap;
    `filter_culled` keeps only the arrows and proxies that meet the damage, nothing for a damage
    nothing meets, one run each when there is no room); `partial_redraw` on lavapipe with
    GPU-assisted validation (every partial image equal to its full redraw, bit for bit; its count of
    partial frames is 5 of 6 there with or without this change, a known issue); the `program`
    scenarios on lavapipe: a program frame draws 129,600 fragments, the window's 480 × 270 exactly
    (248,621 before), only naga's `VUID-StandaloneSpirv-None-10684`.

- **DR-45 — Nested presentation feedback carries the parent's own refresh count** (DR-41's "not
  passed through yet"; DR-34's sequence). The nested host reads `seq_hi`/`seq_lo` of the parent's
  `wp_presentation_feedback.presented` and passes it as `HostEvent::Presented { seq }` when the
  parent's flags include VSYNC (`None` otherwise: a sequence is meaningful only for a
  presentation synced to its vblank). `surfaces_shown` gives programs that count as the
  `wp_presentation` sequence and counts on from it; without one it counts refreshes from the
  times, as before. The flip path, and hosts whose flip is the presentation, pass `None`.
  - Made under the coordinator's one-off in shell's files (26 November): the variant's field in
    `host/mod.rs`, its match in `stage/input.rs`, `on_presented`'s argument in `stage/mod.rs`, the
    nested host's forwarding in `host/nested.rs`; render's `gpu/wsi.rs`, `stage/windows.rs`.
  - Tests: the null and nested suites unchanged (their hosts give no sequence); the Compositor's
    mpv check nested to rerun.

- **DR-46 — A program's cursor surface becomes a cursor image at its commit** (the coordinator's
  approved design for programs' cursors, step 1 of 3). `surfaces::Commit` carries
  `cursor_hotspot` (the Compositor's, for cursor surfaces; the glue maps it, one line granted in
  `crates/interface/src/programs.rs`). A commit with it reads a shared-memory buffer into a premultiplied
  ARGB `CursorImage` there and then (the program may not touch the buffer until it is released),
  at most 256 × 256 (what a cursor plane takes), with a serial new at every image or hotspot; a
  commit without a buffer moves the hotspot; a dmabuf, a larger buffer or a failed copy gives
  none, and the default arrow stands in. `Stage::program_cursor_image(surface)`. Next: shell's
  cursor path shows it (`CursorSent.image`, `CursorUpdate::Image` on a change,
  `Host::set_cursor_image` on hosts without a cursor plane, the nested host's own cursor
  surface), under the coordinator's one-off.
  - Tests: `cursor_null` (an image with its hotspot and pixels; a hotspot moved with a new serial;
    none past 256 px or for a surface without the role).

- **DR-47 — A program's own cursor image reaches the pointer; the nested host shows it as the
  toolkit's custom cursor** (steps 2 and 3 of the coordinator's approved cursor design; made in
  shell's files under the coordinator's one-off, 26 November).
  - **The shell side.** `CursorSent.image: Option<(surface, serial)>`. While the window with the
    pointer has `ProgramCursor::Surface(id)` and `program_cursor_image(id)` is `Some`,
    `cursor_wanted` asks for that image instead of a shape's; `take_cursor_update` sends
    `CursorUpdate::Image` when (surface, serial) changed or the cursor was hidden, else `Move`. A
    new image while the output is idle arms a cursor-only commit with no new hook: its serial
    makes `cursor_pending` true at the next `arm_dirty`. On a host without a cursor plane
    `sync_host_cursor` calls the new `Host::set_cursor_image(o, Some(&image))` (a default no-op),
    again at each new image or hotspot, and `set_cursor_image(o, None)` then `set_cursor_shape`
    when the program goes back to a shape. A surface with no image the Stage can read (none
    committed, a dmabuf, past 256 px) shows the default arrow, as before.
  - **Deviation (approved): winit's `CustomCursor`, not a cursor surface of our own.** The design
    said: a cursor `wl_surface` of the nested host's own, a `wl_shm` buffer, `wl_pointer.set_cursor`
    with the hotspot divided by the parent's scale. The nested host has two `wl_pointer`s on one
    connection, winit's and the seat reader's (DS-1), and winit applies its own cursor again at
    every enter. Two parties setting the cursor at each enter, in an order neither controls, would
    leave the wrong one up. winit's custom cursor is that same mechanism (its cursor surface, a
    `wl_shm` buffer from its pool, `set_cursor` with the hotspot divided by the parent's scale, a
    viewport for a fractional scale), and only one party sets the cursor; winit applies it again
    at each enter. The cost: winit takes straight RGBA and premultiplies it again, so a
    translucent pixel may be off by 1 in 255. Each image is applied once. It is made visible only
    when it replaces a shape, and the connection is flushed, since an idle window has no frame due
    to carry the request.
  - **Gap: the hotspot's unit.** The Compositor's hotspot is surface-local logical px, and the
    image is buffer px. The glue now multiplies the hotspot by the buffer scale (approved; render's
    DR-46 line in `crates/interface/src/programs.rs`), so `CursorImage.hotspot` is in image px, as a
    cursor plane needs. The image's own density is not carried. The nested host divides by the
    parent's scale, so a program that draws its cursor at a scale other than the one it was told
    shows it at the wrong size: Xwayland at 1 on a scale-2 parent shows it at half size. A cursor
    plane shows it 1:1 in device px. The reference panel is at scale 1.
  - **Known.** A cursor plane has no `CursorUpdate` that restores the host's own arrow. With no
    theme image for `CursorShape::Default`, a program's image therefore stays on the plane after
    the pointer leaves its window. The Program loads the theme's arrow (P-6). Otherwise a variant
    for the host's own image is needed, with one arm in host-drm. A cursor surface with a null
    buffer attached shows the default arrow, where Wayland means no cursor (programs hide the
    cursor with `set_cursor(NULL)`, which is `ProgramCursor::Hidden`).
  - Tests: `cursor_null` (on a host without a cursor plane: the image, a new image, a moved
    hotspot, then a shape after it, then the image again; on a cursor plane: one image, motions as
    moves, one image per new image); the nested host's unit tests (premultiplied to straight RGBA;
    the hotspot kept inside; an image the toolkit cannot take refused); shell's null suites
    unchanged.

- **DR-48 — The outputs that show a program window, and the scale its program draws at, go to
  the glue** (`SurfaceEvent::WindowOutputs { window, outputs, scale_120 }`; `02d` §9.2 "Scale …
  programs are told through the fractional-scale protocol", D6; the Compositor's queued item).
  - **Reading.** "Shows" means inside a view's visible set and not hidden, whether covered or
    not. `wl_surface.enter` means "within the scanout region", which a covered window still is.
    Frame callbacks stop for a covered window (D14), but enter and leave must not flap with
    occlusion. The visible set uses the view's fat bounds, so enter may come slightly before
    the window is in the viewport. The scale is the largest among those outputs, so the window
    is sharp on the densest, in 1/120 (fractional-scale-v1's unit). It is kept while the window
    is on no output, so a window brought back is sharp at once.
  - **How.** The `WindowContent` gains `shown_in` (views, covered or not, beside `views`, which
    stays the drawn set) and `told`. `note_window_visibility`, run when a view's list is
    rebuilt, ends with `tell_window_outputs`. That is O(windows), and an event goes out only on a
    change. A pan that keeps a window on the same outputs tells nothing.
  - **The glue** (under the coordinator's one-off; the Compositor is paused):
    `set_surface_outputs` with those outputs' ids, then `set_surface_scale` while the window is
    on at least one. The temporary wildcard arm (4496a1fb) and its allow are gone. The
    configure's `set_surface_outputs` with every output stays for the first buffer. Under the
    same one-off, the same commit maps shell's `ProgramEv::Close` (DS-48) to `close_toplevel`
    and gives the cursor hotspot in buffer px (DR-47).
  - **Not built: D6's zoom bucket.** Output scale × {1, 1.25, 1.5, 2, 2.5, 3}, after 300 ms of
    stable zoom, for focused, hovered or large windows, never below the output's scale. It is
    the same event with the bucket in `scale_120`.
  - Tests: `outputs_null` (two outputs at 1 and 1.5 showing one workspace: both, then A alone,
    then none with the scale kept, then B alone; nothing told for a pan within them).

- **DR-49 — A transaction ensures the text of the chunks it replaced, once per item update**
  (C6.5 "O(visible text chunks + missing glyphs)"; Content's finding on 26 November).
  - **What was wrong.** `apply_chunk_patch` ran `ensure_item_text` for every chunk it replaced in
    place. That walked all the item's chunks in every view that shows it, plus the curve-wait
    scan over all their glyphs, so a transaction cost O(patches × the item's glyphs). A terminal
    take of 60 row patches walked 60 lists 60 times, before Content's C-95.
  - **Now.** `apply_chunk_patch` returns what it replaced in place: the Summary chunk or a slot,
    or `None` when the lists that show the item are rebuilt. The update ensures once, after its
    last patch, only those chunks (`ensure_text` with `TextScope::Patched`), and the curve-wait
    scan covers the same chunks. A chunk that was not replaced has nothing new. An update that
    rebuilds the lists ensures nothing itself, because `rebuild_list` ensures the text of every
    visible item. `ensure_item_text` is `TextScope::All`, for list rebuilds, zoom buckets and
    glides.
  - **Measured** (26 November 04:51–04:57, the measuring lock, **quiet**, load 4.1 → 1.8;
    `tests/text_ensure_null.rs`, release, null host at 240 Hz; Stage CPU µs per transaction,
    three runs each, before and after round robin, each run the median of three; binaries
    `bins/text-ensure-{before,after}` with their trees; `measure/ensure-1126/`):

    | Transaction | Before | After |
    | --- | --- | --- |
    | Markdown, 40 paragraphs of 100 glyphs, 1 replaced | 14.1 [13.3–14.8] | 4.7 [4.6–4.7] |
    | Markdown, 10 of the 40 replaced | 105.2 [104.7–106.1] | 9.1 [8.5–9.2] |
    | Terminal take, 60 rows each listing its glyphs (before C-95) | 488.9 [485.6–523.6] | 24.5 [24.0–25.5] |
    | Terminal take, 60 rows and one glyph chunk (C-95) | 37.9 [30.5–38.3] | 14.2 [14.1–14.3] (two runs) |

    These were taken before DR-50, while a view's exact context was never set. The ensure then
    did the curve-wait scan and the loops but no exact set checks. With DR-50 each ensured chunk
    also costs its exact check per view, which keeps the gap.
  - Tests: `text_ensure_null` (a document's in-place replacements applied whole, the Stage at
    rest; the measurement, ignored).

- **DR-50 — A flat view at a steady scale has its exact context, so Live text at rest takes the
  exact path** (C6.2 "one per distinct at-rest device scale of a flat view", C6.5 "kind = Exact:
  when v.SCALING clears").
  - **What was wrong.** `View.exact_ctx` was created as NONE and never set, since the first
    build (dd011aec). The shader looks up the exact raster of any glyph that is not
    `SCREEN_SIZED` through `view.exact_ctx`. Live text therefore never had an exact base: the
    text of documents, the terminal, the editor and Live cards. Its ladder sets are ensured only
    while gliding or scaling, so at rest it fell through to the curve path, about 250 operations
    per fragment (U4), every frame that drew it. Summary labels use `label_ctx`, which was set,
    so the suite and H1 never showed this, and the stand-in Content drew only summaries.
  - **Now.** In compose step 5, a flat, axis-aligned view whose scale is steady (no `SCALING`)
    takes `exact_ctx = ctx_for_scale(px_per_unit)`. That is the scale an exactable glyph is drawn
    at: an unscaled item, `s = px_per_unit`. When the context changes (the first frame, a settle
    after a zoom), the visible Live text is ensured once (`ensure_view_exact`). From then on,
    list rebuilds and transactions ensure at that context (DR-49). During a zoom nothing changes,
    because the shader takes the ladder while `SCALING` is set. Rotated and spatial views keep
    NONE, since C6.1 puts their text on the ladder and the curves.
  - **The hand-over.** The settle frame draws with the new context before its rasters exist.
    Each glyph takes the ladder, from the sets the zoom ensured, or the curves, and the exact
    raster replaces it a frame or two later when the worker's batch lands and damages the
    rows (C6.3, `05b` §2). The weight does not jump. On lavapipe, Live text's ladder and curve
    images carry 1.028× and 1.035× the exact image's ink, as labels do (1.030×, 1.037×). Where
    they differ, by 0.32 and 0.26 of the exact image's ink (labels 0.31, 0.25), the difference is
    hinting and placement. Exact puts glyphs in quarter-pixel bins and on whole-pixel baselines,
    so a glyph moves by at most 1/8 px across and 1/2 px down at the switch. That is the
    design's, as for labels.
  - **Budget.** One context per distinct rest scale (1 KiB of `exact_base` each); exact sets per
    face and size from the shared atlas (6 pages). Set eviction (C6.2's least-recently-used) is
    still not built. After enough distinct rest zooms the atlas fills, and the glyphs of a new
    size stay on the ladder or the curves, which is where all Live text was before this. That is
    the next step of the text package.
  - **The measurement's scene.** `SummaryLook::live_text` (proof `--live-text`) draws the stand-in's
    titles and bodies under an ordinary inner node, scaled with the view like Live text. The
    `livetext` batch of `measure.sh` pans it at zoom 1 with six body lines per card.
  - **On lavapipe** (one run each, 4 s, `pan --one-output --zoom 1 --body-lines 6 --live-text`,
    validation on; `lvp/run/lt-dr49`, `lt-dr50`): the output pass took 30.4 ms before and
    26.9 ms after. Fragments fell from 3.69 M to 3.44 M a frame, because a curve glyph's quad is
    its outline's box grown by a pixel, and an exact one is its bitmap. Lavapipe runs every path
    on the CPU, so the curve path's cost per fragment shows less there than on a GPU.
  - **On the GPU** (`measure.sh livetext`, 26 November 05:28–05:31, **quiet**, load 2.0,
    package 82 °C, headless 1920 × 1080 at 60 Hz; `bins/stage-proof-dr49` against `-dr50`,
    three runs each, interleaved; `measure/mix-1126/lt-*`):

    | Live text panned at zoom 1 | GPU p50 ms | GPU p95 ms | Fragments | Back to back |
    | --- | --- | --- | --- | --- |
    | before (curves) | 3.055 [3.042–3.064] | 3.40 | 4.05 M | 291 fps, GPU p50 2.69 ms |
    | after (exact) | **1.726** [1.716–1.731] | 4.36 | 3.73 M | 322 fps, GPU p50 2.23 ms |

    The GPU's time for this frame falls by 43 %. Frames on time are the same before and after,
    95.0 % [94.2–96.7] and 95.8 % [95.0–96.7], all of the late ones the GPU's. The longest late run
    was 2 before and 4 after: at a sixth of the duty the GPU runs at its lowest clock (100 MHz
    requested at the start), and the lead does not cover the slowest frames (design issue 9;
    fence deadlines are a no-op on i915, DR-25). The p95 rose for the same reason. Cheaper frames
    make the clock's lag weigh more, which is the open question of the clock items.

- **DR-51 — A flat frame's lead counts the GPU's recurring tail** (the coordinator's ask after
  DR-50's runs; extends DR-23's rule to flat frames; design issue 9).
  - **What was wrong.** Live text panned at 60 Hz has a GPU p50 of 1.7 ms, a p95 of 4.4 ms, and
    a tail far past both. At a sixth of the duty the GPU idles at its lowest clock, and a frame
    that meets it there takes a multiple of its p95. The lead covered the p95 plus a safety
    margin, so those frames came late, up to 4 in a row.
  - **Now.** `LeadEstimator` keeps each class's 98th percentile of the last 60 GPU times
    (`gpu_tail`), with 60 samples the second slowest. A flat frame's lead counts
    `max(p95, min(tail, period / 2))`. One slow frame a second does not move the lead, two do.
    The lead grows only while slow frames recur and falls back within a second after they stop,
    and the half-period cap bounds the latency it costs. Spatial frames keep DR-23's p95 × 1.5.
  - Tests: `present::clock` unit test (one slow frame ignored, a second counts, capped at half the
    period, spatial unchanged). The before-and-after on the GPU (`livetext`, DR-50's binary
    against DR-51's: on time, longest late run, lead) is in the figures when taken.
  - **Measured**, with DR-52 in the same binary (`measure.sh "livetext images"`, 26 November
    06:22–06:26, **not quiet**: two lince-interface compiles at ~7.9 cores, package 89–100 °C, the
    GPU held by its PL4 power limit at 100–300 MHz even back to back; `bins/stage-proof-dr50`
    against `bins/stage-proof-dr52`, a clean snapshot of 90d39ccd; three runs each, interleaved,
    median [range]; `measure/lt52-1126/`). Live text panned at zoom 1: before, 99.44 % on time
    [98.06–100], 2 late [0–7], longest late run 1 [0–2], lead p50 9.12 ms; after, 100 %
    [99.72–100], 0 late [0–1], longest run 0 [0–1], lead p50 8.85 ms. Under that load the GPU's
    p95 (5.2 ms) set both leads, so DR-51's own case (a quiet machine, a low clock, runs of 4) is
    still to be taken, with the clock per frame (DR-53). The pictures rows pass: 128 of the 200
    pictures drawn at zoom 0.42, 99.78 % on time [99.11–100], GPU p50 1.60 ms.

- **DR-52 — A commit that only asks for a frame callback is answered at a vblank's late latch,
  once per refresh, never at once** (the Program's Firefox finding of 26 November: inside
  lince-interface, windowed, about 230,000 commits and 228,000 `frame` dones a run, about 90 per
  output frame, 12 % of the video's frames dropped against 0.7 % natively).
  - **What was wrong** (DR-37 with the nested host's D-48). A commit with no new buffer that
    asks for a callback made `arm_dirty` arm the idle output for `surfaces_want_frame`. On a host
    that shows a frame at once when idle (the nested host) `arm_from_idle` composed at once. The
    frame was quiet, so the clock went back to Idle (`compose_idle`) and `surfaces_frame_done`
    answered the callback on the spot. A program that commits on every done, as Firefox does,
    then spun at the speed of the round trip, with no refresh in it.
  - **Now.** An arm whose only reason is owed callbacks goes through `arm_idle_for_frame`, the
    late latch with the at-once rule off. Each output remembers the vblank it last answered
    programs' callbacks for (`callbacks_answered`), and such an arm targets a later one: at most
    one done per surface per output refresh, on every host. Real damage (a new buffer) still
    composes at once when idle (D-48). FIFO and commit-timing wakeups (DR-34) carry latches or
    damage, so this arm does not touch them.
  - Tests: `callbacks_spin_null`, on a null host that shows at once. A client that commits
    nothing new on every done gets one done per refresh; without the fix it got 1,556 over 30
    refreshes. A client that commits a new buffer on every done is held to the refresh. The
    callback, FIFO, plane and surface suites are unchanged.
  - Tests: `text_paths::live_text_draws_the_same_on_the_three_paths` (lavapipe with GPU-assisted
    validation: only naga's VUID-StandaloneSpirv-None-10684; partial equals full on every path);
    `text_ensure_null::a_replaced_chunk_asks_for_its_new_glyphs_and_nothing_else` (the context
    set at rest; a replaced chunk's new glyph asked for once, a present one never).

- **DR-53 — A measured run records the GPU's clock with every frame** (the coordinator's ask, so
  late frames can be matched to the clock; owner decision `05u` #41 is pending).
  - **What.** `FrameRec` carries `gpu_req_mhz` (the clock the driver requested just before the
    frame's submission: a GPU waking from idle starts the frame at it), `gpu_act_mhz` (the actual
    clock when the Stage saw the frame's fence; 0 once the GPU has idled) and `gpu_throttled` (a
    power or thermal limit held the clock down then). They come from the DRM card of the Stage's
    own device (`gpu::freq`, i915's `gt_cur_freq_mhz`, `gt_act_freq_mhz`,
    `gt/gt0/throttle_reason_status`, or xe's `freq0` files), one `pread` each of a file kept open.
  - **Cost.** About 1–2 µs a read, three a frame, only when asked: the proof turns it on
    (`gpu::freq::record_per_frame`), any program with `LINCE_STAGE_GPU_FREQ=1`; off, nothing is
    opened or read. On i915 from Gen12 none of the reads wakes the GPU: a thousand reads a second
    leave its RC6 residency unchanged (1,842 against 1,799 and 1,810 against 1,810 ms of 2 s).
  - **The proof's summary** (`frame_stats.gpu_clock`): the requested clock (p50, min, max) and the
    awake actual clock of on-time and of late frames, how many of each met a limit, the requested
    clocks of all frames as a histogram, and the first 40 late frames with their GPU time,
    submission-to-fence time, lead and clocks. `summarize.py` prints the p50s and the throttled
    counts; `ambient.py` records the limits at the start and end of a batch (`gpu_throttle`).
  - **Why the requested clock.** i915's `intel_rps_park` lowers the start clock at each idle, but
    not below the efficient clock (RP1, 350 MHz here); below that only RPS's down-interrupts take
    it, while the GPU is awake. The requested clock before the submission is therefore the clock
    the frame starts at; the actual clock at the fence says whether it changed during the frame.
  - Tests: `gpu::freq` unit tests (the sysfs number, no node no files).

- **DR-54 — A workspace no view shows keeps up with Dynamics** (the coordinator's ask, for shell's
  workspace switching, DS-54). `sample_dynamics` skipped the bodies of a workspace no output
  showed, so a switch away during a settle left its cards where they were, and a switch back
  showed them there while Dynamics had them elsewhere (the snapshot was spent by then). Now such a
  body takes the snapshot's newest pose unblended, with no damage and no frame of its own: its
  row's bounds and root are written. A workspace shown on another output is that output's to
  sample.
  - Tests: `hidden_poses_null` (a switch away during a settle and back: the hidden card is at the
    final pose in the frame that moved the shown one, and stays there when shown again).

- **DR-55 — A frame callback asked for while a frame is in flight is answered at the next
  vblank** (DR-52 overcorrected: on the Program's build of 90d39ccd Firefox inside lince-interface no
  longer spun but never painted — 181 commits and 85 dones in 40 s, lince-interface idle, the page
  decoding at 59.87 fps; fullscreen through `--kiosk` the same).
  - **What was wrong.** A frame's submission answers the callbacks owed then (DR-37). A program
    that asks for its next callback with nothing new while that frame is still waiting for its
    flip (Firefox between two video frames) reached `arm_idle_for_frame`, which arms only an idle
    clock. The flip then found no damage and no continuous source and went idle, so the callback
    waited for something else to compose.
  - **Now.** `on_flip` re-arms for the next vblank when a program callback is owed to a surface
    shown on that output (`surfaces_want_frame`). That vblank's late latch answers it, also when
    nothing composes then. So every owed callback is answered at the first vblank after it was
    asked for whose callbacks are not answered yet: one done per surface per refresh, never at
    once (DR-52) and never starved.
  - **Why the tests missed it.** The null host reported its target ready again right after each
    flip, which marked the output dirty and re-ran the arming once the clock was idle. The nested
    host reports its next image when the present thread acquires it, ahead of the flip. The test's
    host now reports no `TargetReady` after a flip, as the nested host does.
  - Tests: `callbacks_spin_null` on that host — an idle output answers a callback-only commit
    within a refresh; a client that alternates a new buffer and a callback-only commit on each done
    (a video player) gets one done per refresh (30 over 30 refreshes; 0 without the fix); a client
    that commits nothing new on every done after its first buffer, 29 over 30 (0 without); a buffer
    client stays held to the refresh (29 over 30).

- **DR-56 — The marks stream: each selection outline a `Rect` in the ring form, through its row's
  root; the live rectangle through a root of the Stage's** (`05al` §2, §4; shell's DS-49 source).
  - **Encoding** (`scene::streams::encode_marks`, in `encode_streams` when `marks.dirty`): one prim
    per selected row in the order selected — a `Rect` of the row's box from its origin,
    `ROOT_DIRECT` on the row's root, so it follows the row with nothing re-encoded — then one for
    the live rectangle. The rectangle's root is a Stage root slot per workspace past the placement
    rows and the capture root (`RECT_ROOT_BASE + workspace`), placed at its corner by
    `mark_root` (cell and offset, exact far from the origin; allowed in captures), rewritten with
    the stream. 32 bytes per outline, as `05al` §2 counts. Hidden rows keep their outline: their
    root hides it (shell's damage of a change is unchanged, and a row shown again needs no
    re-encode).
  - **The style** (`OUTLINE_STYLE`, the Stage's last style id, written once at start): a border of
    one in `shell::select::OUTLINE_COLOUR`, a transparent fill.
  - **The ring form** (gap: `05al` asks for a 1 px outline at any zoom, the design has no prim
    for it). A command whose first vertex is `RING_STRIP_FIRST` (48), ten vertices per instance
    (`DrawCmd::rings`, `CmdClass::Rings`, drawn by the boxes' specialised pipeline), draws a
    `Rect` as a strip of its outer and inner corners in turn: the border alone, its widths device
    px whatever the zoom, and nothing inside it — only the ring's pixels are shaded (a selected
    card that fills the output costs its perimeter, not its area). At rest in an axis-aligned
    view the ring sits on whole device px with its box (the same snap as the root's); while
    gliding or zooming it is antialiased. Spatial views do not draw rings yet (culled in the vertex
    stage; selection in 3D is a later item). `sane` accepts the form.
  - **Cull** (`filter_culled`): ring k is kept when outline k's row box meets the damage, the last
    when the rectangle does; a stream encoded from another source than the one held now (its
    re-encode pending) is kept whole.
  - Tests: `streams` unit tests (one prim per outline through its row, the rectangle last from its
    corner, moving a row re-encodes nothing; the root exact at 10⁹ units), `drawlist` (the stream
    last as rings, culled to row 3's outline, kept whole when stale), `marks_null` (a Ctrl + right
    click and a live rectangle: the probe's ring command and prims), `marks_gpu` (on lavapipe with
    GPU-assisted validation, only naga's 10684, then on the GPU with the hang watcher: the ring is
    the accent on the box's outermost px and the card one px inside, at zoom 1 and 0.5, and the
    live rectangle the same).

- **DR-57 — While no submitted frame can read them, table changes are written straight into the
  table's mapped buffer** (deviation from invariant G3; the coordinator's quick win for a program
  frame's CPU; `04d` §7 P0 named a replacement of the copy as the fallback).
  - **What was costly.** A program-only frame changes one 48-byte surface record. Its
    `vkCmdCopyBuffer` is, on ANV for this GPU, a BLORP blit: the 3D pipeline set up for a copy,
    then set up again for the frame's draws, with a barrier before and after. The profile of a
    program-only frame put 7 % of the Stage thread's CPU in that copy alone.
  - **Now.** The mutable tables live in device-local, host-visible, coherent memory where the
    device has it (`MemoryKind::DeviceMapped`: an integrated GPU, a resizable BAR; else
    device-only as before), persistently mapped. `flush_table` writes a table's dirty ranges
    straight into the mapping (`Table::flush_into`) when no frame is in flight — every slot's
    fence seen — or when the buffer was made for this frame (grown). Host writes before the
    submission are visible to it, so the frame records neither the copy nor its two barriers.
    Otherwise, a frame in flight that may read the table, the staged copy as before. At 60 Hz the
    GPU has finished the last frame when the next is composed, so a light frame takes the direct
    path, and so does H1's thousand roots a frame when the GPU keeps up.
  - **Safety.** Only the Stage thread writes; a frame that fails after the write leaves the GPU
    table equal to the shadow, which is what the next frame wants; `mark_tables_dirty` re-sends
    all of it anyway.
  - Tests: `table` unit test (dirty slots written in place, the rest untouched, a short buffer
    refused); the GPU suites on lavapipe with GPU-assisted validation (only naga's 10684; the known
    `partial_redraw` frame count and `surfaces_gpu`'s missing device node there) and on the GPU
    with the hang watcher (all pass but the same `partial_redraw` count, 5 partial frames of 6).
  - **Measured** (`measure.sh programs-fast`, 26 November 08:31–08:34, **quiet**, the guarded
    builds capped to one core, package 49–91 °C, the CPU at ~1.05 GHz; headless 1920 × 1080 at
    60 Hz, one 480 × 270 program at its own pace, the canvas idle; `bins/stage-proof-dr56` against
    `-dr57`, clean snapshots; three runs each, interleaved, median [range];
    `measure/fast57-1126/`): Stage CPU per program frame 0.314 ms [0.303–0.330] → 0.292
    [0.290–0.298] (−7 %); compose CPU p50 0.181 → 0.167 ms; its stage-and-record part 0.083 →
    0.068 ms (−18 %), submit 0.088 → 0.089; the frame's GPU p50 0.1125 → 0.1033 ms (−8 %, the
    blit gone).

- **DR-58 — A frame that changed one program window and draws it alone is submitted through a
  command buffer recorded for an equal frame before** (the coordinator's fast path for park mode;
  gap: C4 step 10 records every frame, and a program frame records the same commands each time).
  - **What was costly.** After DR-57 a program-only frame (DR-40/DR-44: one opaque window changed,
    the filter starting at it) still began and reset a command buffer, reset its queries, and
    recorded the window's acquire barrier, the target's barrier, a dynamic-rendering pass, the
    scissor, viewport and set, one indirect draw and the release barriers: on ANV that is the
    begin and reset (5.8 % of the Stage thread), the draw's state emission (8 %) and the pass
    setup (1.9 %) of the profile of 26 November.
  - **Now.** `FramePool` keeps 16 recorded command buffers (`FastEntry`), each with a fixed
    region of 1 KiB at the tail of the staging buffer (`staging::FIXED_BYTES`; the ring hands out
    the rest) and a block of queries of its own. `compose::record` offers a frame to
    `FrameEncoder::fast` when it has one flat view, one scissor wholly inside opaque windows (no
    background), nothing below the covering window drawn, no shared-memory copies, no capture
    request or session on the output and no splat image; `fast` takes it when nothing was recorded
    before (no table copy — DR-57's direct writes —, no upload, no atlas or texture preparation,
    no world pass), every program buffer it samples was taken before, and the commands form at
    most 8 runs of one pipeline and 48 commands. The entry is found by its `FastKey`: the target
    (image, view, format, rest layout, size, whether its contents are kept, whether it is a
    scan-out buffer), the textures, the scissor and viewport, the set's generation
    (`SceneBindings::generation`, bumped by every set written), the count of render targets
    destroyed (`DeviceShared::targets_gone`: a new image may get an old handle) and the runs'
    pipelines and lengths. On a hit the frame writes its view block and its commands into the
    entry's region and submits the entry's command buffer with its slot's fence and semaphores;
    on a miss the least recently used entry not in flight is recorded by the encoder's own
    methods (the same commands `record` would make, without `ONE_TIME_SUBMIT`) and becomes whole
    once submitted. An entry whose last submission has not completed is never rewritten:
    `complete` reads the queries of the block its frame used and frees the entry.
  - **Lazy begin.** A slot's command buffer is begun by the frame's first command
    (`ensure_begun`), so a frame of the fast path records nothing into it. An abandoned frame now
    ends the command buffer it began, so its next begin may reset it (before, a buffer left
    recording was begun again: VUID-vkBeginCommandBuffer-commandBuffer-00049).
  - **Pipeline statistics only when measuring.** The statistics pool exists only while
    `gpu::freq::recording()` (the proof; `--lean` runs it as lince-interface does): lince-interface no longer
    resets, begins and ends a query per frame for a figure nobody reads.
  - **Whole frames covered by one opaque window** (DR-40 extended): a frame not filtered by damage
    whose scissor lies wholly inside the covering window's painted px draws from the window's
    first command (`covered_from`), so a fullscreen program on a host that cannot scan it out
    (nested, headless) draws its quad alone, and takes the fast path.
  - `LINCE_STAGE_FAST_PATH=off` records every frame (before-and-after runs in one binary).
  - Tests: `fast_gpu` (a program window's frames over three buffers: every frame's box shows the
    program's newest pixels exactly and nothing around it changes; recorded once per buffer,
    replayed after; with the switch off, never taken), on lavapipe with GPU-assisted validation
    (only naga's 10684) and on the GPU with the hang watcher; every GPU suite and the lavapipe
    `program` scenarios (idle and still windows: 275 and 272 frames replayed, 3 recorded).
  - **Measured** (`measure.sh programs-fast`, 26 November 09:52–09:57, **not quiet**: an `engine`
    compile in the capped build slice; headless 1920 × 1080 at 60 Hz, one 480 × 270 program at
    its own pace, the canvas idle; `bins/stage-proof-dr57` against `-dr58`, clean snapshots of
    6f0033b8 and 8b58a030; three runs each, interleaved, median [range]; `measure/fast58-1126/`):
    Stage CPU per program frame 0.322 ms [0.305–0.370] → 0.262 [0.254–0.321] (−19 %); the same
    binary with the fast path off 0.319 [0.307–0.363]; as lince-interface runs it (`--lean`: no
    statistics, no GPU clock) 0.243 [0.242–0.285] (−25 %). Compose CPU p50 0.182 → 0.125 ms: its
    stage-and-record part 0.077 → 0.017 ms (−78 %), the submission unchanged (0.095 ms, the
    kernel's). GPU p50 unchanged (0.106 ms). Nested (a window in Niri, a callback-only commit after
    each buffer): Stage CPU 0.426 [0.425–0.445] → 0.371 [0.368–0.396] (−13 %), stage-and-record
    0.071 → 0.016 ms; the Stage, present, tap and seat threads together 0.695 → 0.639 ms per
    frame. After the first frames every frame took the fast path (710–715 replays a 10 s run;
    recorded 3 times headless, 9 nested: 3 swapchain images × 3 buffers).

- **DR-59 — Wake coalescing: the Stage is the one reader of the nested host's parent connection,
  the present thread wakes it only when it awaits an image, and the watchdog sleeps on deadlines**
  (the coordinator's item 2 of round 7; main's one-off for shell's `host/nested.rs`,
  `host/seat.rs` and `watchdog.rs`, widened to two default methods in `host/mod.rs` and the loop
  in `stage/mod.rs`).
  - **What was costly** (DR-58's binary, nested, a program at its own pace with a callback-only
    commit after each buffer): per program frame the Stage was woken 8.8 times (the host 4.5), the
    tap thread 2.0, the seat thread 2.0, the present thread 1.0 and the watchdog 2.1. Every parent
    event — a frame callback, presentation feedback, a buffer release, a pointer motion — woke
    three readers of the one socket (the tap thread, the seat thread, the Stage through the
    toolkit's descriptor) in libwayland's read rendezvous, and the tap's message woke the Stage
    again; the present thread's `Acquired` woke the Stage every frame although it takes the image
    only at its next frame; the watchdog woke with each turn's first unit and 10 ms later.
  - **One reader.** Before the Stage blocks (`Host::before_block`) the nested host dispatches the
    tap's and the seat's queues on the Stage's thread: events another reader queued meanwhile (Mesa's
    WSI reads the socket in a present thread when it waits for a free image) are handled at once,
    without blocking. Otherwise it takes the connection's read guard (`WaylandTap::prepare_read`)
    for the wait alone. When the Stage wakes (`Host::after_wake`, the bit of each host source that
    was readable) it reads the socket if its bit is set and drops the guard otherwise; `poll`
    dispatches the two queues and pumps the toolkit, whose events came through the same read. The
    guard is held only inside `epoll_wait` (level-triggered on the socket) and nothing calls
    libwayland while it is held, so a present thread's `read_events` waits at most for the
    Stage's wake: while the guard is held no read completes elsewhere, so what made the socket
    readable is still there when the Stage reads. The toolkit's own descriptor left the Stage's
    `epoll`; the tap and seat threads are gone (`SeatReader::dispatch`, `WaylandTap::dispatch`).
  - **The present thread's image.** `Acquired` goes into its ring without a wake. `acquire` takes
    it; an output that finds none is marked `awaiting` and arms the Stage's present wake (looked
    at again after arming), which the next acquisition fires; a refused frame, a new swapchain
    and a lost surface fire it always. ("Queued only on failure" was already so.)
  - **The watchdog's deadlines.** The Stage arms a timer (`watchdog::Deadline`, a timerfd) when its
    loop wakes from a blocking wait, at now + 4 ms, and disarms it before it blocks again. The
    watchdog polls those timers and the eventfd its other heartbeats wake (Content's, as before),
    with a timed wait to a running unit's beginning + its limit once a deadline has passed, and
    every 10 ms while a unit is over its limit. A turn that ends in time costs the watchdog
    nothing; the Stage pays two `timerfd_settime` calls per blocking turn.
  - **Kept:** the frame fence's wake (DR-51's lead needs the submit-to-fence time).
  - **The deadline's cost, measured** (26 November, after DR-61; the coordinator's question): about
    11 `timerfd_settime` a program frame on the Stage thread, two per blocking turn at about 5.7
    turns a frame. A pair costs 0.85 µs on this machine (a C loop at nice 19, load 15), so about
    4.9 µs a frame, about 2 % of the Stage's 0.248 ms per program frame. Not disarming before
    blocking (arming only when no deadline is pending) would cut them to one to three a frame. But
    a deadline that fires while the Stage is blocked still wakes the watchdog: a cross-core wakeup,
    about 4–7 µs and a C-state exit each, one to three a frame with the Stage's clusters of turns.
    That is the worse trade, so the deadline stays as it is (agreed with the coordinator).
  - **Proof of no stall** (main's condition; `measure.sh programs-wakes`, 26 November 10:34–10:42,
    **quiet**; nested, a window in Niri; 30 s of continuous frames — the canvas panned — beside a
    program at its own pace, with 500 parent events a second on the tap's queue (`--parent-noise`,
    a `wl_display.sync` each: stand-ins for pointer motion, which this machine's live session
    cannot be given without moving the owner's pointer); `bins/stage-proof-dr58` against `-dr59`,
    clean snapshots of 8b58a030 and 97fa495f; three runs each, interleaved, median [range];
    `measure/wakes59-1126/`): the present thread's acquisitions p50 7 µs → 7, p99 52 [50–57] →
    59 [50–62], max 80 [77–131] → 111 [99–149] µs; canvas frames on time 100 % → 100 %, longest
    run of misses 0 [0–1] → 0; program 60.0 fps both, commit to shown p50 41.5 → 41.6 ms.
  - **Measured** (the same hold; `--lean`; per program frame of a program with a callback-only
    commit after each buffer, the canvas idle; `python3 crates/stage/scripts/wakes.py`):

    | Nested, per program frame | DR-58 | DR-59 |
    | --- | --- | --- |
    | Stage turns woken (by the host) | 8.6 (4.4) | 6.9 (2.4) |
    | tap / seat / present / watchdog wake-ups | 2.0 / 2.0 / 1.0 / 2.1 | — / — / 1.0 / 0 |
    | readers' wake-ups per parent event | 3.47 | 0.99 |
    | Stage CPU ms | 0.380 [0.369–0.405] | 0.409 [0.378–0.424] |
    | Stage, present, tap and seat CPU ms | 0.665 [0.630–0.695] | 0.576 [0.511–0.579] |
    | with 500 parent events a second: readers' wake-ups per event; the four threads' CPU ms | 2.98; 1.267 | 1.02; 0.886 |

    The Stage's own CPU rises by what the tap and seat threads did (reading and dispatching); the
    threads together fall 13 % (30 % with parent events at 500 Hz), and the wake-ups of Lince's
    threads per program frame halve (about 15.7 → 7.9). Headless only the watchdog changes (2.1
    wake-ups a frame → 0; the Stage's CPU 0.288 → 0.289 ms: two `timerfd_settime` calls a turn
    instead of the watchdog's unpark). What still wakes the Stage nested, about once a frame each:
    the latch timer, the frame's fence, the program buffer's readiness, the program's commit and
    the parent's two events (the frame callback and the presentation feedback).

- **DR-60 — A frame's completion reaches the Stage on one timeline semaphore and its eventfd, not
  a sync file per frame** (render's queue item 1, round 8; the coordinator's ask after the count
  of the submission in DR-59's hand-off; refines C4 step 12's exported fence and DR-25).
  - **What was costly.** After each frame's `vkQueueSubmit2` the Stage exported the frame's fence
    as a sync file. ANV's `vkGetFenceFdKHR` waits for the fence to materialise
    (`SYNCOBJ_TIMELINE_WAIT`), exports it (`SYNCOBJ_HANDLE_TO_FD`) and resets the fence
    (`SYNCOBJ_RESET`, copy transference). Then came the deadline (`SYNC_IOC_SET_DEADLINE`, a no-op on
    i915) and `epoll_ctl` to add the sync file; at completion, `epoll_ctl` to remove it, `close`, and
    `vkResetFences` (a second `SYNCOBJ_RESET`). That is eight calls into the kernel per frame besides
    the execbuffer.
  - **Now.** The device enables timeline semaphores and `VK_KHR_external_semaphore_fd` where a
    timeline exports as an opaque fd (`DeviceInfo::timeline_export`). `FramePool` makes one timeline
    semaphore (`gpu::fence::FenceWatch`), exports it once, imports it on the device's render node as
    a syncobj, and keeps one eventfd in the Stage's `epoll` set, edge-triggered. Every submission
    signals the timeline at the frame's serial (stage mask ALL_COMMANDS). A frame with no host that
    takes its fence is submitted without one and arms the eventfd for its point
    (`DRM_IOCTL_SYNCOBJ_EVENTFD`, Linux 6.6). When the eventfd rings, the Stage reads the timeline's
    value (`vkGetSemaphoreCounterValue`, one `SYNCOBJ_QUERY`) and completes every frame up to it, in
    submission order (`FrameFence::Timeline`, `InFlight.fd == None`, `TIMELINE_RANG` in
    `on_fences`). That makes two calls per frame instead of eight.
  - **Why the value and not the eventfd's count.** The eventfd is a doorbell and is never read. It
    can ring once for several frames, and a ring can never be taken for a later frame's: the
    semaphore's value is the truth. The query is also what the Vulkan validation layer sees. With
    completions observed only through the DRM eventfd, the layer took every command buffer for
    pending forever. On the GPU it reported `vkBeginCommandBuffer` and `vkQueueSubmit2` on pending
    command buffers (00049, 03875) and image layouts against unretired submissions (09592, 09600),
    all on the fast path's replayed buffers. Read through the semaphore, both paths validate clean
    with the Khronos layer on the GPU.
  - **Where the sync file stays.** A frame drawn into a scan-out buffer (`TargetImage::foreign`:
    the KMS host's in-fence, `Host::render_done`) still exports its fence
    (`SubmitInfo::sync_file`). So does every frame where the timeline is not available: no export
    (lavapipe has no DRM node), or a kernel without the eventfd ioctl (probed once: an eventfd armed
    on a signalled syncobj must count one at once). `LINCE_STAGE_FENCE_WATCH=sync-file` forces the
    sync file for before-and-after runs. On that path the fence is no longer reset at completion,
    since the export reset it (copy transference); it is reset only where the export failed and the
    frame was waited for (`Slot::reset_due`). That saves one call there too.
  - **The deadline (DR-25, refined).** It is set on the timeline point with a zero-timeout
    `SYNCOBJ_TIMELINE_WAIT` carrying `WAIT_DEADLINE` (Linux 6.4), or on the sync file as before. By
    default it is skipped on drivers whose fences ignore deadlines (i915 has no `set_deadline` in
    6.18), where it cost an ioctl a frame for nothing; the driver is named by `DRM_IOCTL_VERSION` on
    the render node. `LINCE_STAGE_FENCE_DEADLINE=on|off` overrides.
  - **The lead's input (DR-51) is kept.** The Stage is still woken at the fence: the eventfd rings
    from the frame fence's callbacks, as the sync file's poll did, so `frame_completed` timestamps
    the same moment. `t_submitted` is now taken without the export (three ioctls) between the
    execbuffer and it.
  - Also: the present semaphore's signal names ALL_COMMANDS (its stage mask was empty, NONE).
  - Tests: `fence` unit test (deadlines off only for drivers that ignore them); `fast_gpu` asserts
    how frames were watched: on the timeline, every frame, where available; all through sync files
    with the switch. On lavapipe with GPU-assisted validation (the sync-file path: no DRM node),
    every GPU suite and the `program` scenarios show only naga's 10684 (`surfaces_gpu` needs a DRM
    node, as before). On the GPU with the hang watcher, every GPU suite passes on both paths;
    `fast_gpu` with the Khronos layer is clean on both. The null suites all pass.

- **DR-61 — A program buffer not ready at its commit is looked at again by the next latch, and
  joins the epoll set only if its fence has still not signalled** (render's queue item 2, round 8:
  the buffer-readiness wake).
  - **What was costly.** A program commits right after submitting its GPU work, so its fence has
    almost never signalled when the commit arrives. The zero-timeout poll at the commit
    (`fence_signalled`) finds it pending, and the fence went into the epoll set: an `epoll_ctl` to
    add it, a wake of the Stage when it signals, an `epoll_ctl` to remove it, then the latch. DR-59
    counted 1.16 such wakes per program frame nested (`woken_by_buffer_ready`), one of the six the
    Stage still had.
  - **Now.** A pending fence of a surface an output shows is held aside (`PendState::Held`: the
    watches table, not the epoll set). The outputs that show the surface are marked dirty with no
    damage, so their clocks arm for the next latch as for a ready buffer. That latch polls the fence
    once more (`recheck_held`). If it has signalled, the buffer is latched and damaged by that
    latch, with no wake of its own. If not, the fence joins the epoll set (`Waiting`) and the frame
    after its signal shows the buffer, as before. A surface no output shows has no latch coming and
    is watched at once. A held commit replaced before its latch lets its fence go, never watched.
  - **What it costs when the GPU work outlasts the latch.** That latch composes nothing for the
    buffer (no damage was added, no frame submitted): one timer wake that finds nothing, against the
    wake saved on every frame where the program finishes within the Stage's lead. The frame that
    shows the buffer is the same in both cases.
  - Counted by `Stage::surface_probe` (`held_latched`, `held_watched`, all surfaces').
  - Tests: `ready_null` on a 2 Hz output, so a commit right after a presentation has half a second
    before its latch. A fence signalled before the latch is latched by it, and the run's
    `woken_by_buffer_ready` stays 0. A fence still pending at the latch is watched, nothing is
    composed for it, and its signal shows the buffer at the next frame. A held commit replaced
    before its latch releases its buffer and lets its fence go. The surfaces, explicit-sync, FIFO,
    plane and callback suites are unchanged.

- **DR-62 — A program pacing on its frame callbacks is answered at the phase of the output's
  frames, every refresh** (the coordinator's top item after DR-61: the Program's park-mode table
  found Firefox `--kiosk` inside lince-interface locked at 30 Hz for a whole run; refines DR-37, DR-52,
  DR-55 and DR-61).
  - **What happened** (fast-r8, nested 1920 × 1052 at 60 Hz, run 1 of `firefox-lince-fs`;
    `programs-timeline.py target/next-runs/r8-firefox2 firefox-lince-fs-1` and the video surface's
    trace). Firefox commits each buffer without a callback, then a callback-only commit. After a
    late start (two GpuLate frames), its callbacks came in pairs 33.3 ms apart. One was answered with
    the frame that latched its buffer, at the full frame's latch (about T − 9.3 ms: FullFlat's lead
    with the GPU at its low clock). The other came from its callback-only commit and was answered by
    a quiet arm at T − 2 ms: an arm with no damage has class Partial in `arm_ctx`, so its lead was
    Partial's. The first callback arrived 8 ms after Firefox's last draw, and Firefox skipped it every
    time. It drew 1.2–2 ms after the second, which came after the next frame latch, so the buffer made
    only the latch after it: 28.8 vblanks a second without a Stage frame, 31 buffers a second, 48 %
    of the video dropped, a GPU p50 of 4.1 ms against 2.1 in the runs that stayed at 60. Nothing pulled
    the callbacks back to one phase: the frames' lead stayed high with the slow GPU's tail, and the
    quiet arms kept Partial's.
  - **Now.** (1) When a program waits for its next frame on an output — a frame callback owed to a
    surface shown there, or a commit waiting for the latch (`Stage::program_frame_due`) — the arm
    takes at least the class of the output's last frame (`arm_ctx`). Callbacks then come at one
    phase every refresh, whether or not a frame is composed, a period apart, and a buffer drawn on
    one makes the next latch. This also gives a full-screen buffer held for the latch (DR-61: no
    damage until the latch finds it ready) the full frame's lead, where Partial's would have
    composed it late. (2) On a host that shows a frame at once when idle (the nested host, D-48),
    an idle output is not composed at once before the vblank whose latch last answered programs'
    callbacks (`ArmCtx::paced_until`). A program drawing on that callback draws for the latch after
    it; composing its buffer at once answered its next callback a millisecond after its draw, which a
    client like Firefox skips. `LINCE_STAGE_CALLBACK_PHASE=late` restores the rules before, for
    before-and-after runs.
  - **What it costs.** A frame of small damage armed while a program's callback is owed latches at
    the full frame's lead, a few ms earlier than it needed (its own class still feeds the estimates).
    An idle nested output that gets new damage within the lead before an answered vblank composes at
    that vblank's next latch instead of at once.
  - **Reproduced on the null host** (`pacing_null`). The real Stage loop runs on the null host
    showing frames at once while idle (the nested host's way), with a full-screen window and
    simulated GPU times (`Stage::simulate_gpu_ns`: a timer stands in for each frame's sync file;
    7.5 ms a frame puts the full frame's lead near 9 ms). The client draws Firefox's way 1.6 ms after
    a done, and its buffer is ready 1.5 ms after its commit. With the rules before
    (`LINCE_STAGE_CALLBACK_PHASE=late`), every case locked at 26–31 buffers a second in all three
    runs, in two ways:
    - A client that skips one callback, then draws on every done: each buffer was held for the latch
      (DR-61) with no damage, so its arm took Partial's lead. Its frame was composed about 4.5 ms
      before the vblank with 7.5 ms of GPU work, came in late, and flipped a vblank later. Every frame
      was late, one in two vblanks. So DR-61 alone (a0be67e7) composes a full-screen held buffer
      late; DR-62's class rule fixes it.
    - A Firefox-like client that skips callbacks less than 10 ms after its draw: the nested host's
      at-once frame took its buffer and answered its next callback 2.4 ms after its draw. It
      skipped that callback, and the callback after came a vblank later.
    With DR-62 all four cases keep 57–60 buffers a second: the two above, two late frames (25 ms) at
    the start, and buffers ready at their commit.
  - Tests: `pacing_null`'s four cases, each the best of three runs: the test runs at the guards' idle
    priority, and another workstream's load can stall its Stage for a hundred milliseconds, which a
    trace shows as a flip handled that late. Also the unit tests and every null suite (callbacks,
    callback spin, FIFO, planes, ready, surfaces), and the GPU suites on the GPU with the hang
    watcher.
  - **Measured on Firefox** (the Program's `r9-kiosk`, 26 November 14:06–14:12, fixed cap, a clean
    snapshot holding ff5464fb, nested window 1920 × 1052 at 60 Hz, 3 runs interleaved, the hang watcher
    armed; `target/next-runs/r9-kiosk/{summary.txt,timeline.txt}`): no 30 Hz lock-in in any run.
    Dropped inside lince-interface 27 frames (17–33), 1.15 %, against 304 (248–430), 14.9 %, for Firefox
    `--kiosk` directly under Niri (its fullscreen path). The bursts come only at the page's start and
    in the video's own second at ~32 s, which native shows too. Outside them: done→buffer gap p50
    1.7 ms, p95 2.65–2.98 ms, no 23 ms twins, no latch missed, dones and buffers 60 a second, 0.9–1.9
    vblanks a second without a Stage frame. lince-interface 65.8 ms/s and 656 wake-ups a second (r8's kiosk:
    67.2, 709); the Stage thread 50–53 ms/s at about 405 wake-ups a second (r8: 53–54 at about 470).

- **DR-63 — A card Content has built nothing for shows its stored title: the Stage draws a
  stand-in summary, its box and its title, until Content's summary replaces it** (shell's DS-59
  source; gap: `04c` C3 has Content build every summary chunk, so before Content has run — at
  start-up, in a cold workspace, panning onto unbuilt cards — a card showed its colour alone; the
  design's "Summaries for dormant items" (`02b` Part 5) assumes Content is there to build them).
  - **Shaping** stays where the fonts are (the first piece, 20570952): the raster worker's
    `text::titles::TitleShaper` answers `TITLE_SET` requests of up to 64 titles with each glyph's
    face, id, pen and box and each face's units per em (`ShapedTitle`, `TitleGlyph`). The Stage
    asks for each distinct title once and keeps 4,096 shapes (the least recently used quarter
    goes), their glyphs given slots of its own when they arrive (curves asked for then, T2).
  - **The Stage's own glyphs.** The glyph-info table grows by 2,048 slots, the Stage's (Content
    keeps its 16,384); the top 8 font instances are the Stage's (Content keeps 248). In the atlas
    their faces are `STAGE_FACE_BASE` (256) `+ f`: raster sets are keyed by face and their rows
    are dense per face *and per definer*, so the Stage's glyphs never share a row of an exact set
    or a ladder cell with Content's; raster and curve requests name the database's face
    (`db_face`). The cost: a glyph both draw is rastered twice (tens of KiB).
  - **The stand-in.** One range of the Stage's arena per row: the proxy's `Rect` (the box in the
    row's summary colour), then a glyph prim per glyph with an outline (at most 256) at the UI
    label size and inset of a summary chunk (11 px, 4, 2), light or dark by the box's luminance.
    All are `ROOT_DIRECT` on the row's root; the glyphs carry the Stage's `SCREEN_SIZED` prim flag
    (bit 32, `scene::types::stage_prim_flags`), which the shader reads only with `ROOT_DIRECT` (a
    Stage prim has no inner node to carry `IF_SCREEN_SIZED`), in the flat and the spatial vertex
    paths; they are clipped by a Stage clip slot over the box, one per box size, shared. The draw
    list draws a row's stand-in where it would draw its proxy at Summary or Live: one command at
    its stacking rank, so stacking stays exact (not proxy-stream glyphs: that stream's index is
    the stacking rank). An empty title keeps the proxy.
  - **Lifetime.** Only a list rebuild can make a row eligible (levels, content, titles, sizes and
    colours all rebuild the lists), so stand-ins are made or refreshed there, checked by row
    (current when its title, box and colour match: one indexed lookup), counted per view's list
    and let go when no list draws them. A replaced stand-in's lists are rebuilt before they draw
    again; its range is retired (G5). Its text is ensured once per label context, and on the ladder
    when its row starts gliding. Content's first summary rebuilds the lists, which then draw it.
  - **Two fixes on the way.** `resize_item` marks the proxy stream dirty: the stream carries each
    box's size (`encode_proxies`), so a resized row at Proxy kept its old size, and its stand-in
    would have. The atlas's waiting placements (`RasterSet::waiting`, the curve wait, the uploads'
    damage list) were de-duplicated by scanning: a thousand cards waiting on one glyph cost about a
    million comparisons per set — Content's summaries at start-up too. Now a row set: one step.
  - **Measured** (`titles_null`'s ignored measurement, 26 November 14:55–14:58 under the lock,
    quiet but for the capped build slice (two compiles at about half a core each), load 2.6,
    package 96 °C; clean snapshot of fdaff08f, `bins/titles-null-dr63`; null host 1920 × 1080 at
    240 Hz; 1,000 cards of 200 × 60 with distinct titles in a grid of 25, all at Summary at zoom
    0.3, Content building nothing; three runs, median [range]; `measure/titles63-1126/`):

    | | Figure |
    | --- | --- |
    | Spawn → every stand-in drawn | 17.2 ms [15.9–18.3] |
    | Spawn → at rest, rasters landed (untitled cards, proxies only: 6.5) | 22.6 ms [21.2–26.9] |
    | The worker's shaping, per title (16 requests) | 13.4 µs [10.8–13.5] |
    | The Stage's time in the stand-in work at start-up | 3.4 ms [3.3–4.1], 3.4 µs a stand-in, 19 prims each, 33 glyph slots |
    | Sweeping across them at zoom 0.45 for 2 s: per list rebuild (1–2, each re-making about 160) | 234 µs [194–239] |
    | The same sweep, the Stage's CPU over 2 s, titled against untitled | 20.4 [18.9–20.9] against 19.3 [18.4–20.8] ms |

    On the way (trial runs, not under the lock): in a debug build the row set took the start-up's
    stand-in work from 139 to 79 µs a stand-in; in release, ensuring a stand-in's text once per
    label context instead of at every rebuild took it from 5.2 to 4.8 ms and the sweep's rebuild
    from about 490 to 360 µs, and holding the stand-ins in a table indexed by row instead of a
    hash map came before the figures above.
  - **Known limits.** The Stage's glyph slots are append-only and 2,048 (titles in a large script
    could exhaust them: the glyphs past it are not drawn; `standins_refused`). A spatial view draws
    a stand-in's label unclipped, as it draws Content's labels. `lince_wire::ContentGrants` still
    says Content gets "all font instances and glyph slots" (shell's file: its doc to amend).
  - Tests: `titles_null`, `titles_gpu` (lavapipe with GPU-assisted validation, then the GPU with
    the hang watcher), unit tests in `text::exact`, `text::titles`, `stage::titles`.

- **DR-64 — A full glyph atlas evicts the exact set used least recently by no view; freed room
  serves any later size** (C6.2's "least-recently-used by set", not built until now; the
  coordinator's queue item 2).
  - **What was wrong.** Since DR-50 every distinct rest scale of a flat view makes an exact context
    and exact sets. Once the six pages were full, the glyphs of a new size were refused and stayed
    on the ladder or the curves (DR-50 measured the curves at 43 % more GPU time). Entry regions
    and contexts were never reused, so `raster_entries` grew 64 KiB a size and `exact_base` 1 KiB a
    context for the whole session.
  - **Now.** Before each compose `ExactAtlas::begin_frame` stamps the exact and label contexts of
    every view of every output as live. When an image finds no room and the atlas is at its page
    budget (`StageConfig::atlas_pages`, 6), the exact set used least recently — by no live context,
    with nothing on its way (`pick_victim`) — is evicted. Its `exact_base` cells read NONE at once,
    so the frame being recorded and every later one draw its text from the ladder or the curves
    until a context needs it again (the next ensure at that context makes a new set). Its shelves,
    entry region and set slot are freed when the frames submitted before the eviction have
    completed, never earlier: a frame in flight may still sample its texels. The batch waits for
    that room, and while evicted room is still retiring a batch waits rather than refusing its
    glyphs. Ladder sets are never evicted (eight a face, used while zooming and gliding). The
    shelf packer's freed shelves serve any height that fits (split, the rest kept free); touching
    free shelves merge, and a free shelf at the top of a page returns to it, so room left by one
    size serves the next whatever its glyph heights. A new set takes a left region of its size,
    every entry reset to invalid first (`cover_region` only extended the table); a growing set's old
    region retires the same way. Past 64 exact contexts (`MAX_CTXS`) the one no view has had for
    longest takes the new scale: its sets lose it as a user, and its cells are cleared by the next
    ensure or upload, before any frame draws with it. `StageConfig::atlas_evict = false` keeps the
    rule before.
  - **Measured** (`atlas_null`'s ignored measurement, 26 November 15:28 under the lock; one capped
    compile, load 5.2, package 96 °C; clean snapshot of 137d16cf, `bins/atlas-null-dr64`; null host;
    400 glyphs of 20 px in Live chunks, rested at 50 zooms from 1.0 to 2.96 (20 to 59 ppem); the
    counts are bookkeeping, the same on a GPU; `measure/atlas64-1126/`):

    | After rest | Pages (MiB) | Entries (KiB) | Evictions | Off: entries (KiB) |
    | --- | --- | --- | --- | --- |
    | 1 | 1 (4) | 64 | 0 | 64 |
    | 15 | 2 (8) | 976 | 0 | 976 |
    | 35 | 6 (24) | 2,272 | 3 | 2,272 |
    | 50 | 6 (24) | 2,288 | 35 | 3,248 |

    With eviction every size's 54,831 images landed and none was refused. Off, the pages fill at rest
    35 as well, and after that 17,113 glyph images were refused: those sizes stay on the ladder and
    the curves. The atlas texture is the same 24 MiB in both: it never shrinks.
  - **A gap found on the way.** The proof's `--live-text` look (DR-50's measurement) puts scaled
    text in the summary chunk, and the Stage ensures a summary chunk's text at the label context
    only (a summary's title is `SCREEN_SIZED`, C3). That text is therefore exact only where the
    view's scale equals the output's, as at the `livetext` batch's zoom 1; `atlas_gpu` plays
    Content with a real Live chunk instead.
  - Tests: `text::atlas` (shelves split, merge and return to the page; 400 sets of varied heights
    evicted in turn never need a second page), `text::exact` (a full one-page atlas evicts the set
    no view draws and frees it once frame 1 has completed; a set a view draws is never evicted, its
    glyphs refused instead; off, nothing is evicted; an evicted set's region serves the next set with
    every entry invalid; contexts past the cap take new scales with their cells cleared),
    `atlas_null` (a two-page budget over 12 rest zooms: within it, evictions, nothing refused, entries
    bounded; off, later sizes refused), `atlas_gpu` (94 glyphs at 21 px over 25 rest zooms in a
    one-page atlas: 23 evictions, and zoom 1.2 drawn the same afterwards to the pixel; lavapipe with
    GPU-assisted validation, only naga's 10684, then the GPU with the hang watcher).

- **DR-65 — The settle frame after a zoom comes on its own** (C6.4; DR-50 depended on it).
  - **What was wrong.** A view whose zoom changes asks for a wake 150 ms after its last step (its
    `SCALING` flag clears then). The wake (`on_timers`) cleared only gliding rows and armed outputs
    that already had damage. With nothing else changing, no frame followed: the view kept its old
    exact context, and its Live text stayed on the ladder at rest. In the proof and in lince-interface,
    Content's answers to the zoom's demand usually caused frames, which hid it. `atlas_null` showed
    it: twelve rests made one context.
  - **Now.** A due wake adds full damage to its output when a view there has a zoom that has settled
    (or a rotated view's pan): that frame redraws the view whole, as compose step 5 decides anyway
    when the flags change, and takes the view's exact context.
  - Tests: `atlas_null` (twelve rests, twelve contexts), every null suite.

- **DR-68 — A hidden row's new content damages nothing** (a work-at-rest bug the Content agent
  found, through the coordinator).
  - **What was wrong.** `apply_chunk_patch` damaged every view of the row's workspace
    (`damage_row`) whatever the row's flags. An element that hides keeps its rows, and Content
    releases their chunks about 2 s later: each release composed a frame over the element's whole
    box — the edit panel each time edit mode ends, Overview and the file picker (the whole output),
    the palette, the delete dialog, every popup.
  - **Now.** A patch of a row already hidden (`pl_flags::HIDDEN`) adds no damage; its views' lists
    are still marked for a rebuild and the old chunk is retired as before. `set_hidden` still
    damages the row's box when it hides (to erase it) and when it shows (to draw its content as it
    is then), so nothing goes stale.
  - Tests: lince-workspace's `null_stage::a_hidden_panel_whose_rows_are_released_composes_nothing`
    (no frame; one before), the Stage's null suites.

- **DR-66 — The memory audit: every GPU allocation counted by owner, the driver's share by
  difference, resident memory by mapping** (the coordinator's round 10, item 1: "the least
  resources").
  - **The ledger** (`gpu/ledger.rs`). Every `vkAllocateMemory` of the GPU layer is counted under
    its owner — staging, arena, append-only tables, tables, atlas, pictures and their uploads,
    window copies and their uploads, targets, capture, scan-out, imported program buffers, the 3D
    world, other, the proof's programs — with the bytes held, the count, the peak and the
    allocations made: `Buffer::with_owner`, `Image::new(…, owner)`, a `Counted` token beside each
    raw allocation (imports, scan-out, the proof's exports). `Buffer::new` without an owner counts
    the 3D world's calls by their file and anything else as other. Two relaxed atomic adds per
    allocation and per free; nothing per frame. The staging ring records its most in flight and its
    most in one frame.
  - **The driver's own** is what the kernel accounts to the Stage's device (DRM fdinfo
    `drm-total-*`) less the ledger: the driver's state pools, command batches, descriptor pools,
    shader binaries, a nested host's swapchain, the 3D world's layer images (allocated by its own
    code), and the driver's rounding of small allocations (below).
  - **Where it shows.** The proof's `resources.memory.audit_end` (owners, the ledger's total, the
    driver's own, the staging peaks, resident memory by mapping group from `/proc/self/smaps`, the
    allocator's heap from glibc's `mallinfo2`); `LINCE_STAGE_MEMORY_REPORT=<file>` (a thread of its
    own rewrites the same every 2 s, for any program that embeds the Stage: lince-interface);
    `scripts/memory.py <pid>` (any process from outside); `measure.sh memory` (H1, the pictures, a
    program window alone and full screen, H1 nested); the ignored unit test
    `gpu::ledger::tests::the_driver_s_memory_by_step` (the kernel's count around each step of the
    Stage's start, less the ledger's).
  - **First findings** (26 November, the reference machine, ANV of Mesa 26.1.2, H1 at one
    1920 × 1080 output): GPU memory 95.5 MiB = the ledger's 37.7 (staging 16.0, arena 8.0, target
    8.0, atlas 4.0, tables 1.0, append-only tables 0.6) + the driver's 57.9. The staging ring's
    most in flight over the whole run: 0.03 MiB of 16. By step: the device 18.1 MiB of the driver's
    own, the frame pool 2.0, the three append-only tables 7.4 for 0.6 counted, the scene bindings
    10.0 (the descriptor pool of 16 sets of 4,097 sampled images, mainly), the first frame's
    pipelines 3.1, the late ones 2.1. **ANV gives an allocation of 1 MiB or less a slot of a
    power-of-two size class in slabs of 2 MiB and more, one slab set per class, kept after a free**:
    a 4 KiB table costs 2 MiB, a 360 KiB one 4 MiB, a 341 KiB picture a 512 KiB slot; above
    1.5 MiB an allocation is its own buffer object, exact. Resident memory 113.4 MiB: 29.0 of LLVM
    and 18.4 of Vulkan drivers loaded for nothing (DR-67), 48 of heap in use.
  - Tests: `ledger` and `procfs` unit tests (counting and giving back; smaps groups).

- **DR-67 — Only the GPU's Vulkan driver is loaded** (`gpu/loader.rs`; the memory audit's largest
  find, DR-66).
  - **What was wrong.** The Vulkan loader loads every driver its manifests name to ask each for
    devices: inside the development shell 26 libraries (the system's Mesa and the shell's, 13
    each: lavapipe and LLVM among them, drivers for Apple, Qualcomm, Broadcom, Arm, Imagination,
    AMD, Nvidia and virtual hardware). That was 47 MiB of the proof's 113 MiB resident and, in a C
    probe, 157 ms of instance creation and enumeration against 13 ms with one driver.
  - **Now.** The kernel driver of the render node in use (the KMS host's node; else every render
    node, the boot display's first) names the Mesa driver (`library_for`: i915 and xe → Intel's,
    amdgpu and radeon → RADV, nouveau, msm, v3d and vc4, panfrost and panthor, asahi, virtio_gpu,
    powervr, nvidia). The manifests are read where the loader documents it looks
    (`$XDG_CONFIG_HOME`, `$XDG_CONFIG_DIRS`, `/etc`, `$XDG_DATA_HOME`, `$XDG_DATA_DIRS`, with the
    loader's defaults); nothing of a distribution's paths is written in the code. The first
    manifest of that driver is loaded and its `vk_icdGetInstanceProcAddr` given to the loader's
    direct driver loading in exclusive mode; layers still load. The instance's extensions are not
    listed beforehand (listing them loads every driver): the loader's version (1.3.235) says
    whether it has direct loading.
  - **Never without a GPU.** Every driver the loader finds is used, as before: when the
    environment names drivers (`VK_DRIVER_FILES`, `VK_ICD_FILENAMES`, `VK_ADD_DRIVER_FILES`,
    `VK_LOADER_DRIVERS_SELECT`, `VK_LOADER_DRIVERS_DISABLE`: lavapipe runs keep working);
    `LINCE_STAGE_VULKAN_DRIVER=loader`; no manifest of the GPU's driver where the loader documents
    it looks (NixOS outside a development shell: its drivers sit in the loader's built-in directory,
    which no variable names; the fallback then loads them all); the chosen driver gives no suitable
    device or fails to create one. `LINCE_STAGE_VULKAN_DRIVER=<manifest or library>` loads one
    driver (`lavapipe.sh` with `LVP_DIRECT=1` runs lavapipe that way, under validation).
    `DeviceInfo::driver_loading` and the proof's `device.driver_loading` record which.
  - **The driver chosen** is the first manifest in the loader's documented order: inside the
    development shell the shell's Mesa (26.1.2), the same ANV every earlier figure used (the
    loader had enumerated it first).
  - **Measured** (exploratory, not under the lock, H1 at one output on the GPU, the same binary):
    resident 113.4 → 68.1 MiB (LLVM 29.0 → 0, Vulkan drivers 18.4 → 4.7); GPU memory unchanged
    (95.5 MiB). Start-up: below, with the pipeline cache.
  - Tests: `loader` unit tests (the kernel drivers' map, manifests absolute, relative and bare, a
    broken one, the search directories); lavapipe with GPU-assisted validation through both paths
    (`LVP_DIRECT=1`: only lavapipe and the layer mapped); the GPU through both.

- **DR-69 — Small buffers and images share blocks the Stage allocates** (`gpu/heap.rs`; DR-66's
  finding: ANV gives an allocation of 1 MiB or less a slot of a power-of-two size class in slabs of
  2 MiB and more, one slab set per class, kept after a free).
  - **Now.** A buffer or image of at most 1 MiB (`SHARED_MAX`; images from 64 KiB,
    `SHARED_MIN_IMAGE`: the empty texture alone would open a 2 MiB block of images) takes a range
    of a block the Stage allocates (above ANV's slab sizes, which it allocates exactly), first fit with its alignment
    (at least 64 bytes for buffers: mapped writes cast to the tables' structs); a freed range
    merges with its neighbours. Each object keeps its own `VkBuffer` or `VkImage`, bound at its
    offset, so no recording, copy or descriptor code changed: `Buffer`, `Image` and the texture
    array's entries hold a `Backing` (their own memory, a slot, or none) that
    `DeviceShared::release` gives back. Heaps are kept apart by memory type, buffers against
    images, mapped or not, and upload buffers (freed once copied) from lasting objects, so a table
    made during a burst of uploads does not pin a block of freed upload space. A heap's first block
    is 2 MiB and each further one twice its last, up to 8 MiB: a block's tail, too small for one
    more object, stays a small part of it (pictures of 256 px with their mips take 448 KiB with
    their 64 KiB alignment: four fit in 2 MiB, eighteen in 8). Of two empty blocks of a heap the
    larger is freed; one stays for the next allocation. A mapped block is mapped once. Larger
    objects (staging, whole arena blocks, the atlas, the targets, large pictures) keep allocations
    of their own; imports, exports and scan-out images too. The ledger counts the blocks' free
    space as `block_free`, `block_free_images` and `block_free_uploads`.
  - **What it changes.** The append-only tables, the mutable tables at every size they grow
    through, pictures of 256 px and their uploads, shared-memory windows' copies and the empty
    texture no longer each open a slab class; a 341 KiB picture takes 341 KiB, not 512. A frame's
    submission names far fewer buffer objects (every one of them is made resident by the kernel at
    every submit). Measured below with the other cuts.
  - Tests: `heap` unit tests (aligned carving, the gaps it leaves serving smaller ones, merging back
    on both sides); every GPU suite on lavapipe with GPU-assisted validation, then the GPU.

- **DR-70 — The staging ring follows its use** (`gpu/staging.rs`; DR-66: a frame of H1 held at
  most 0.03 MiB of the ring's 16).
  - **Now.** The ring is 2 MiB at rest (`MIN_STAGING_BYTES`). A frame whose need (the same upper
    bound as before) does not fit the free part gets a ring twice as large or as large as the need
    asks, up to 64 MiB, before it begins (`FramePool::fit_staging`); a ring that held less than an
    eighth of itself for ten seconds is replaced by one four times its most, at least 2 MiB. A
    replaced ring stays until the last frame that used it completes; the scene set names the new
    one from the next frame (`SceneBindings::set_staging`), and the fast path's recorded command
    buffers follow the set's generation (DR-58). Glyph images take at most a quarter of the free
    part a frame (and their curves and entries as much again): a burst lands over a few more frames
    instead of growing the ring.
  - **The 3D world keeps its 16 MiB.** The world's descriptor sets (`gpu/world.rs`, the 3D
    workstream's) name the ring's buffer and are not rewritten when it changes, so before a
    spatial view or a flat splat layer makes them the ring is made 16 MiB and never replaced again
    (`StagingRing::pin`). Found on lavapipe: a world drawn after the ring had grown read the
    destroyed 2 MiB buffer (`VUID-vkCmdBindDescriptorSets-pDescriptorSets-01979`).
  - Tests: `staging` unit tests (the sizing rule: grow twice or to the need, refuse past 64 MiB,
    shrink to four times the window's most, never below 2 MiB, keep at an eighth); the GPU suites
    (`spatial_gpu`, `world_gpu`, `slide_gpu` among them) on lavapipe with GPU-assisted
    validation, then the GPU.

- **DR-71 — First arena blocks are smaller** (`gpu/arena.rs`, `scene/alloc.rs`, the Stage's
  construction in shared `stage/mod.rs`).
  - **Now.** The Stage's own first block holds 32,768 prims (1 MiB, in a shared block), Content's
    65,536 (2 MiB); later blocks are whole (4 MiB). A block's grant and its memory say its capacity
    (Content already allocated within a grant's capacity); the Stage's allocator takes a capacity per
    block. The Stage keeps a quarter of its own arena free: at each compose it adds a whole block
    when less is left (`Stage::ensure_stage_arena`); an allocation that does not fit before that
    fails as it always could (a stand-in made at a later rebuild). The null host uses the same sizes.
    The proof's stand-in Content now allocates within its grants' capacities too (it assumed whole
    blocks: a text-dense scene would have written past its first block's end, refused).
  - Tests: every null suite (the stand-ins of `titles_null`, the windows of the program suites);
    the GPU suites.

- **DR-72 — Descriptor sets come from small pools, freed when idle** (`gpu/bindings.rs`; DR-66:
  the one pool of 16 scene sets, each naming 4,097 sampled images, was about 6–10 MiB of the
  driver's).
  - **Now.** Pools of four sets (`SETS_PER_POOL`); a set comes from the newest pool with room, a new
    pool is made when none has (or a pool refuses one); a set retired past its last frame goes back
    to its pool; a pool with no set for 600 completed frames is destroyed, except the current set's
    pool and the last one. The current set and the few retiring behind it fit in one pool; pictures
    arriving one per frame make a second for a while.
  - Tests: the GPU suites on lavapipe with GPU-assisted validation (pictures and windows change the
    set every frame there), then the GPU.

- **Measured, DR-66–DR-73 together** (`measure.sh memory`, 26 November 17:56–18:05 under the lock,
  quiet; clean snapshots: old `bins/stage-proof-dr65` (c46c08bb), mid `-dr67` (6308f4e7: the ledger
  and DR-67), new `-dr75` (0e005aef: the cuts); headless 1920 × 1080 at 60 Hz, one output, nested
  1920 × 1052 in Niri; ANV of Mesa 26.1.2; three runs each, median, the spread under 2 %;
  `measure/mem76b-1126/`). GPU memory is the Stage device's DRM fdinfo total; resident is `VmRSS`:

  | Session | GPU MiB old / mid / new | Resident MiB old / mid / new |
  | --- | --- | --- |
  | H1 (1,000 cards, 2,000 links) | 95.5 / 95.5 / **59.5** | 113.0 / 68.6 / **65.9** |
  | H1 nested (a window in Niri) | 126.4 / 126.4 / **82.6** | 114.1 / 69.8 / **67.6** |
  | Pictures (200 of 256 px, 160 drawn) | 195.3 / 187.3 / **141.2** | 115.4 / 70.4 / **68.1** |
  | A program window alone (480 × 270) | 101.1 / 101.1 / **65.1** | 146.8 / 99.0 / **96.4** |

  H1's new GPU memory by owner: the target 8.0, the atlas 4.0, the arena 3.0, staging 2.0, tables
  1.6, the shared blocks' free space 3.4; the driver's own 37.5 (57.9 before: its slabs, the
  descriptor pool of 16 sets, and the larger swapchain nested: 96.8 → 68.6). The pictures': 60.2 of
  pictures in shared blocks with 17.8 free (their 64 KiB alignment and the last 8 MiB block); the
  driver's own 88.3 → 37.6. Resident memory by mapping, new H1: anonymous 46.0 (glibc's heap, the
  driver's mostly: a null-host run of the same proof is 16 MiB resident in all), the binary 8.0,
  the Vulkan driver 4.7, libc 4.1, the loader and its libraries 2.0. The program scenario's own
  synthetic programs (a device each) are in its resident figure.

- **DR-73 — A nested window's swapchain has the surface's minimum of images** (`gpu/swapchain.rs`).
  The Stage renders one frame at a time and paces it itself: beside the image the compositor shows
  and the one it holds queued, one to render into is enough. It asked one more than the minimum;
  Mesa's Wayland surfaces ask four for mailbox, so the fifth was 8 MiB at 1920 × 1052 doing
  nothing. At least three still.

- **DR-74 — The start-up caches: the pipeline cache per driver and device, validated, in the
  Stage's cache directory; the first frame's SPIR-V cached** (`gpu/cache_file.rs`, `gpu/cache.rs`,
  `gpu/shaders.rs`; the coordinator's round 10, item 2; DR-24 made the cache).
  - **Where.** `LINCE_STAGE_CACHE_DIR`, else the directory the program gives the process
    (`gpu::cache_file::set_cache_dir`, called before the Stage starts: lince-interface is to pass its
    development data's `cache/`). **No default:** without either nothing is kept, so tests and
    agents' runs write nothing under the user's home; `measure.sh` and `lavapipe.sh` point the
    variable at the session's temporary directory, and old binaries measured beside new ones get
    `LINCE_STAGE_PIPELINE_CACHE` there (they would write DR-24's file). DR-24's file was in
    `~/.cache/lince`, the owner's Lince cache directory; the first version of this decision
    defaulted to `~/.cache/lince-stage`, and agents' runs filled it (removed). A product that wants
    a persisted cache passes its directory. A process-wide setting rather than a `StageConfig`
    field: the configuration is `Copy` and shared with shell's code.
  - **Per driver and device.** `stage-pipelines-<vendor>-<device>-<driver version>-<pipeline cache
    UUID>.bin`. One file served every driver before: a lavapipe run (tests, validation) replaced
    the GPU's cache with its own, and the GPU's next start compiled everything again.
  - **Validated before the driver sees it.** Our header (magic, format, the vendor, device,
    driver version and UUID it was written for, the blob's length, a 64-bit FNV-1a sum) and the
    blob's own Vulkan header must match the device and the bytes; anything else starts an empty
    cache, its reason in `StartupTimes::cache_status`. A driver trusts a blob that carries its own
    header: a truncated or damaged one must not reach it. Saved atomically when its contents
    changed (length and sum), not when only its size did.
  - **The first frame's SPIR-V** (naga took about 7 ms of every start, DR-24's figures) is kept in
    `stage-shaders-<key>.bin`: the key hashes the sources, naga's version and the sizes of the Rust
    mirrors that `check_layouts` compares, so a hit is a translation that passed the check; the
    file has a magic, the key, the four word arrays (each must start with SPIR-V's magic) and a
    sum. A miss translates and writes it. `LINCE_STAGE_SHADER_CACHE=off` always translates.
  - **Measured** (`measure.sh startup`, 26 November 18:05–18:06 under the lock, quiet; `-dr75`
    against `-dr65`, so with DR-67's direct loading; one output, headless; three runs each,
    median; `measure/mem76b-1126/`):

    | Caches | First frame ms old → new | Device ms | `Stage::new` ms (of which naga) |
    | --- | --- | --- | --- |
    | none (cold) | 302 → **271** | 102 → 70 | 171 (7.6) → 168 (7.4) |
    | ours alone | 161 → **96** | 110 → 62 | 14.2 (7.3) → **7.4 (0.6)** |
    | the driver's alone | 125 → **83** | 74 → 33 | 15.0 → 14.6 |
    | both (a warm start) | 132 → **68** | 82 → 34 | 14.8 (7.7) → **8.1 (0.5)** |

    The device's time is DR-67's (one driver instead of 26); `Stage::new` loses naga's 7 ms with
    the SPIR-V cache; the pipeline file loads (status 1) with every check passing. The proof's
    "every summary shown" (913 ms warm) is its stand-in Content's bring-up of 1,000 summaries.
  - Tests: `cache_file` unit tests (a round trip; truncated, damaged, foreign, another driver's and
    a lying blob refused; the file's name by driver and device), `shaders` (the SPIR-V file round
    trips; another key, damage and truncation refused).

- **DR-75 — The proof's Live text has real Live chunks** (`standin/content.rs`; DR-64's gap, the
  coordinator's item 4).
  - **What was wrong.** With `--live-text` the stand-in Content put its scaled text in the summary
    chunk, whose text the Stage ensures at the label context only (a summary's title is
    screen-sized, C3): it was exact only where the view's scale equals the output's, so the
    `livetext` batch could measure zoom 1 alone.
  - **Now.** With `--live-text`, an item demanded at Live gets a Live chunk as well — the summary's
    prims again (frame and text, the text under its non-screen-sized node), inserted at slot 0 and
    replaced with every rebuild of the summary. The Stage draws it at Live and ensures its text at
    the view's exact context, as Content's Live chunks; at Summary the summary draws as before. A
    Live demand for an item that already has its summary queues one deferred rebuild.
  - Tests: lavapipe with GPU-assisted validation (`--live-text` at zooms 1 and 1.5), the null suites.

- **DR-76 — New memory is given its pages where it is allocated, not in a frame's submit**
  (`gpu/heap.rs` `prefault`, `gpu/memory.rs`; the 3D agent's report through the coordinator: a 3D
  workspace's first frame spent 9.6–10.3 ms in submit, a 45 MB growth 6.3–7.4 ms, binding freshly
  allocated memory).
  - **Why.** On i915 the first execbuffer that names a new buffer object allocates and clears its
    pages and binds them (every allocation is named by every submission on ANV, which keeps all its
    memory objects resident).
  - **Now.** A new shared block (DR-69) and a new allocation of its own that is mapped (staging,
    arena blocks, upload buffers above 1 MiB) get one byte written per page through their mapping
    when they are made, so the kernel gives them their pages on the allocating thread. On an
    integrated GPU (one memory) the shared blocks of images are host-visible, mapped once, so they
    are pre-faulted too: pictures and their uploads are allocated on the image worker, and their
    first frame no longer pays. Growth within an existing block costs nothing at submit (DR-69).
  - **Not covered:** dedicated device-only allocations (the atlas's pages, the targets, large
    pictures) and the 3D world's buffers, which its own code allocates on the Stage thread: there,
    touching the pages at allocation would move the cost from the submit to the same frame's
    compose. The world's growth would move to a worker (the 3D agent's decision); a pre-faulted
    allocation is there for it (`Buffer::with_owner` with a mapped kind).
  - **Measured** (26 November 18:08–18:10 under the lock, quiet; the pictures' scenario with every
    frame's record, `bins/stage-proof-dr75` against the pre-faulting build of the tree, three runs
    each interleaved; `measure/pf76-1126/`): a frame's submit while pictures land, p99 1.49–1.81 ms
    before against 0.24–0.33 ms after; frames whose submit took over 2 ms, 2–3 a run before (up to
    3.6 ms) against 1 after, the session's very first frame (2.7–2.9 ms: its targets, atlas and
    rings, allocated device-only on the Stage thread).
  - Tests: lavapipe with GPU-assisted validation, then the GPU (the host-visible image heaps only
    exist on an integrated GPU, so lavapipe does not exercise them).

- **DR-77 — The null backend's simulated frames complete on the Stage thread's clock** (main's
  round 11, item 1; shell's DS-79 left it to render: a simulated frame completed after a
  real-time delay, `compose::simulated_fence`).
  - **Now.** A simulated frame (`Stage::simulate_gpu_ns`) records when it completes on the thread's
    clock (`NullGpu::done_at`, by slot: `now_ns()` at its submission plus its GPU time) and its
    timer is armed for that time through `time::timer_ns` (absolute; under a virtual clock as far
    ahead of the real one). Step 0 of every turn (`Stage::virtual_due`, then `simulated_fences`)
    completes the frames whose time the clock has reached, whether or not their timer fired, and
    arms again a timer that fired before the clock got there. With the real clock nothing changes:
    a timer fires at its frame's time.
  - Tests: `virtual_gpu_null` (below, with DR-78): a frame in flight while the clock stands still
    and real time passes (40 ms, the GPU time 7.5 ms) stays in flight, and completes in the turn
    that first sees the test's jump past its time; every other frame completes exactly its GPU
    time after its submission.

- **DR-78 — The Stage moves a test's virtual clock itself, between its turns, from each thing due
  to the next** (`StageCtl::StepClock`, `StageHandle::step_clock`; DS-79's next step, so a timing
  test steps one frame period at a time).
  - **What was wrong.** A test that advanced the clock and then probed the Stage got the probe's
    answer from the middle of a turn: the rest of that turn, and every further probe the Stage's
    control loop found while the test kept stepping, ran on a clock that moved under it. One
    control loop answered hundreds of probes while the clock advanced hundreds of steps with no
    compose, no flip and no fence in between (seen: a frame composed 29 ms after its latch, a fence
    seen 342 ms late). That, not the fence, is why DS-79's virtual `focus_with_follow` passed 5 of
    20 runs beside burners.
  - **Now.** `StageCtl::StepClock { ns, reply }` asks the Stage to move the thread's virtual clock
    `ns` on. At the end of each turn (`Stage::step_clock`, after `ThreadStats::worked`) the clock
    goes to the next thing due — the frame clocks' latches and wakes, the outputs' next vblanks,
    the simulated frames' completions, the input deadline (`next_due`) — or to the step's end, and
    the next turn runs without blocking. Every latch, flip and completion is handled in a turn at
    its own time, and the time never moves inside a turn. A turn at the step's end answers.
    Something already due that a turn did not handle (a test that also moved the clock itself)
    gets up to four more turns at the same time first (`due_now`). Under a virtual clock, step 0
    also marks an output's timer due when its latch or wake is (`virtual_due`), since its kernel
    timer counts real time. The turns' heartbeat units end before the clock moves, so the watchdog
    never sees one span a step. Without a virtual clock (the product, where `test_clock::current`
    is always `None`), a step is only answered, and the per-turn cost is a match and a call.
  - **Exact.** Stepped one period at a time, a 60 Hz output with a 7.5 ms simulated GPU composes
    each frame at its latch, completes it exactly 7.5 ms after its submission and flips it at its
    target vblank, every frame after the second (`virtual_gpu_null`). `focus_with_follow` stepped
    one period at a time at 240 Hz sees a frame about every period of the slide (at least 60
    between the start and the item, never back, none past it).
  - **Measured** (26 November 20:12–20:13, not under the lock; load 10–13 from other workstreams'
    builds, plus ten CPU burners at idle priority in the same build slice, visible at 26–79 % of a
    core each; debug builds): the virtual `focus_with_follow` 20 of 20 (225 ms a run), the
    real-clock form of DS-64 20 of 20 (610 ms a run: it waits for real time), `virtual_gpu_null`'s
    two tests 20 of 20 each. Twice, the same.
  - Tests: `virtual_gpu_null` (stepped a period at a time, every frame exact; a frame held while
    the clock stands still and completed at the jump); the converted `focus_with_follow` (shell's
    `input_null`, under main's one-off); every null suite and the lib's tests.

- **DR-79 — The Stage asks Intel's Vulkan driver for no slab allocator (`ANV_DEBUG=no-slab`): a
  driver-specific tuning through the process environment** (`gpu/driver_env.rs`; main's round
  11, item 2: one or two `DRM_IOCTL_I915_GEM_MMAP_OFFSET` per submit in the 3D agent's strace of
  H2; approved by main with the conditions below).
  - **What maps per frame** (`strace -k`, H1): ANV's batch chaining —
    `anv_batch_emit_ensure_space` → `anv_cmd_buffer_chain_batch`, and
    `anv_cmd_buffer_chain_generation_batch` for its shader-generated indirect draws — takes a batch
    buffer from `anv_bo_pool_alloc`, which comes from `anv_slab_bo_alloc` and is mapped by
    `anv_device_map_bo`: an `MMAP_OFFSET` ioctl, an `mmap` of the whole slab, a `munmap` of the
    rest, and a `munmap` again when it is given back. A command buffer keeps only its first 8 KiB
    batch buffer across a reset, so every frame chains new ones, and slab entries are never kept
    in ANV's buffer pool. H1: 4.1 `MMAP_OFFSET` and 8.4 `munmap` per execbuffer (1,275 over 312 in
    4 s); H2: 1.8 (1,165 over 652 in 8 s). Nothing of the Stage's or the World's maps per frame.
  - **Now.** `driver_env::set_for_process()` sets `ANV_DEBUG=no-slab` unless the environment already
    has the variable: batch buffers are then plain buffer objects that ANV's pool keeps mapped
    (H1: 65 `MMAP_OFFSET` in the whole run, all at start-up; H2: 69). It writes the environment
    only while the process has one thread (it counts `/proc/self/task` and refuses otherwise:
    `setenv` against C's `getenv` in another thread is undefined behaviour), so the program that
    embeds the Stage calls it first in `main` (the proof; lince-interface, the Program's line through
    main). `driver_env::remove_from(&mut Command)` takes it out of every program launched from that
    process, which keeps the driver as the user configured it. The proof records the settings in
    effect (`device.driver_env`).
  - **Conditions (main).** A driver-specific tuning: a Mesa debug option that may change between
    versions, harmless on other drivers (they do not read it); a Mesa that drops it returns to
    ANV's defaults and nothing breaks. The owner's own setting always wins: an existing
    `ANV_DEBUG`, even empty, is left untouched. Child programs never inherit it.
  - **Measured** (`measure.sh slab`, 26 November 20:39–20:45 under the lock, quiet; clean snapshot
    of d8e271c8, `bins/stage-proof-dr78`, one binary, the variants interleaved; one output at
    60 Hz, ANV of Mesa 26.1.2; three runs each, median [range]; `measure/slab78-1126/`):

    | | slabs | no slab |
    | --- | --- | --- |
    | H1: the driver's own GPU MiB | 37.45 | **20.16** |
    | H1: Stage CPU ms a frame | 0.667 [0.664–0.703] | **0.585** [0.541–0.595] |
    | H1: compose CPU p50 / p99 ms | 0.541 / 0.983 | **0.455 / 0.743** |
    | H1: stage and record / submit, ms | 0.256 / 0.106 | **0.138** / 0.118 |
    | H1 back to back: Stage CPU ms a frame | 0.453 | **0.403** |
    | A program window alone (`--lean`): the driver's MiB / submit ms | 37.47 / 0.091 | **18.17** / 0.098 |
    | 200 pictures: the driver's MiB / submit / record ms | 37.61 / 0.136 / 0.237 | **21.2** / 0.266 / **0.124** |

    On-time shares and GPU times unchanged (H1 59.8 frames a second both). The cost is in the
    submit: every small buffer object of the driver's becomes one more entry in each
    execbuffer's list. The pictures make 181 more (256 against 75 created over the run), one small
    private buffer of ANV's per picture, so 200 pictures cost 0.13 ms more a submit (next steps:
    whether pictures can do without it).
  - Tests: `driver_env`'s unit test (nothing set while another thread runs; a program launched with
    the variable in its environment does not see it, another of the user's variables kept).
  - **Spawners without a `Command`** (main's addition, for the Program: a terminal's `PtyCommand`
    takes `(name, None)` pairs, the engine's command runner its own environment):
    `driver_env::names()` lists only what the Stage set, none of the user's.

- **DR-80 — An effect slice is a submission of its own in the frames' sequence** (`04c` C8, the 3D
  workstream's F5; agreed with the 3D agent, main's reorder of round 11).
  - **The shape.** C8 runs a user's effect only in a slice: its own submission, right after a
    frame's (so the frame's fence never waits for it) or alone, at most one in flight, its estimate
    in the GPU queue model, its timestamps teaching the program's cost. Here a slice takes a free
    frame slot (its command buffer and query block) and a serial from the Stage's own counter
    (`Stage::take_serial`), and signals the frames' timeline at that serial with DR-60's eventfd
    armed for its point. Rather than a second timeline and pool: no second semaphore, syncobj
    export, eventfd or `epoll` token; the staging ring's FIFO (released by serial, in queue order)
    stays right if a slice stages anything; every release keyed by serial (scene sets, textures,
    tables) covers a slice that ran after a frame, because a later serial completes later on the one
    queue. The cost: one of the 8 slots while a slice is in flight, and gaps in the frames'
    serials (`begin` only needs them to increase).
  - **API** (`gpu/frame.rs`): `FramePool::begin_slice(serial) -> SliceEncoder` (a free slot, its
    command buffer begun, its queries reset, the first timestamp; `Missing` without the timeline,
    `Exhausted` with no free slot, refused at a serial not above the last); `SliceEncoder::{device,
    gpu, cb, serial, staging, submit}` — `submit` writes the last timestamps, ends the buffer and
    submits it under the queue lock, signalling the timeline and arming the eventfd, and returns a
    `SliceTicket { serial, slot }`; dropped unsubmitted, the buffer is ended and its staging given
    back. `FramePool::slice_done(ticket) -> Option<u32>`: once the timeline has reached the serial
    (the value `on_fences` last read when the eventfd rang: no system call), frees the slot,
    releases staging through the serial and returns the GPU time; `None` while it runs and for a
    ticket already answered. The ring that completes a slice wakes the Stage like a frame's: step 0
    reads the timeline, and the 3D workstream's `spatial_turn` (step 5) sees the slice done in the
    same turn. The scheduling, the at-most-one rule, the GPU queue model's `submitted`/`completed`
    for the slice's estimate and the compose line after `host.present` are the 3D workstream's.
  - Tests: the ignored `gpu::frame::tests::a_slice_is_its_own_submission_in_the_frames_sequence`
    (a slice's work done and timed, answered once, its slot free again; an abandoned slice gives its
    slot back; a serial not above the last refused; every slot taken refuses the next; its staging
    given back) on lavapipe with validation and GPU-assisted validation (no timeline there: the
    test's slices are waited for at their submission, a path `begin_slice` refuses outside tests;
    0 messages, 84 µs), then on the GPU on the frames' timeline under the hang watcher with the
    Khronos layer (0 messages, a 64 KiB fill 26 µs) and without.

- **DR-81 — Pictures are written by the image worker through the driver's host image copy, with
  none of its compression** (`gpu/device.rs`, `gpu/memory.rs`, `gpu/textures.rs`,
  `stage/images.rs`; main's round 11, items 3c and the pictures' private buffer objects; approved
  by main with the conditions below). A deviation from DR-3 where the device allows it.
  - **What was found** (the ignored `gpu::ledger::tests::pictures_by_creation`, 64 pictures of
    256 px with their mips each, on ANV): as the Stage made them (optimal tiling,
    `SAMPLED | TRANSFER_DST`, `R8G8B8A8_SRGB`) a picture has 64 KiB alignment, 394,752 bytes and a
    private 4 KiB buffer object of the driver's (`anv_image_init`): the driver's compression, CCS.
    Mutable formats (SRGB with UNORM or with R32_UINT views) and storage usage change none of it;
    with `INTEL_DEBUG=noccs` all three go (4 KiB alignment, 393,216 bytes, no private buffer).
    `VK_EXT_image_compression_control` is not exposed; `VK_EXT_host_image_copy` is, and a
    host-transfer image carries no CCS.
  - **What CCS costs** (`measure.sh ccs`, 26 November 21:16–21:20 under the lock, quiet;
    `INTEL_DEBUG=noccs` process-wide against the default, no slab both; `measure/ccs78-1126/`): with
    200 pictures, the Stage's GPU memory 103.5 → 87.5 MiB, submit 0.250 → 0.108 ms (the private
    buffers gone from every execbuffer's list), compose CPU p50 0.361 → 0.197 ms, GPU p50 1.706 →
    1.561 ms; H1 (no pictures) unchanged, so the target's own CCS does not matter here.
  - **Now.** Where the device writes images from the host (`DeviceInfo::host_image_copy`: the
    extension and its feature, host transfers of the pictures' format in optimal tiling, and the
    layout they are sampled in among the copy destinations), the device enables it, and the image
    worker makes each picture with `SAMPLED | HOST_TRANSFER` in host-visible memory, builds its
    levels into a scratch buffer, moves it to `SHADER_READ_ONLY_OPTIMAL` and writes every level
    (`vkTransitionImageLayoutEXT`, `vkCopyMemoryToImageEXT`), and sends it whole
    (`Prepared::Written`). The Stage places it and the next frame shows it (`PendState::Written`:
    no band, no copy command, no barrier, no upload buffer; that frame's submission makes the host
    writes visible). A fresh image every time: nothing the GPU may read is ever written (a
    replacement is a new picture; the old one goes after its last frame, as before).
  - **The copy path stays** wherever host image copy is missing, the image refuses it or no
    host-visible memory of its type exists (discrete GPUs, other drivers): DR-1–DR-4 unchanged.
    `LINCE_STAGE_HOST_COPY=off` forces it (before-and-after runs, tests of both paths).
  - **Measured** (`measure.sh pictures81`, 26 November 21:38–21:47 under the lock, quiet; the new
    binary `bins/stage-proof-dr81pre` (a clean snapshot of 851069f9 with this change) host-written
    and with the switch off, against DR-79's (`stage-proof-dr78` given no slab); one output at
    60 Hz; three runs each, median [range]; `measure/pic81-1126/`):

    | | DR-79 | copy path (switch off) | host-written |
    | --- | --- | --- | --- |
    | 200 × 256 px: the Stage's GPU memory MiB | 103.5 | 103.5 | **93.5** |
    | 200 × 256 px: a picture's request to the frame showing it, mean / max ms | — | 92 / 155 | **15 / 34** |
    | 200 × 256 px: the worker's CPU a picture, ms | — | 0.369 | 0.413 |
    | 200 × 256 px: compose CPU p50 / p99, submit ms | 0.307 / 0.672, 0.225 | 0.335 / 0.675, 0.238 | **0.201 / 0.504, 0.115** |
    | 200 × 256 px: GPU p50 / p95 ms; on time | 1.630 / 4.77; 99.3 % | 1.614 / 4.77; 99.7 % | **1.565 / 4.49**; 99.3 % |
    | 24 × 1024 px: the Stage's GPU memory MiB | 168.1 | 168.1 | 170.5 |
    | 24 × 1024 px: request to showing, mean / max ms | — | 197 / 348 | **15.5 / 33** |
    | 24 × 1024 px: the worker's CPU a picture, ms | — | 3.69 | 5.97 |
    | 24 × 1024 px: compose CPU p50, submit ms; on time | 0.220, 0.142; 99.3 % | 0.223, 0.139; 99.3 % | **0.208, 0.122**; 99.5 % |

    Memory, by owner: a host-written 256 px picture takes 416 KiB against CCS's 385.5, but without
    the 64 KiB alignment the image blocks' free space falls from 17.8 to 5.0 MiB and the upload
    blocks' 2 MiB go, so 200 pictures take 10 MiB less; a 1024 px one takes 6.13 MiB against 6.02
    (+2.4 MiB for 24). The worker's tiling costs 0.04 ms more a 256 px picture and 2.3 ms more a
    1024 px one (5.3 MiB at about 2.3 GB/s), off the Stage thread; it is never the bottleneck
    (every picture lands 6–13 times sooner). ANV maps the image's buffer object for each copy (one
    `MMAP_OFFSET` a picture). The 200-picture scenario's `bring_up_ms` read 0.27 s longer
    host-written; traced (`LINCE_PROOF_TRACE_BRING_UP=1`), it is the proof's `settle`, which wants
    0.4 s windows without a frame: host-written, everything is shown and the outputs idle at about
    120 ms, and a timer frame some 30 ms later starts one more window. The proof now reports the
    first look complete — every summary arrived, the outputs idle for the first time, no picture
    still landing — as `bring_up_shown_ms` (`measure.sh shown81`, 26 November 22:17–22:20 under the
    lock, three runs each, median [range]): 200 × 256 px, copy path 252 ms [234–257] against
    **108** [91–109] host-written; 24 × 1024 px, 591 [588–592] against **255** [241–257]. The first
    look comes 2.3 times sooner; nothing to give priority to.
  - Tests: `images_gpu` (pixels at 1:1, a picture four times denser drawn from its third level in
    linear light, dropping) on lavapipe with validation and GPU-assisted validation through both
    paths (host-written: no upload buffer made; the switch off: one), then on the GPU under the
    hang watcher through both and with the Khronos layer (only naga's 10684); `images_null`; the
    ignored `pictures_by_creation`.

- **DR-82 — The World's and the captures' pipelines are made on first use** (`gpu/pipelines.rs`,
  `gpu/shaders.rs`, `stage/gfx.rs`, `stage/compose.rs`, `stage/capture.rs`; main's round 11, 3b;
  DR-24 made them all in its late step, even in a 2D session).
  - **Now.** The late step at start makes only DR-30's edge and rect pipelines for the host's
    formats (2D needs them). The world passes with the spatial ubershader and the blit for the host's
    formats are a step of their own, started when a spatial view, a flat splat layer or a World's
    GPU state first appears (`want_world`, asked in compose before the spatial output's deferral);
    every pipeline of the capture formats that are not the host's is another, started at the first
    capture request (`want_capture`). One step at a time, on a `prep-late` thread, through the
    shared persisted cache (saved after each); `poll_late` takes over what a step made (filling the
    slots the set does not have yet) and starts the next one asked for. A spatial output waits for
    the World's step (`world_pipelines_made`, with the 3D workstream's memory wait); a capture into
    a format not made yet fails its frame and is retried, as before. `wait_late` makes every step
    (tests and components).
  - **Measured** (`measure.sh "memory startup"`, 26 November 22:45–22:51 under the lock, quiet;
    `bins/stage-proof-dr82pre` (a clean snapshot of a1994a36 with this change) against
    `stage-proof-dr81b`; three runs each; `measure/pipes82-1126/`): the driver's own GPU memory
    −2.2 MiB in every 2D session (H1 20.2 → 18.0, the pictures 20.3 → 18.2, a program window 18.2 →
    16.0, H1 nested 51.3 → 49.1), resident memory −2 to −3 MiB (H1 65.3 → 62.2: the late shaders'
    and pipelines' heap); the late step's time at start 35.4 → 20.0 ms of a prep thread (warm
    caches); the first frame unchanged within noise.
  - Tests: `spatial_gpu`, `world_gpu`, `capture_gpu`, `marks_gpu`, `text_paths` on lavapipe with
    validation and GPU-assisted validation (only naga's 10684), then on the GPU under the hang
    watcher; the null suites.

- **DR-83 — The proof's stand-in Content looks again within 1 ms while a transaction waits for room**
  (`standin/content.rs`; main's round 11: the stall of 192 of 360 summaries, a1994a36's hand-off
  note; the Content agent's C-118 found the same pattern in Content).
  - **What was wrong.** The stand-in parked (`std::thread::park`) whenever no event and no deferred
    work waited, also while its transaction ring to the Stage held a spill (the ring was full); the
    spill is retried only at its next turn, and the Stage drains the ring without waking it, so its
    remaining summaries waited for an unrelated wake that never came.
  - **Now.** It parks with a 1 ms timeout while `txn_tx` holds a spill. The Stage's side already
    did the same: `input_deadline` bounds its wait at 1 ms while its rings to Content or Dynamics
    hold one (shell's code); the new `ui_spill_null` shows it — 6,000 configures with Content
    reading none, the Stage idle for a second, then all of them within a second.
  - Tests: `ui_spill_null`; the null suites.

- **DR-84 — Opaque buffers with alpha go on overlay planes, and the composed frame ignores their
  alpha as the plane does** (DR-42's open item; host-drm's H-25 of 27 November: an opaque
  candidate is shown with the plane's `pixel blend mode` None, on a plane that has it).
  - **Candidates** (`Surfaces::overlay_buffer`): a Video or Game window whose buffer is opaque by
    its format (XRGB, XBGR) or by its opaque region over all of the surface as its window shows it
    (ARGB, ABGR: EGL programs with an alpha config, Vulkan swapchains that keep alpha), in a format
    the Stage samples (a host may give a plane back at any frame), always offered as
    `opaque: true`. The host decides: host-drm puts such a buffer only on a plane that can ignore
    its alpha, else it stays composed. A translucent buffer is still not offered: a plane would
    blend it over the composed frame correctly, but no video or game needs it. Direct scan-out
    took such buffers already (DR-31's `direct_buffer`); host-drm now sets blend mode None there.
  - **The composed frame shows them the same** (`surface_flags::OPAQUE` in the surface record): a
    surface whose opaque region covers it as its window shows it has the flag, and the fragment
    stage takes its alpha as 1, so it shows its colour as stored whatever its alpha holds — as the
    plane shows it. Before, the composed frame blended it by an alpha that may hold anything over
    what DR-40 no longer draws below an opaque window (the previous frame's pixels), and a window
    would change look as it left its overlay (a popup above it). Wayland allows it ("marking
    transparent content as opaque will result in repaint artifacts"); wlroots composes a fully
    opaque region without blending too. The flag is derived again where a region takes effect (a
    latch; a commit without a buffer) and when the window's tree changes the surface's size
    (`refresh_surface_flags`, O(the window's surfaces)); a change rewrites the record and redraws
    the surface. XRGB views already read alpha as one (their swizzle); the flag changes nothing
    there.
  - **What the owner's real Park session shows**: only a window whose program
    says it shows a video or a game (`wp_content_type_v1`) is an overlay candidate; such a window
    in an ARGB buffer with an opaque region now rides an overlay plane (`with overlays` above 0 in
    the host's `output` lines, the Stage's `overlay_frames` rising with the program's frames, the
    plane's commits with blend mode None), where before it was composed. vkcube sets no content
    type: windowed it stays composed by DR-42's rule; full screen it is scanned out directly.
  - Tests: `planes_null` (an ARGB video window with a covering region offered as opaque in its own
    format, on the overlay, its next frames alone; composed with no region, with a region one row
    short, and on planes that cannot ignore alpha; the flag following the region, the commit
    without a buffer and the window's size), `fast_gpu`'s
    `an_opaque_windows_colour_shows_whatever_its_alpha_holds_and_blends_by_it_otherwise` (alpha 0
    blended, then shown as stored under a covering region, then blended again; lavapipe with
    validation and GPU-assisted validation, then the GPU under the hang watcher); `capture_gpu`,
    `images_gpu`, `partial_redraw`, `scanout_gpu` on both; host-drm's H-25 mocks for the host side.

- **DR-85 — Seeded collider arcs follow their owner; the H2 proof seeds its models'** (the Dynamics
  agent's report, main's round 12, item 6).
  - **What was wrong.** `StaticSet::seed_mesh` and `seed_heights` kept the first arcs seeded for a
    mesh for good (`or_insert`): once the World's owner moves a mesh to another physics level (since
    f8f3570d the level follows its instances' largest scale), Dynamics kept the old shapes. And the
    H2 proof installs its World without records, so nothing seeded it: the statics sync built every
    model mesh on the Stage thread from its finest level (the statue's is about 298,000
    triangles), and Dynamics got those.
  - **Now.** A seed with other arcs replaces them, and the next sync sends the shapes that use them
    again; the same arcs, or equal ones in a new allocation (a worker that builds them again), keep
    what was sent (`same_arcs`: the pointer, else element by element, O(length) once per seed). The
    H2 proof (`proof::h2::build`) makes each model mesh's arcs at the level its instance's scale
    asks for (`ModelMesh::collision_for`, as the rooms bench and the product's import workers do)
    and gives the workspace's static set to the World before its colliders, so the sync builds
    none.
  - Tests: `scene::statics::tests::a_mesh_seeded_again_with_other_arcs_sends_them_and_equal_arcs_send_nothing`,
    `spatial_null::the_h2_proof_sends_its_models_at_their_physics_level` (every model mesh at its
    physics level, the fixture having some coarser than their finest).

- **DR-86 — A window that draws at the display's rate rides an overlay plane, whatever it says it
  shows; empty subsurfaces do not count** (main's approval of 27 November: "more windows on overlay
  planes" is one of the owner's almost-free optimizations; DR-42 took only windows whose program
  says video or game, and Firefox's video and most games say nothing).
  - **The rule** (`Surfaces::overlay_buffer`, `animating`): besides Video and Game windows, a
    window comes onto a plane once it has latched 16 buffers within half a second (32 a second or
    more, kept up for a quarter of a second at 60 Hz: the surface's ring of its last 16 latch
    times), and stays while it latches something at least once a second. The gap between the two
    is the hysteresis: a window drawing slowly (20 a second) or in bursts (12 frames, 600 ms apart)
    never comes on, and one on a plane leaves for quiet at most once in a second. Leaving for
    geometry (something above it, translucent, moved off its view) is at once, as before, and
    coming back needs no new run of frames.
  - **Quiet** (`overlays_quiet`): a plane showing a picture that no longer changes costs display
    bandwidth the composed frame does not (the primary plane is scanned whole anyway), so a window
    on a plane only for its rate is looked at again by a wake of its output `QUIET_NS` after its
    last latch (asked when the plan takes it; a wake while it still draws asks for the next one,
    one a second at most). Quiet, it is damaged where the plane shows it: the next composed frame
    plans without it and draws it in the same commit that takes the plane off, so no frame shows
    the hole. After that the output rests: no wake, no plan, no frame (test).
  - **One surface showing something** (`Surfaces::single_shown`): a window whose subsurfaces hold
    no buffer (mpv keeps two empty ones beside its toplevel) is a candidate by its root, for overlay
    planes and direct scan-out alike; once a subsurface shows something it is composed again.
  - **Cost:** O(1) per latch (the ring) and per candidate (two comparisons); nothing at rest.
  - Tests (`planes_null`, virtual clock): a window with no content type on a plane after 16 frames
    at the display's rate (not after 10), its frames then alone; quiet, it leaves in the frame that
    redraws its rectangle, then nothing runs for 3 s, and it comes back when it draws again; slow
    and burst drawing never offered; turning translucent leaves the plane in the frame that redraws
    it; a window with two empty subsurfaces offered until one shows something.

- **DR-87 — The nested host pumps its window toolkit without a timeout, so winit starts no
  notifier thread on the parent connection** (main's one-off in shell's `host/nested.rs`; main's
  round 12, item 2: the Stage's wake-ups per program frame, lince-interface's gap against Niri).
  - **What woke.** winit 0.30's `pump_app_events(Some(timeout))` starts a thread of its own,
    "pump_events mon" (`wayland/event_loop/mod.rs`, `PumpEventNotifier`): after every pump it takes
    a read intention on the parent connection, polls its socket, reads without dispatching, pings
    winit's loop and waits on a condition variable for the next pump — about two wake-ups per
    parent event (lince-interface's round-8 records: 146 a second with mpv, 178 with Firefox; DR-59's
    count of the readers left it out). And while it holds its intention, the Stage's own read (DR-59)
    is not the last reader: libwayland's `read_events` makes it wait until the notifier reads too,
    a voluntary switch inside the Stage's turn, about one per program frame.
  - **Now.** Every pump passes no timeout, so winit never starts the notifier; the wait is the
    control flow's: `WaitUntil(now + 20 ms)` for the start-up pumps (the same waits as before), `Poll`
    after them (the same zero-wait `loop_dispatch` per pump as `Some(0)` gave). `resumed` sets no
    flow any more (with no timeout a `Wait` flow would block until an event). The Stage stays the
    connection's one reader and pumps the toolkit after each read, as DR-59 has it.
  - **Measured** (`measure.sh programs-interface`, 27 November 11:58–12:07 under the lock, quiet (only
    capped compiles), load 6.4–7.3, CPU mean 2.1 GHz, GPU busy 7 % at the start; lince-interface built as
    the Program's `build-measure.sh` does, `bins/lince-interface-r12a` (a clean snapshot of a235d138)
    against `-r12b` (the same with this change); one window of 1920 × 1052 in Niri at 60 Hz, the
    program inside playing the 1080p60 video for 20 s; 3 runs each, interleaved, median [range];
    `measure/next12-1127/`, `interface-wakes.py`):

    | | Firefox windowed, before → after | mpv, before → after |
    | --- | --- | --- |
    | lince-interface's wake-ups a second | 646.2 [644.3–646.4] → **407.7** [407.1–409.8] (−37 %) | 425.0 [422.8–426.7] → **246.6** [245.9–247.4] (−42 %) |
    | of them the Stage thread's | 414.4 [409.9–414.7] → **345.1** [344.6–347.3] | 256.6 [255.2–259.6] → **201.7** [200.6–202.6] |
    | the Stage's per program frame | 6.91 → **5.75** | 4.28 → **3.36** |
    | winit's "pump_events mon" | 169.3 → **0** | 122.0 → **0** |
    | lince-interface's CPU ms a second | 69.6 [66.6–69.9] → **62.7** [62.2–65.6] | 44.0 [41.6–44.4] → **40.1** [39.4–41.8] |
    | the Stage's turns woken per program buffer | 5.96 → 6.02 | 5.10 → 5.04 |

    The Stage's turns did not change: what went was the notifier's own wake-ups and the Stage's
    switches inside its turns (the wait in `read_events`), so its voluntary switches now equal its
    turns. What wakes the Stage per Firefox frame now: the latch's timer 1.0, the parent connection
    2.0 (the frame callback and the presentation feedback come in two reads), the frame's fence
    1.0, the program 2.0 (its buffer commit and its callback-only commit), the rings 0.06; mpv's one
    flush of its commits makes the program 1.0. Each is a frame's own event; on the KMS host the
    parent's two become one flip. Niri natively costs Firefox's frames 326 wake-ups a second
    (lince-interface HANDOFF, round 8): lince-interface inside is now 1.25 times that (it was 1.98 times). The
    proof's nested program with a callback-only commit (`pw-*`): the Stage's voluntary switches 3,472
    [3,395–3,500] → 2,832 [2,828–2,835] in 10 s, the notifier's 1,744 → none.
  - Tests: the nested host's unit tests, `host_null`, `input_null`, and every nested run above
    (the window opens, takes its size and its frames, and plays; closing still ends it through
    `CloseRequested`, which `PumpStatus` never carried).

- **DR-88 — Pictures' level of detail, completed: smaller versions after 5 s, JPEG through DCT
  scaling, and a face's projected scale at rest** (main's round 12, item 5, agreed with main;
  main's one-offs in Content's `image.rs`/`content.rs` and the 3D workstream's `spatial.rs`; `02d`
  "Images": the decoded resolution follows demand, a power of two, JPEG at 1/2, 1/4 or 1/8, zooming
  in upgrades it).
  - **What was there.** Content already decodes a version at the device px a node covers (its box ×
    `px_per_logical` × the Stage's `Demand.scale`), rounded up to a power of two and capped at the
    source and `MAX_IMAGE_SIDE`, sends a sharper one at once when it is shown larger, and gives the
    slot back when nothing shows it (the hand-off's "Content sends full resolution" was the proof's
    stand-in Content, and is gone). No protocol change was needed.
  - **What was missing, now built.** A version never got smaller: memory stayed at the largest
    size ever shown. Now a picture shown smaller than its version for `DOWN_AFTER_NS` (5 s) gets a
    smaller one in the same slot (its old version shown until it lands, as for a sharper one);
    never sooner, so pans and zooms that pass by decode nothing again. A JPEG was decoded whole and
    resampled: now one needed at half its size or less is decoded at 1/2, 1/4 or 1/8 by the
    decoder's DCT scaling (`jpeg-decoder`, already in the lock; EXIF orientation applied) and
    resampled from there; CMYK and 16-bit JPEGs, and versions above half the size, take the general
    decoder (faster in full). A face in a spatial view sent `scale: 1.0` always, so its pictures
    were decoded at their laid-out size however close or far the face was: now its demand carries
    the projected logical px per logical px of its content, quantised to eighth octaves (1/8 to
    8), sent at the camera's rest when it changed and never during a flight; level changes carry
    the last one sent. Eighth octaves, not powers of two: Content's drag threshold (`drag.rs`)
    converts distances with the same scale (within 4.5 %), while its decode rounds up to a power of
    two itself, so finer scales cost no extra decode.
  - **Larger pictures on the copy path:** not taken. With versions following the view, a large
    source costs its host-written version (DR-81) only while it is shown that large.
  - **Measured** (Content's `measure_picture_levels`, release, 27 November 12:16–12:20 under the
    lock, quiet after 84 s; sixteen large sources — twelve 4,000 × 3,000 JPEGs, four 2,000 × 1,500
    PNGs — as 200 × 150 cards; 3 runs, median [range]; `measure/lod88-1127/`): a JPEG's version for
    its card **88.9 ms** [86.1–89.8] by DCT scaling against 198.9 ms [187.9–201.3] decoded whole and
    resampled; the sixteen first versions 1,170 ms [1,170–1,198]; the Stage's picture memory 4.00 MiB
    shown small, **19.75 MiB** with one zoomed in 8 times (its 2,048 px version in 372 ms), **4.00
    MiB** again 5 s after it came back (before, 19.75 for good); 20 s of the cards panned and zoomed
    between 1 and 1.5: 16 versions, one sharper version each and nothing back.
  - Tests: Content's `a_picture_shown_smaller_gets_a_smaller_version_after_five_seconds_and_not_before`
    (a virtual clock), `a_jpeg_shown_small_is_decoded_at_a_dct_scale_into_the_same_version`,
    `a_press_on_an_item_shown_four_times_larger_drags_after_5_px_on_the_screen`, the whole Content
    suite; the Stage's `spatial_demand_null` (at rest near and far the demand's scale within 5 % of
    the exact projected scale, about 4 and 0.36; none new during a 2.8 s flight), the spatial and
    3D null suites.

- **The ring for a World made on a worker** (the 3D workstream's DW-26, 70ac0fdd):
  `gpu::staging::ring_buffer(gpu, bytes)` makes, on any thread, the buffer a ring pinned at `bytes`
  has (mapped, so pre-faulted there, DR-76); `FramePool::pin_staging_with(buffer, bindings)` swaps
  it in and pins the ring (DR-70), or drops it when the ring is already pinned or as large.
  `WORLD_STAGING_BYTES` is `pub(crate)`. The 3D workstream's memory worker makes the 16 MiB ring
  before a World's sets name it; compose's pin stays as the fallback. A World's sets that followed
  the ring (rewritten at its generation, as the scene set) would need no pin, and a 3D session
  would keep a 2 MiB ring: the 3D workstream's next step for resources, once a world frame's
  staging reservation follows what is pending instead of 4 MiB a view. Test: the ignored
  `gpu::staging::tests::a_ring_made_on_a_worker_is_pinned_in_its_place` on lavapipe with
  validation and GPU-assisted validation, then the GPU under the hang watcher.

- **DR-89 — One gate for GPU paths that never passed validation; `Kind::Gradient` is the first
  behind it** (28 November evening, the port's render lines; code only, never compiled or run).
  - **The gate.** The owner ordered code only — no compile, no run — while unvalidated GPU code
    can hang the machine. So every GPU path written in this round is off unless the process was
    started with `LINCE_UNVALIDATED_GPU=1`: `lince_wire::unvalidated` (`on()`, read once;
    `allows(path)`; `PATHS`, the list with what each runs on the GPU). It lives in `lince-wire`
    because both sides ask it: the Stage, which would run the code, and Content or a component, which
    would otherwise ask for something the Stage does not draw. With the gate off each feature
    shows what was drawn before. A path leaves the gate after lavapipe with validation and
    GPU-assisted validation, then the GPU under the hang watcher (HANDOFF, "Gated GPU paths").
  - **The gradient is spliced into `prim.wgsl` at translation time, not written in the file**
    (`gpu/gradient.rs`): with the gate off the source, the SPIR-V and the cache key are byte for
    byte what they were, which no `if` in the shader could promise. Each splice names a line by
    its exact text and count; one that no longer fits turns the gradient off whole (`spliced` is
    `None`), never half on. Rejected: a `const GRADIENT: bool` in the file (other source and
    other SPIR-V for every run, validated or not).
  - **What a gradient prim is:** the Rect's box, corners, clips and anti-aliasing; `colour` at the
    start, the style's `colour2` at the end, mixed premultiplied as encoded along `params.x`
    (radians, 0 = left to right), the ends on the box's extreme corners. No border.
  - **Content encodes a gradient as two prims** (`Paint::Gradient { from, to, angle }`): one end
    solid, the other over it fading to transparent, so the colours stay in the prims and the
    fade's style is one per radius and angle. A style per colour pair would grow the append-only
    style table with every step of a drag on the picker (CP4's tracks change with each colour).
    Exact when one end is opaque or fully transparent, which the picker's tracks always are.

- **DR-91 — The user's appearance values live on the Stage; the appearance fade is the
  placement's root opacity** (28 November evening; code only, never compiled or run).
  - `Stage::set_appearance(AppearanceSettings { shadow_radius, blur_radius, fade_ms, motion })`
    and `Stage::appearance()` (`stage/appearance.rs`): the Program gives the edit panel's three
    values (EM46) with reduced motion and the effects switch folded into `motion`
    (`crates/interface/src/appearance.rs`, one Content effect over the model's settings, through
    `Adder::desktop`). The shadow and blur passes are the compositor lines' work: they read the
    radii here; nothing reads them yet.
  - **The fade** (the old `shader_effects/compositor.rs`): a placement that appears goes from 0
    to 1 over `fade_ms`, one that takes the keyboard focus from 0.85 to 1. It writes the row's
    `Placements::opacity` and its root, nothing else: no prim is encoded again and Content is
    not involved. Rejected: fading in Content (every chunk of the item encoded again per step,
    and a program window has no chunks of Content's).
  - **Cost at rest:** no fade set, one branch a turn (`fades_due`, after `spins_due` in
    `on_mail`); a fade set and nothing fading, one comparison of the focus. While fading, one
    root write per placement at most every 8 ms, woken by `appearance.next` among the input
    tick's deadlines (the turning nodes' way, DS-94). At most 256 placements fade at once; one
    beyond them is opaque at once.
  - **Gated** (`appearance-fade`): every root's opacity has always been 1, so a translucent
    root — on a program window above all, which may ride a plane — is a path no run has drawn.
    With the gate off the values are kept and no opacity is written.
  - Hooks in files that are not render's, one line each: `row_appeared(row)` in
    `add_item_quiet` and `any |= self.fades_due()` in `on_mail` (`stage/mod.rs`, with the field
    and its `mod` line); `self.appearance.next` in `input_deadline`'s list (`stage/input.rs`).
    In render's `stage/windows.rs`: `row_appeared(row)` in `map_window`. Cards placed by an
    owner (`stage/cards.rs`) do not fade.
  - (DR-90 was named in the overlay streams' first code comments, by the render agent of the
    relation and Inspection lines in the same hours; its decisions are DR-100 to DR-102.)

- **DR-92 — An item's content is drawn over its effect when all its chunks say so; Content
  encodes it for that** (28 November evening; the old `shader_effects/text_protection.rs`, `02c`
  §7.2 "Legibility over effects"; code only, never compiled or run).
  - **Before:** a row with an effect drew the effect's Surface prim and nothing of its item
    (`DrawList::build`'s `stage_row` branch went on to the next row), so a card with a surface
    effect lost its text altogether.
  - **Now, behind the gate (`over-effect`):** after the effect's prim the list draws the item's
    Live chunks, when the item is drawn at Live and every chunk carries
    `chunk_flags::OVER_EFFECT`. The flag is Content's word that the item was encoded for it
    (`lince_content::over_effect`): its root box paints no fill, each text node has a scrim under
    its glyphs (the theme's surface colour at 60 %, a `Rect` prim, rounded), every chunk flagged.
    Unflagged content — the gate closed, another view's turn, content not yet encoded again — is
    as before: the effect alone.
  - **Who says an item is over its effect:** the Program, on the Content thread
    (`crates/interface/src/effect_text.rs`): an item showing a surface effect of a Record one of whose
    programs passed the Stage's check (`EffectChecked` with no findings), sticky while it shows
    that effect. A program that never passes never draws, so its item keeps its backdrop. Mesh
    effects are left out (on a material nothing is drawn on the item).
  - **The list is rebuilt when a chunk's `OVER_EFFECT` flag changes** (`apply_chunk_patch`,
    `ChunkPatch::Replace`): the row's commands change in number, not one command in place.
  - **Found on the way, fixed without the gate:** the `stage_row` branch left the item's span of
    the view in place, so a chunk replaced later patched whatever command now sat at that index —
    another row's. The branch clears the span (CPU only; a replacement then patches nothing).
  - Rejected: the wire's `Scrim` kind for the scrim (no run has drawn it; a `Rect` is the same
    picture); the Stage skipping an item's backdrop by a per-prim flag in the shader (a change of
    the ubershader for every frame of every run).
  - **Known gap:** between the check passing and the effect's first image (one slice) the item
    is drawn without its backdrop; on a device where slices never run (no frames' timeline) it
    stays so.

- **DR-93 — The volume mode, first form: the engine's march around the user's function, drawn
  into the item's effect image** (28 November evening; the old `shader_effects/mesh.rs`; code
  only, never compiled or run).
  - **What is built:** `lince_world::effect::volume::program(source, steps)` — the user's
    `shade(p: vec3<f32>, t: f32) -> vec4<f32>` (colour; density per unit of length, 0–64) checked
    as any effect, then the engine's entry points: the flat tile's triangle and 16 bytes of
    immediates, and a fragment entry that cuts a ray from a fixed, slightly turned camera to the
    unit cube (−0.5…0.5) and samples it at 16, 32 or 64 points front to back, each sample
    covering `1 − exp(−density × step)`. `Stage::show_volume_effect(view, item, source, steps,
    cadence, report)` (`stage/spatial/volume.rs`) shows it through the flat effect's whole path.
  - **Why the flat effect's path:** a volume's tile program has the flat one's interface (same
    entry names, same immediates, no set, no blending), so the pipeline, the ring, the slices,
    the budget and the Surface prim need nothing new; `TileCost::per_px` already multiplies the
    bound by the mode's steps, and `effect::fits` refuses a program whose one tile cannot fit a
    slice. The march's own expressions (48 a step) are added to the program's bound.
  - **Not built (C8's full volume):** the march for a spatial view's camera into a ring the size
    of the volume's projected rectangle, with the depth attachment and the world layer's depth
    stopping each ray. This form is a picture of the cube, where a flat effect's picture is.
  - **Quality and density:** quality is the steps. Density is in the program: the Program
    multiplies the effect's density into the alpha a product volume program returns
    (`crates/interface/src/effects/volume.rs`), so no input reaches the Stage (it takes none yet).
  - **The mode reaches the worker through `Effects::next_mode`**, set around the show and taken
    by `program_for`: three exact edits in the 3D workstream's `effect.rs` (the field, the take,
    the worker's `super::volume::tile_program` in place of the World's `program`) instead of a
    mode parameter through `show_effect`, `set_effect_source` and their callers. A view's later
    shows keep the right mode because every show of a volume goes through `show_volume_effect`.
  - **The Program marks a volume's program text** with a last comment line carrying the steps
    (`effects::volume::marked`), and the Stage thread's extension shows a marked text as a
    volume: `effects::Change` and its matching are being reshaped by another agent in the same
    hours, and a comment after the last line changes no line number and nothing the check reads.
  - **Mesh mode and presets** needed nothing of the Stage: a mesh effect is the albedo mode or,
    with no material, the flat one (the Program's P-85); presets are program texts the Shader
    Castle writes. Mesh shapes as preview geometry (sphere, plane, cuboid), generated triangles
    and vertex deformation are not built: C8's deform job.
  - **Gated** (`volume-effect`): `show_volume_effect` shows nothing and the worker refuses a
    volume as ever ("Volume effects are not available yet.") unless the gate is open.

- **DR-94 — An effect inside an item: an effect view that feeds an image slot of Content's**
  (28 November evening; the old `description/shader*`, the `wgsl` fence's live preview; code
  only, never compiled or run).
  - **The shape of it is the media stream's** (`stage::media`): Content makes a node with an
    image slot of its own and one `Image` prim that names it, in a chunk of its own
    (`World::effect_preview`, a media node whose pictures come from an effect), and asks with
    `ShellRequest::EffectPreview { slot, item, source, steps, size, frozen, report }`; the Stage
    keeps the slot's surface record on the effect ring's front image and damages the chunks
    that name the slot at each swap (`damage_image_slot`); `DropImage` ends it
    (`hide_embedded_effect`, beside `detach_stream` in `drop_image`). So a preview scrolls,
    clips and stacks with the text around it. Rejected: a Stage prim over a rectangle of the
    item (it would not follow the description's scroller or its clip).
  - **On the Stage it is an `EffectView` with `embed: Some(box)`** and `slot` preset to
    Content's slot (`stage/spatial/effect/embedded.rs`, a child module of the effect module so it
    reaches its private parts): the image is sized from the box, not the item
    (`effects_frame`), `place_effect` writes the slot and makes no prim, and the three lookups
    by (view, item) and `effect_prims` leave embedded views out — ten exact edits in the 3D
    workstream's `effect.rs`. Its check, ring, slices, budget, resolution and rate steps and
    `Cadence::Frozen` are the effect path's, unchanged: that is the old files' extent,
    scheduling under pressure and snapshot. A volume preview is DR-93's march (`steps`).
  - **Content's slot is never the Stage's to free:** `hide_embedded_effect` clears the view's
    `slot` before `remove_effect_view` (which would retire it into the Stage's own slots); the
    slot goes back to Content by `drop_image`'s `FreeMsg::Surface`.
  - **Limits:** a box side within 1–4096 logical px; at most 64 embedded previews; a request
    for a slot outside Content's range, without the gate, or for a volume where volumes do not
    run is counted in `requests_ignored`.
  - **One view:** a preview follows the first view that showed its item's workspace when it was
    asked for; another output showing the item shows the same images. A preview asked for
    while no view shows its workspace follows view 0 and draws once that view shows it.
  - **Not built:** a mesh preview (generated geometry, instances, lighting:
    `description/shader/spatial/{geometry,instances,lighting}.rs`), and "Rotate 3D preview".
  - **Above the Stage:** the Program's adapter turns a fence's text into the Stage's program
    (`crates/interface/src/effect_preview.rs`: surface, volume, or no preview for a mesh text; effects
    switched off: none; reduced motion: frozen); Records builds the block
    (`crates/records/src/shader_block.rs`: "Shader preview", 280 px, "Compiling WGSL…",
    then the check's findings by line).
  - **Gated** (`embedded-effect`): without the gate Content builds no preview node and a fence
    shows its source, as before.

- **DR-100 — The canvas pattern's strength is a workspace's own number, multiplied into the
  grid's fade** (28 November; render's second agent of the port, whose decisions start at 100
  so they never meet the first agent's; code only, never compiled or run).
  `shell::Background::strength` (0 to 1, default 1) multiplies `GridParams::strength` in
  `compose.rs`, which the grid shader already took for its fade with zoom; `Stage::set_background`
  takes a finite value, clamped. The Program keeps it as `Canvas::pattern` (0 to 100 %, the old
  `CanvasPattern` token; the scene's setting `canvas.grid-pattern`). Data through the existing
  shader: no new GPU path, no gate.

- **DR-101 — The overlay: shapes an item has the Stage draw around a workspace's items, placed
  every frame from the placement table** (28 November; code only, never compiled or run; the old
  Relation Castle's arrow labels and Inspection's marks, `inspection/drawing.rs` and
  `preparation.rs`).
  - **Why the Stage.** Content knows no positions (cards under Dynamics move without it), and an
    `Edge` prim carries no text. So Content sends what to draw and which items it hangs on
    (`ShellRequest::SetOverlay { owner, workspace, shapes }`, `lince_wire::OverlayShape`:
    `EdgeLabel`, `Outline`, `Outlines`, `Line`, `Label`; `World::set_overlay`), one owner's
    shapes replaced whole, and the Stage resolves them (`scene::overlay::resolve`, O(shapes))
    for every view it composes, before the frame is judged quiet, so their damage is this
    frame's.
  - **Existing prims only.** Lines are `Line` prims of style 0 (the shader's floor of one device
    px), on one root per workspace placed at their first point; a label's glyphs are `Glyph`
    prims with the Stage's `SCREEN_SIZED` flag on a root of its own at the label's point, as a
    stand-in summary's are (DR-63), shaped through the titles' queue (`Titles::want`, `shaped`)
    in the Stage's own glyph slots. Two more streams per workspace (`Workspace::overlay`):
    `under` after the edge stream (arrow labels lie on the arrows, under the items), `over`
    after the marks; each one `DrawCmd::quads` command of the general pipeline with
    `OWNER_MANY`, as a packed-summary run is, so a damage-filtered frame keeps it whole.
  - **What moving costs.** A label whose point moved: its root written again and its old and
    new boxes damaged (`overlay_move_labels`); no prim is touched, so a relation view settling
    under Dynamics re-encodes nothing. Lines whose geometry changed, or a text that changed:
    both streams are encoded again and the workspace's outputs are damaged whole — Inspection's
    marks are few and change when the user acts. The pass is one branch per view while the
    overlay holds nothing.
  - **Roots.** `OVERLAY_ROOT_BASE` = the live rectangles' base + 256 (past every workspace's),
    1,024 slots shared by all workspaces through a free list (`RootPool`, kept in `Titles`);
    at most 512 labels a workspace, 2,048 line segments, 4,096 prims a stream (one arena range,
    inside a block), 96 glyphs a label; a label with no root left is not drawn. A root is not
    marked for captures: a label shows content.
  - **Text.** The labels' glyphs are ensured at each showing view's label context once after an
    encode (`overlay_ensure_text`), in the name of a placement a label hangs on; when rasters
    land for that placement the workspace's outputs are damaged whole (`text_landed`, called in
    `record` and `record_null` where the rows themselves are damaged), since a label lies
    anywhere, not in that row's box. A text not shaped yet is asked for and its label left out;
    the answer (`titles_shaped` → `overlay_texts_shaped`) encodes the workspace again.
  - **Gated** (`unvalidated::path::OVERLAY`), although every prim kind is one the shader draws
    today: the roots past the placement rows grow the roots table by up to 1,024 slots, a
    root-direct `Line` and a screen-sized glyph on a root with no placement have never been
    drawn, and nothing of this was compiled. With the gate closed `set_overlay_of` keeps
    nothing: no prim, root or glyph of the overlay reaches the GPU.
  - **Gaps:** a set of the labels' context evicted from the atlas is not ensured again until
    the next encode (a stand-in has the same gap between list rebuilds); a label on a rotated
    camera is damaged by its unrotated box; in a spatial view the roots lie on the ground plane
    and nothing damages by them (a spatial view redraws whole); labels are not culled to the
    view (a stream is one command).

- **DR-102 — An Area's depth in a 3D view is the edges of a box, drawn by the overlay on three
  roots derived from the placement's own** (28 November; code only, never compiled or run; the
  old `topology/areas.rs`, whose volume was a translucent mesh).
  - `OverlayShape::Volume { item, depth, colour }`: for a workspace shown in 3D
    (`Workspace::spatial`), eight `Line` prims of style 0 in the `over` stream — the bottom's
    outline and the four upright edges. A line lies in its root's plane, so a volume has three
    roots (`scene::overlay::volume_roots`): the bottom's plane (the face's axes, `depth` below
    it along its normal `m2`), and the planes of the two box faces through the top and the
    bottom edge of the item's face (x along the face, y = −normal). They carry the placement's
    `HIDDEN` flag, `ROTATED`, and its scale; not its clip, glide or capture flags.
  - **When the placement moves** its root changes; the pass compares it with the root the
    three were written from and writes them again (`overlay_move_volumes`), damaging the
    workspace's outputs whole (a 3D view redraws whole when anything in it moves). A resize or a
    new depth encodes the streams again.
  - **Why lines and not the old fill:** a translucent volume is a blended mesh in the world
    pass (new pipeline state in the 3D workstream's code); edges are prims the spatial pipeline
    draws today. In a flat view nothing is drawn: the Area's face is Content's.
  - At most 64 volumes a workspace; a volume with no three roots left is not drawn. Gated with
    the overlay (`unvalidated::path::OVERLAY`): root-direct lines on rotated roots of the
    Stage's own have never been drawn by the spatial pipeline.
  - The Program sends it from the effect that sends the Area's `AreaDef`
    (`crates/interface/src/areas.rs`), for a drawn Area that is on.

- **DR-103 — The user's shadow radius is a `Shadow` prim under every item and window, in a
  stream of the Stage's, drawn by one more command a row** (28 November; code only, never
  compiled or run; the old `topology/compositor.rs` shadows and `compositor/shadow_input.rs`).
  - **The prim exists.** The ubershader draws `Kind::Shadow` (a Gaussian shadow of a rounded
    box, only what lies outside the box) for Content's nodes; the Stage now encodes one per
    placement, root-direct on the row's root, in stacking order — stream index = stacking rank,
    as the proxy stream — so a shadow follows its row with nothing re-encoded and is hidden
    with it (`scene::overlay::encode_shadows`, `Workspace::overlay.shadows`). It is encoded
    again with the proxies (the stacking order or a size changed) and when the radius changes
    (`shadows_stale`, `encode_shadows`, called from `encode_streams`; `Stage::set_appearance`
    wakes the workspaces whose radius is another, `shadows_changed`).
  - **The radius** is the user's (`Stage::appearance().shadow_radius`, DR-91), rounded to a
    whole unit: 32 styles of the Stage's (ids 3 to 34, `SHADOW_STYLE_BASE + r`), each written
    when a stream is first encoded with it — sigma a third of the radius, an offset of a quarter
    of it downwards, black at about a third, corners of 4 units. World units: a shadow scales
    with the zoom as its item does.
  - **The draw list** pushes a row's shadow as one `quads` command of one instance before the
    row's own commands, bounded by its box grown by the shadow's reach (1.25 radii), with the
    row as its owner — so the damage filter, the cover of an opaque window and a row promoted
    to an overlay plane treat it with the row. Rows drawn as proxies have none (a far view's
    thousands of boxes stay one run). The governor's no-shadow tier switches every `Shadow`
    prim off in the shader, as before.
  - **Damage.** A row's damage is grown by the shadow's reach where the Stage damages a row's
    box: `damage_row`, `damage_row_in`, and the two sites of `sample_dynamics`
    (`shadow_pad_px`; 0 with no shadows, so nothing changes with the gate closed).
  - **Changed from the old interface.** A shadow is its row's rounded box, never the outline
    of a clipped item (`shadow_input.rs` kept a mesh of that outline; the Stage holds no
    outline, and a clip on a prim clips *to* a shape, where a shadow lies outside it): dropped.
    Nothing is refused per item (the old budget and "outline too complex" refusals had the
    outline meshes and their textures as their reason); what switches shadows off is the
    governor's tier, for the whole view.
  - **Cost with shadows on:** one draw command more for each row shown at Summary or Live and
    each window; the packed-summary fallback (`pack_summaries`) no longer joins neighbouring
    summaries, since a shadow lies between them. Not measured.
  - **Gated** (`unvalidated::path::SHADOW`): a root-direct `Shadow` prim has never been drawn,
    and lists gain commands. With the gate closed the radius wanted is 0: no stream, no
    command, no padding.
- **DR-104 — The mesh mode's geometry is made on the CPU: the user's vertex stages are
  evaluated by an interpreter, and the mesh is drawn by what already draws** (28 November
  night; the old `shader_effects/mesh.rs`, `description/shader/spatial.rs` and its `geometry`,
  `instances`, `lighting`; code only, never compiled or run).
  - **No new shader, pass, pipeline or compute job.** C8's deform job (a compute pass writing a
    private vertex buffer each frame) would be all of those. Instead
    `lince_world::effect::eval` walks naga's IR of a user's function on the CPU (numbers,
    vectors and structs of `f32`, `i32`, `u32`, `bool`; variables, branches, switches, loops,
    calls), each expression and statement spending fuel, so a text can never run longer than
    its fuel; matrices, arrays, resources, derivatives and `discard` stop a call with a
    finding. `lince_world::effect::mesh::build` runs the stages per vertex with it: the shape
    (sphere 32 × 20, plane, cuboid, as grids fine enough for a colour per vertex) or
    `generate_vertex` (3 to 4,096 vertices in threes, kept in the unit cube), then
    `deform_vertex` (moved by at most the displacement limit, 0 to 0.5; a result that is no
    number leaves the vertex), then the colour at each vertex (`shade_mesh`, or `shade` over
    the texture coordinates). Bounds: 16,384 steps a call, 12,000,000 a mesh, 4,096 vertices,
    12,288 indices. Rejected: the deform job (new GPU code, the owner's machine); evaluating
    the colour per pixel on the CPU (up to 4,096 operations × every pixel).
  - **A picture in an item** (`crates/interface/src/effects/mesh.rs`, `preview`): the mesh drawn on a
    worker into an image of at most 512 × 320 px (a depth buffer, each vertex's colour lit by
    its normal), shown by Content's image node as a dropped 3D model's picture is, with
    "Rotate 3D preview" (an eighth of a turn about the vertical axis). A `wgsl` fence whose
    text is a mesh program shows it: Content's `effect_preview::MeshPreview`, looked up by
    Records' `shader_block` when the Stage draws no effect for the text.
  - **The item's body in a 3D view** (`Stage::set_effect_mesh`, `WorldSync::set_slab_mesh`):
    the mesh, brought into the unit cube, takes the place of the box behind the item's face,
    so the card's box stretches it; the World's passes light it and let it cast and take
    shadows like any body (the old `instances` and `lighting`); it still collides as its box.
    The mesh enters the arena by `Meshes::add` and the one it replaces leaves by the frame
    serial, as a model's. The Program builds a body per item that shows a Record's mesh effect
    (`effects::mesh::Bodies`, at most 64, built again only when its plan changes) and hands it
    over with `Adder::bodies`; `adding::Ext::match_mesh_bodies` follows the item's workspace
    and placement. An effect whose colour is `shade(uv, …)` still goes onto the item's
    material by the albedo rule.
  - **One time.** The deformation and the colour at a point are evaluated when the mesh is
    built, at time 0: nothing runs per frame, and a deformation that reads the time is still.
    The numeric bindings do not reach the stages (zero). A point's place in the world is its
    place in the mesh.
  - **Gated** (`unvalidated::path::MESH_EFFECT`): with the gate closed no mesh is built, a
    mesh effect shows flat on its item or on its material and a mesh fence shows its source,
    as before.

- **DR-110 — A workspace hole is one more view of the output, listed below its canvas view**
  (28 November night, the third render agent of the port; numbered from 110 so it never meets
  the mesh agent's DR-104 onwards; code only, never compiled or run; the old `topology/holes.rs`
  and `holes/backgrounds.rs`).
  - **The request.** `ShellRequest::Hole { item, workspace, part }` (Content's
    `World::hole`): the part `part` of the element's box (fractions of it) shows canvas
    workspace `workspace` behind the element's own; `None` closes it. The Program names the
    workspace — the one before the Area's in the user's order, out of the trash
    (`crates/interface/src/workspace.rs` `before`) — and declares its items if they still waited for
    its first showing. `Content::Portal` of the saved scene stays unplaced: a hole is an Area's
    setting (`area.hole`), as in the old interface.
  - **The view** (`shell/holes.rs`). Kind `ViewKind::Hole`, kept just below the canvas view
    that shows the element (as a slide's strip is, DS-55), so the upper workspace's items and
    the Area's own outline and tint lie over it as they lie over the canvas. Its target is the
    open part of the element's box on the output, rounded inwards, cut by the canvas view's
    target and of that target's parity on each axis; its camera is the canvas view's moved by
    the difference of the two targets' centres over the px a unit, so a world point shows at the
    same pixel in both workspaces and a camera on whole px stays on whole px (exact text). It
    takes the canvas view's `last_scale_change_ns` and `last_move_ns`: one zoom, one text path.
  - **Followed twice.** Once a turn (`place_holes`, the input tick): put on its output, kept in
    its place in the list, taken off while nothing of it shows; views are kept for the next
    hole. Once a frame (`aim_hole`): compose takes the cameras of the output's other views
    first and the holes last (`holes_last`), so a hole is aimed from the camera its canvas has
    in that frame; one that shows nothing is left out of the frame.
  - **Drawing needs nothing new** — no gate. `record` draws a hole's view in its target with
    its grid (the lower workspace's background, the old `holes/backgrounds.rs`) and its list;
    the canvas view's grid is cut around the hole rectangles of the frame with the pieces that
    already cut it around opaque windows (the holes first, so one is never left in: two holes
    and the scissor make at most 16 pieces). A view with a grid in a part of the output is what
    a strip is.
  - **Never the canvas of its output.** `View::is_overlay` is now "not a canvas view" (true for
    a hole), and a hole view has `preview` set: every lookup of an output's canvas view and of
    the view that shows a workspace passes it by, with no edit at those sites. Three sites know
    it: `View::update` (a hole asks Content for its rows; a preview does not),
    `Stage::view_of_row` (a pointer on an item seen through a hole is mapped by the hole's
    view) and `hit_with`.
  - **The pointer.** The upper workspace first; where it has nothing at the point (the inside
    of an Area is canvas), the item a hole shows there, in normal mode only — edit mode edits
    the canvas above. The wheel goes through only to a region or a window that takes it, else
    it zooms the canvas. The hole's own background is the canvas above: a pan or a zoom begun
    there moves the main view.
  - **The views of an output.** `MAX_VIEWS_PER_OUTPUT` is 4 + `MAX_HOLES_PER_OUTPUT` (2); a
    frame draws the first `4 + holes shown on the output` of the list, so an output without
    holes draws exactly the views it drew, and a hole never pushes a screen layer out.
  - **Limits.** A rectangle: a view has no clip, so a Circle's hole is the square inscribed in
    its ellipse and a drawn outline's the largest rectangle of a 16 × 16 grid inside it
    (`lince-workspace` `hole_part`). One level: a hole in the lower workspace is not seen
    through the upper one (the old code nested them). Not shown for a rotated Area, a rotated
    canvas camera, a 3D view or a slide's strip. An output capture draws every view's whole
    grid, so a capture shows the upper workspace without the hole. A window seen through a hole
    is never promoted to an overlay plane (the bottom view is then no canvas). A touch on the
    body of an item seen through a hole does not pan.
  - **To check when it first runs:** a null-host test — two workspaces, an Area with
    `ShellRequest::Hole` on the upper one; `holes_probe` for the rectangle; the lower item's
    `Demand`; a press inside the hole reaching the lower item and one beside it the canvas;
    then a GPU test beside `tests/preview_gpu.rs` reading a pixel of the lower workspace's
    background inside the hole and of the upper one outside it.

- **DR-111 — Backdrop blur: the backdrop is drawn small before the output pass, not copied out
  of it. A design; nothing of it is built** (28 November night; the old
  `topology/compositor/blur.rs` and `blur/draw.rs`; the saved radius,
  `Stage::appearance().blur_radius`, is still read by nothing).
  - **Why not "cut the output pass and copy the target".** The nested host's swapchain images
    are made with `COLOR_ATTACHMENT` usage only (`gpu/swapchain.rs`; the KMS scan-out buffers
    also have `TRANSFER_SRC`, `gpu/scanout.rs`): a copy or a blit out of the target is invalid
    there, and another usage flag changes how every swapchain is made. A copy would also need
    `vkCmdBlitImage` (used nowhere yet), the pass begun a second time with `LOAD` whatever the
    target's age, and — outside the damage scissors — a target that holds finished pixels of an
    older frame, items above the cut included, so only the damaged part could ever be copied.
  - **What is drawn instead.** One image per output, in the target's format (its pipelines
    exist: `PipelineSet::for_format`), `COLOR_ATTACHMENT | SAMPLED`, at a quarter, an eighth or
    a sixteenth of the output by the radius in device px (up to 6, up to 12, above; sizes by
    checked division, at least 1 px, never above the output's), placed in the scene's texture
    array with `TextureSet::place_external`, kept across frames, made again when the output's
    size or the step changes and retired past the frames that sample it (as `Captures::retire`),
    counted in the memory ledger. A **backdrop pass** before the output pass
    (`FrameEncoder::begin_backdrop` / `end_backdrop`, modelled on `begin_capture` /
    `end_capture`: cleared on a whole redraw, loaded on a damage-filtered frame, left
    shader-readable) draws the output's canvas views and workspace holes — never a screen layer
    — under each damage scissor scaled down and grown by one px: `set_view` with the view's
    staged uniform and its target scaled, the grid with its centre, spacing and thickness
    scaled, the view's staged commands. Drawing small and reading back through the linear
    sampler is the blur (a tent of about the radius); a separable Gaussian over that image is
    the second form (one pipeline, two small passes) and changes nothing else.
  - **Where it shows.** `blit.wgsl` draws a texture of the array over a device rectangle with
    the linear sampler: under a scissor of a row's painted box, with the whole output as its
    rectangle, it is that row's blurred backdrop with no new shader (`FrameEncoder::blit`, the
    world layers' call). Recorded before the first command of each blurred row; the scissor and
    the pipeline are set back after.
  - **Which rows.** No item is marked translucent: `ItemContent::opaque` and a window's
    `occluder` say what is opaque, and their absence is not translucency (an Area has no opaque
    rectangle). First form: rows of a **screen layer** shown at Summary or Live whose placement
    opacity is below 1 or whose opaque rectangle does not cover their box — the panels, menus
    and bars over the canvas, which is what the old blur was seen behind. Nothing of a screen
    layer is in the backdrop, so one backdrop serves all of them; at most 32 a view. A
    translucent window on the canvas needs the cut inside a list (the backdrop pass drawing a
    view's commands up to that row only, `Segment`'s "backdrop" kind): the second step.
  - **A row's first command.** `DrawList::owner` is parallel to `cmds` for a whole list; in a
    damage-filtered list the `filter_culled` callback gives each kept command's owner, as
    `split[k]` is found today.
  - **Only when wanted:** the gate open (`unvalidated::path`, a new name `backdrop-blur`, with
    its line in `PATHS` and the count in that file's test), the radius above 0, and a blurred
    row visible in the frame; else no image exists and no pass is recorded. The governor:
    `FlatTier::reuse_blur` (tier 1 on, read by nothing today) keeps the last backdrop every
    other frame; from the no-shadow tier the blur is off.
  - **Cost with it on:** the canvas views' vertex work a second time in the frames that redraw
    them, and a sixteenth to a 256th of their fragments; one blit draw and two pipeline binds a
    blurred row.
  - **To validate when built:** lavapipe with validation and GPU-assisted validation — a
    translucent panel over two items, reading a pixel behind the panel (a mix of both items'
    colours), one beside it (sharp), then the same after a damage-filtered frame that moved one
    item; the image retired by a resize never sampled again.

- **DR-112 — Backdrop blur as built: one region for both passes, the backdrop's own age, and
  what DR-111 left open** (28 November night; code only, never compiled or run; the old
  `topology/compositor/blur.rs` and `blur/draw.rs`). **Gated**: `lince_wire::unvalidated`, path
  `backdrop-blur`. With the gate closed the radius reads as zero in `record`, no image is made,
  no pass recorded, no pipeline asked for, and a frame is drawn exactly as before.
  - **Where.** `gpu/backdrop.rs` (the image per output, its sizes, its age, its retirement; in
    `SceneBindings::backdrops`), `gpu/frame.rs` (`begin_backdrop`, `end_backdrop`,
    `set_view_scaled`), `stage/compose/backdrop.rs` (the rows, the pass, the blits, the
    follow-up), the hooks in `stage/compose.rs` `record`, one line in `stage/appearance.rs`.
  - **Which rows (DR-111's open half), first form.** Rows of a screen layer shown at Summary or
    Live, not rotated, and not opaque: a placement opacity below 1, a native item that names no
    opaque rectangle, a mapped window with no occluder. **Content names no opaque rectangle
    today** (`ItemUpdate::opaque` is never set), so every native row of a screen layer counts as
    not opaque: an opaque panel paints over its blit (one blit of its box wasted), and an item
    whose box is larger than what it paints shows the blurred canvas in the rest of its box.
    What closes it: Content saying what an item covers (the field exists on the wire), or a
    "has a backdrop" flag per item; a translucent window on the canvas still needs the cut inside
    a list (DR-111). A row with a lower screen-layer row or a preview under its box is left
    sharp, since the backdrop holds the canvas only and would hide what lies between. At most 32
    an output; the row's rectangle is its painted box, so a rounded panel shows the blur in its
    corners.
  - **One region for both passes.** A frame that draws the backdrop redraws, in the backdrop
    and in the target, the same region: the damage for the older of the two images (everything
    when either holds nothing), each rectangle grown outwards to whole texels of the backdrop
    and by one texel more. So the commands the damage filter kept, the program buffers taken
    for the frame (DR-39) and the windows left out for overlay planes are the same in both
    passes: the backdrop pass draws each canvas view's staged commands again and stages
    nothing. Whole texels: a texel is drawn whole or left as it was, by every command that
    touches it. One texel more: the linear sampler mixes a px with the next texel. The cost is
    a target region up to two texels wider (at most 31 px a side at the largest step).
  - **The backdrop's age.** `OutputDamage::frames()` counts the frames that became history; the
    image remembers the count of the frame whose pass drew into it, and its age is the
    difference, read as `TargetImage::age` is. A frame abandoned after its pass was recorded
    leaves the count where it was: age 0, drawn whole next time, from `UNDEFINED` — no commit
    or roll-back hook. A frame with no damage keeps the age without a pass.
  - **Scaled drawing needs no new shader.** `prim.wgsl` goes from device px to clip space by
    the view block's own size, so a smaller Vulkan viewport draws the same picture smaller;
    its flat fragment stage never reads the fragment position. `set_view_scaled` takes the
    view's target divided by the step as it is (not on whole texels), so the blit's mapping —
    px ÷ step — is exact. The grid's centre, spacing and thickness are scaled, its strength
    lowered to what a line thinner than a texel covers and faded out under two texels a cell.
    Text and thin strokes are minified without filtering: the backdrop is a point-sampled
    small picture under a tent one texel wide, not a Gaussian (DR-111's second form).
  - **The blit's pipeline** is made by the World's step (DR-82): a flat session has none. The
    blur asks for that step on first need; while it is being made the output is drawn whole
    each frame (never when the step is done without it), and the frame that finds it draws the
    blur everywhere at once.
  - **A row never half blurred.** The rows of the last frame are kept (row and rectangle); one
    whose blur begins, ends or moves has both rectangles damaged before the region is taken.
    A changed radius damages every output.
  - **The governor.** From the no-shadow tier: no blur. `reuse_blur` (tier 1 on): a backdrop
    drawn by the last frame is shown once more, and what that frame redrew is damaged again so
    the next frame shows it with a fresh one — the pass runs every other frame.
  - **The fast path** (DR-58) is not taken in a frame with a blurred row.
  - **Limits.** No blur in a frame with a 3D view (its faces read the fragment position), in a
    capture (captures draw every view sharp), over a rotated row, or under a row on the canvas.
    The backdrop's GPU time is counted with the frame's copies (`gpu_ns[0]`), before the output
    pass's timestamp. The image is counted under the ledger's `capture` owner.
  - **To validate, lavapipe with validation and GPU-assisted validation, in this order:** the
    unit tests of the two files (no device); a frame with one translucent panel over two items
    — the backdrop image is an element of the scene's texture array while its own pass draws
    with that set bound (nothing in the pass names its index: check no feedback-loop or layout
    report); `LOAD` on the second frame from `SHADER_READ_ONLY_OPTIMAL`; a pixel behind the
    panel (a mix), one beside it (sharp); a damage-filtered frame that moved one item; a resize
    (the old image retired, never sampled again); the radius set to 0 (the image gone once its
    last frame completed); an abandoned frame (the next draws the backdrop whole). Then the
    real GPU under the hang watcher.

- **DR-113 — An effect's numeric readings are immediates of its tile, passed to `shade` as
  arguments, and they travel in the program's text** (28 November; code and `cargo check`
  only, never run; the old `shader_effects/numeric.rs`: the eight resolved binding values and
  presence flags in the surface and volume programs). **Gated**: `lince_wire::unvalidated`,
  path `effect-inputs`. With the gate closed no text carries readings, no `shade` takes them,
  and every tile block is the 16 bytes it was.
  - **Why data and not constants.** The Program already writes the quantity and the item's
    size into a product program as constants, so a quantity that changes is a new program: a
    check, a translation and a pipeline on the worker. Eight readings that follow live Records
    would make that the common case. As immediates a changed reading costs one image.
  - **Why arguments.** The subset's `shade` takes no resources (a global that is not private
    fails the check), and the user's source is checked alone, before the engine's entry
    points exist, so it cannot name the engine's block. The readings are therefore four more
    parameters of `shade` — `numeric0`, `numeric1` (`vec4<f32>`), `present0`, `present1`
    (`vec4<u32>`) after the point and the time — and the engine's entry point passes its
    block's fields. `lince_world::effect::inputs::check` accepts either shape and says which;
    `check` and `program` accept only the plain one, as before. A private global the engine
    would assign was the other way: it needs a name agreed by convention inside the user's
    own source, and a function that reads a global is harder to read than one that takes
    arguments.
  - **The block** (`EffectInputsTileGpu`, 80 bytes): the plain tile's 16 (`image`, `t`,
    `pad`), then `numeric0` at 16, `numeric1` at 32, `present0` at 48, `present1` at 64 — the
    same offsets WGSL gives the struct, with a test of the Rust side's. The pipeline layout's
    one range is the block's size and `effect_tiles` pushes exactly that block for such a
    pipeline (`EffectPipeline::inputs` decides both, so they cannot differ); 80 bytes are
    within the 128 every Vulkan device gives, and the device's limit is checked all the same.
  - **The engine's part is derived, not written twice.** `inputs::with_inputs` takes the
    plain tile program's text (flat, or a volume's march) and changes two places, each
    required to be there exactly once: the block's last field and the one call of `shade`.
    The march, the camera and the clamps stay one text.
  - **How the readings reach the Stage.** As one comment line after the program's last line
    (`lince_wire::effect_inputs`: the eight values as their bits, the flags as one byte), as
    the volume's steps already travel. Every route an effect takes to the Stage hands over a
    text, and all of them meet in `Effects::program_for`, which takes the line off before it
    looks the program up by its text: two texts that differ only in their readings are one
    program, and the view's `inputs` change (`EffectView::take_inputs`: an image is owed).
    The other way — a parameter on `show_effect`, `show_effect_on_material`,
    `show_embedded_effect`, the wire's `EffectPreview`, Content's `Adapted` and the Program's
    `Change` — touches every one of them for the same eight numbers. A line a user wrote by
    hand in their own comment sets their own effect's readings and nothing else.
  - **An image reads one set of readings.** `Work::inputs` is taken when the image starts;
    readings that change while its tiles are drawn make the next image.
  - **Only an effect that has a reading takes the path.** The Program writes the six-parameter
    `shade` and the line only when a slot is present (`Inputs::readings`); an effect without
    bindings keeps its plain program and its 16-byte pipeline with the gate open too.
  - **To validate, lavapipe with validation and GPU-assisted validation:** the unit tests of
    `crates/wire/src/effect_inputs.rs` and `crates/world/src/effect/inputs.rs` first (no
    device: naga parses and validates the derived programs, flat and each volume step count);
    then a GPU test beside `an_effect_tile_writes_shade_premultiplied_and_keeps_the_rest`
    with `EffectPipeline::with_block(.., true)` and a `shade` that returns a value from each
    of the four vectors, read back; then `spatial_gpu` with a text carrying the line, changed
    between two images (one program, two pictures). Then the real GPU under the hang watcher.

- **DR-114 — An effect's picture for a projector: a view no frame shows, and a slice that
  copies its finished image out** (28 November; code and `cargo check` only, never run; the
  old `physical_workspace/output.rs`: `shader_effects::projection_image` and its
  `ProjectionDemand`). **Gated**: `lince_wire::unvalidated`, path `effect-readback`. With the
  gate closed no readback view exists and no line of the copy runs.
  - **Why bytes.** A projector window is drawn on the CPU (text, cards and pictures in the
    surface's own measured space, then warped through the calibration at the projector's
    resolution) and presented in a window of its own, off the canvas worker. The embedded
    path (DR-94) hands an effect's image to Content as a texture slot of the main window's
    scene, which that window cannot use. What it needs is what a mesh picture already gives
    it: owned pixels.
  - **Why a view of its own and not a copy of the item's image.** The item's ring is sized
    for the canvas (up to 2,048 px a side: a copy of 16 MiB, or a scaled blit into one more
    image) and is drawn only while the item's row is in view. A readback view is the
    embedded view's sibling: the same program (by its text, so no second check or pipeline),
    a ring of its own at the size its asker gives (16 to 256 px a side: a copy of at most
    256 KiB), in demand while it is asked for. That is the old `ProjectionDemand`: the
    projector shows the effect of a card that is off the screen.
  - **The copy is a slice of its own**, with no tile, so the tile slices and their 2 ms bound
    are untouched: the view's front image — finished, left shader-readable by the slice that
    drew its last tile, that slice completed since only one is in flight — becomes a transfer
    source, is copied whole into a host-readable buffer, and is shader-readable again when
    the slice ends, as every slice leaves an image (DW-31). It counts against the effects'
    budget and the room before every output's next frame as a tile of its pixels would. The
    buffer is made for the image's size on the effects worker (never on the Stage thread),
    and read (at most 256 KiB) once the slice's serial is reached.
  - **Paced by the asker.** `Stage::effect_readback(item)` returns the last pixels read and
    marks the view shown, which is what lets a program that reads its time draw its next
    image; with no poll there is no image and no copy. The physical workspace polls on its
    own tick (175 ms). Not polled for 3 s, a view is out of demand; for 10 s, it goes.
  - **Pixels name their program.** A readback keeps the report (the Program's effect and
    revision) given with the program being checked, moves it to the shown program when that
    lands, and stamps each finished image with it (none, when the image was drawn by a
    program replaced meanwhile). The asker shows only pixels whose report is the one it
    asked with: never an older revision's picture under a newer caption.
  - **Retirement.** A ring or a buffer replaced (a new size) or dropped (the view ended)
    goes past the Stage's current serial, which the copy slice in flight cannot exceed; a
    copy that completes for a view that is gone, or whose buffer was replaced, reads nothing.
  - **Limits.** At most 16 readbacks. The picture is the effect at its own small size with
    the item's size as the program's constant, not the item's pixels as shown. A readback
    ring takes two slots of the scene's texture array like any ring, though nothing samples
    it. No readback on a device without the frames' timeline (no slices there).
  - **To validate, lavapipe with validation and GPU-assisted validation:** the unit tests of
    `stage/spatial/effect/readback.rs` (no device); a null-host test that a readback view
    takes no row, slot or prim and expires; then on lavapipe a flat program's first image
    read back and compared with `shade` at its pixels' centres, a volume's, a program that
    reads its time polled three times (three images, three copies, rising serials), a size
    changed between two polls, and a readback ended while its copy is in flight. Check the
    layouts the copy leaves (`SHADER_READ_ONLY_OPTIMAL` after the slice) and that no report
    names the texture array. Then the real GPU under the hang watcher.

- **DR-115 — The canvas pattern of the old themes: crosses, steps and a thickness in logical px**
  (parity, 29 November; the old `canvas_background.rs` and `canvas_pattern.wesl` of `51684cbe`).
  The old grid drew, from every crossing, each line only `spacing × 0.5 × CanvasPattern/100` either
  way, with round ends: 100 the full lines (Lince Dark and Light), Comfy Pink's 25 and Moss's 40
  small crosses, 0 nothing. `Background::strength` (the pattern ÷ 100) was taken here as the
  grid's opacity, so those themes showed full lines at a quarter strength. Now `grid.wgsl` takes
  `GridParams::reach` (the former `pad`, same 64 bytes: each arm's length in cells, the pattern ÷
  200) and measures the distance to the nearest arm instead of the nearest line: past an arm's end
  the distance along the line counts too. At a reach of half a cell or more nothing is past an
  end and the coverage is exactly the one before, so the full-line themes draw what they drew;
  the cost is two `max`, two `length` and a `min` a pixel on the one full-view triangle, nothing
  on the CPU. A pattern of 0 sets `strength` 0 (the early return: no grid). Two more of the old
  look in `compose.rs`, CPU only, per view per frame: the step is the spacing doubled until a cell
  is at least 16 logical px on the screen (`grid_step`, the old `grid_axis`; phase from the step),
  so zooming out never packs the pattern into a haze (the 4 px fade stays for the backdrop's
  smaller texels); and the thickness is logical px at every zoom (the old `GridThickness`), not
  world units. The backdrop's `scaled_grid` keeps `reach` as it is: cells do not scale.
  The shader adds no branch, so every frame runs the whole of it at any pattern. Validated on
  lavapipe with validation and GPU-assisted validation: the backdrop unit tests and
  `capture_gpu`, `marks_gpu`, `overlay_gpu`, `preview_gpu`, `fast_gpu`, `partial_redraw` pass
  with no error but naga's 10684; the Program's themes case (`cases/parity/themes.case`, the four
  themes, crosses drawn in Comfy Pink and Moss) with the layer loaded on instance and device: no
  validation message at all. Then the same six suites on the real GPU under the hang watcher: all
  pass, no hang.

- **DR-116 — Clip chains: a clip is cut by the clips around it, walked in the vertex stage**
  (parity, 29 November; ends D-36's "no parent chain"; gate `clip-chain`). A prim names one clip,
  and the shader evaluated only that one and the placement's: a box that clips inside a scroll area
  (a field, the Organ Castle's Local settings page) drew past the area's viewport once scrolled half
  out of it. Content now fills `ClipGpu::parent` (`PropPatch::AddClip`'s `parent`): a clipping
  box's clip names the clip in force around the box (`node_clip`), a scroll viewport's the clip
  around the area (`publish_item`, after the chunks around it are encoded); a new parent is the
  same record sent again, so nothing is drawn again for it. The Stage only writes the field.
  **Why the GPU and not the CPU:** the viewport's rectangle against the field's moves with the
  scroll offset and with the Stage's spins and eases, each of which writes `InnerGpu` on its own;
  the vertex stage reads what the frame draws with, so nothing is recomputed on any frame, at rest
  or moving.
  **How:** with `CLIP_CHAIN`, a prim whose clip has a parent (`clip_chain`) takes the parent's
  rectangle cut by each clip further out (at most eight in all), each taken as its bounding box in
  the parent's node space — exact while those nodes are not turned against each other, as a card's
  are; a turned one cuts by its bounding box, never more than it should — the parent's corner
  radius kept while nothing cut it, an empty cut as a negative size. It goes to a third clip
  (`clip_pos_c`, `clip_c`: two more varyings, six components) evaluated in the fragment stage as the
  other two, with its own scale from derivatives in a spatial view. Cost: one clip and one inner
  record read per vertex of a prim whose clip has a parent, and four corners per further clip; one
  more `sd_rrect` per fragment (an early return for prims without a chain). The glyph cull before
  selection (D-17) still looks at the prim's own clip only. Hit testing is unchanged (a region and
  the regions around it, DS-26). Tests: Content's
  `a_clipping_box_scrolled_half_out_of_its_area_draws_nothing_past_it` (the stage double walks the
  chain too, `StageDouble::clip_shows`), and `gated_gpu`'s
  `a_clip_scrolled_half_out_of_its_viewport_draws_nothing_past_it`. Validation: "Gated GPU paths"
  in HANDOFF.

- **DR-117 — A mesh effect that moves is drawn again by the GPU, its time the only input that
  changes** (dynamics, 1 December; gate `mesh-motion`; ends DR-104's "the stages run once, at time
  0" for a moving mesh). The Showoff's WGSL Square built its mesh on the CPU about ten times a
  second (4 ms a picture in release: the stages interpreted per vertex, the triangles rasterised,
  the pixels uploaded), and in 3D its body was the mesh at time 0. Now the Program builds the mesh
  once and writes a *recipe* (`lince_world::effect::mesh::gpu::recipe`: the shape, the stages'
  texts, their inputs as constants, the target), which any thread makes into one WGSL program
  (`gpu::program`): the user's functions, then the engine's rules around them as `mesh::build`
  applies them (a generated vertex kept in the cube, a deformation within its limit, a result
  that is no number replaced, colours clamped), then its entry points. The time is its one
  immediate.
  **The picture** on a flat canvas is an embedded effect view (DR-94) whose text is a picture
  recipe: the effects worker makes it into a mesh pipeline (`EffectPipeline::mesh`: a vertex stage
  that makes each corner of the mesh's triangles from the vertex index, no vertex buffer; reversed
  Z, GREATER), its ring has a depth image, and its tiles are drawn by `mesh_tiles` (each tile
  cleared, then every triangle within its scissor). The camera, scale and colour encoding are the
  CPU picture's, so the image is the CPU picture drawn at the device's resolution. That camera is
  now the old preview's, on the CPU and the GPU alike (`effects::mesh::camera` in the Program;
  `description/shader/spatial.rs` at 51684cbe): a perspective of 45° vertical over the box's
  height, the eye at `normalize(1.4, 0.9, 1.7)` × 5 × the extent (0.5 + the deformation's limit)
  looking at the centre, a quarter turn about Y for "Rotate 3D preview", the picture the box's
  shape; it replaces the orthographic yaw and tilt that drew the mesh about 10 % too large. Its demand,
  cadence, budget and steps under pressure are the effect path's: at most once per frame of its
  output while its row is in view, nothing off screen, one image for a still mesh.
  **The body** in 3D carries its body recipe in its geometry (`Geometry::motion`); the Stage makes
  it into a compute pipeline on a worker of its own (`stage/spatial/motion.rs`), and each frame of
  a spatial view whose cull keeps the body's mesh redraws the layer: before the passes, the
  compute writes the mesh's vertices at the frame's time into a buffer of the body's own (one
  invocation a vertex; the arena's transform and encodings), and one copy brings them into the
  mesh's range of the arena (`gpu/world/motion.rs`); the view composes every vblank while it shows
  one (`Motions::animates`). The body's own buffer keeps its descriptor set unchanged whatever the
  arena does (it grows into a new buffer). Shadow maps are not made stale by the motion.
  **What the GPU may run:** what the effects' check allows (no loop, no entry point or resource,
  at most 64 functions, a bound per vertex: 3 × 4,096 expressions and the engine's 192); a picture
  spreads its vertices' work over a tile's least pixels for the tile planner (its bound per pixel,
  at most 4,096); a body at most 16 million expressions a draw. Anything else, and stages that do
  not make one module (two texts naming one thing), keep the CPU's picture and a still body.
  **Not the CPU's exactly:** a shape is not wound again after a deformation (the picture draws
  both sides with a depth test; a body keeps its first winding), and the GPU's `sin`, `pow` and
  rounding are its own (`a_bodys_vertices_are_the_cpus_at_each_time` holds a body within 2 × 10⁻³
  units, a normal within 10⁻², a colour within 3/255 of the CPU's, at three times).
  Tests: World's `effect::mesh::gpu` (the recipe read back, the Square's programs, what is
  refused); the Stage's `gpu::world::effect::mesh` and `gpu::world::motion` (GPU, ignored),
  `tests/mesh_motion_gpu.rs` (a picture in a slot that moves; a body drawn again only where it is
  seen). Validation and measurements: "Gated GPU paths" in HANDOFF.

## Design issues found

These are not decisions but things in the design that this build shows to be wrong, missing or
unbuildable as written. Each has an entry above that says what the code does instead.

1. **Arrow damage (D-28).** `04d` §5 says an item moved under partial damage costs "no arrow
   work". Encoding work, yes; but the arrow's pixels change, and nothing in the design damages
   them. An incidence index and O(arrows of the row) damage work are needed.
2. **Placement-level clip of the Summary chunk (D-14).** Moving the per-draw `world_clip` of
   the first design into the root (change 9) made it apply to every chunk of a placement in
   every view. A Summary label needs it; a Live chunk's shadow must not have it.
3. **Frame class at arm time (D-19).** For a continuous source the damage is not known when
   the clock is armed.
4. **One `exact_ctx` per view (D-09).** Labels need a second context.
5. **`Style` size (D-07).** The listed fields are 72 bytes, the stated size 64.
6. **Scissor and filter must share one region (D-27).**
7. **A nested host adds zero or one host period, and which one is not the Stage's choice.**
   Niri renders an output once per refresh, on the first cause after its vblank. A commit that
   arrives while Niri waits for a vblank is shown a period later than one that arrives while it
   is idle; both states are stable. Taking the "vblank" from the frame callback, as `02a`
   says, is therefore not the whole rule for a window host: the first frame after idle should
   be composed at once (D-48).
8. **The lead needs the time to the fence, not the frame's own GPU time (D-47).** The two
   differ whenever anything else uses the GPU, and a compositor's clients always do.
9. **The GPU's clock follows its duty.** One output paced at 60 Hz keeps the GPU busy for a
   sixth of the time, and at that duty the reference GPU runs at a fraction of its full clock:
   the same frame takes a multiple of its back-to-back time (figures in the measurements).
   Unit costs measured back to back therefore understate paced frames, and the estimates of
   `04d` have to be read against paced measurements.
10. **One multi-draw for a whole list meets a driver threshold (D-46).** Any list of 100
    commands or more is affected, not only Summary items.
11. **A damage history of four frames is too short for a window host (D-49).**

## Round 4: the 3D workstream (`world`, from 26 November): package F on the Stage

The 3D workstream owns `src/stage/spatial.rs`, `src/gpu/world.rs` and the world's shaders
(`crates/world/shaders`); its decisions are `DW-n`. The World crate's own are `W-n` in
`crates/world/DECISIONS.md`.

- **DW-1 — The splats' `over` pass: a worker for the cut and the sort, one order buffer per view
  and cloud, uploads inside the world's allowance** (C9.2–C9.4, `04d` §2.1).
  - **Worker.** One thread (`splats`) for every view; one job in flight per (view, cloud). A job
    carries the cloud (`Arc`), its pose, `CutParams` for the frame's tier and a snapshot of each
    chunk's GPU slot; its result wakes the Stage (`Spatial::has_mail`, `on_splat_results` in the
    turn's mail). A job starts when the World's `SortTrigger` says so (2°, 5 % of the cut's median
    depth), when the last cut asked for chunks that have since landed, or at rest when the last
    cut was made for a worse tier than the rest tier. A result is taken only if every chunk of its
    cut still has the slot it was sorted with; otherwise the trigger is invalidated and the next
    frame cuts again.
  - **Governor.** `predict(tier)` adds U11 to DR-14's terms: 8 ns per splat (125,000 per ms) and
    0.4 ns per fragment (2.5 G/s), the latest cut's fragments at tier 0's resolution times
    `(s · over_scale)²`. One cut gives every tier's counts (W-45), so the tier is chosen before
    the frame is recorded.
  - **The tier's budget on an older order** (gap): when the chosen tier's budget is smaller than
    the order in the buffer (cut for another tier), the nearest `budget` keys are drawn
    (`first_instance = n − count`): the far splats go first. The next cut is made for the tier.
  - **When `over` is drawn:** the camera, the tier or any cloud's result changed since what `over`
    shows. Its pass clears to transparent, draws each cloud far to near by its frame's distance
    (an exact merge of several clouds' orders is not built: gap), and leaves `over` readable;
    OverBlit draws it after the faces (compose's output pass) with its sub-rectangle's corner.
    With no splat to draw, OverBlit draws nothing.
  - **Uploads.** One allowance of 4 MiB per view and frame (`WORLD_UPLOAD_BYTES`, already in
    compose's staging check): the view's new orders first (what the frame draws; ≤ 1 MiB each),
    then mesh data, then splat chunks (the residency's plan, root first), then colour.
    View-dependent colour is requested for the cut's chunks at tier 0 and at rest (W-41) and drawn
    there (`splat_view_flags::SH`). Evicted chunks take their colour with them
    (`Residency::forget`).
  - **Only submitted frames count.** An `over` drawn, an order copied or chunks planned by a frame
    count once a later turn sees that frame submitted (`self.serial`); a frame that failed has
    them taken back, so the next frame draws, copies or plans them again.
  - **Bounds (the 24 November hang).** Every instance count comes from an order clamped to its
    buffer (`ORDER_CAPACITY` = 265,536 keys: tier 0's 200,000 and a chunk over it); `first +
    count ≤ capacity` is checked with checked arithmetic before `vkCmdDraw(4, count, 0, first)`,
    and a draw that fails it is skipped. The chunk table has every slot a key can name (65,536
    rows), is zeroed once, and a key past its chunk's count draws nothing (the shader's guard);
    the SPIR-V's bounds policy clamps every buffer read.
  - Arenas: splats `min(file records, 40 MiB)` (`04d` §2.3), colour `min(file records, 16 MiB)`; a
    chunk stays resident 120 frames after it was last drawn.

- **DW-2 — Shadow maps on the Stage: redrawn when they no longer serve the view's plans, one a
  frame while the camera moves, a lagging map read where it was drawn** (C9.2 SHADOW(i), World
  W-13).
  - **Plans** come from `lince_world::shadow::plan` for the view's camera each frame (the first two
    shadowed lights; the sun's map is fitted to a sphere around the view up to 4,000 units).
  - **A map serves a plan** while it was drawn for the same view and light, the world's caster and
    light serials are unchanged, and its region moved by at most a quarter of its radius
    (directional) or not at all (spot and point). The hysteresis is a gap the design leaves: W-13's
    fit follows the camera, and redrawing the sun's map whenever it moves a texel would cost a map
    every frame of flight; a quarter of the radius is about 770 units for H2's camera (a turn of
    about 22°), beyond which the map's far edge leaves the view's slice.
  - **When:** while the camera moves at most one stale map a frame (C9.2), in turn; at rest every
    stale map. A map drawn in a frame marks the opaque layer stale. A stale map not redrawn is still
    read, at the camera of this frame (`ShadowPlan::receiver_at`: the light's projection composed
    with the exact camera-to-light translation, in double precision).
  - **Tiers:** taps 4, 1, 1, 1, 0 (C9.3); tier 4 draws no map and samples none. The prediction
    adds each drawn map's caster triangles (U10) and 0.1 ns per texel (an estimate, four times U9's
    colour rate; kappa corrects it) after the tier is chosen (gap: not part of `choose`).
  - **Recording:** before the opaque pass, both layers cleared once to "lit everywhere"; each map
    depth-only into its layer (a 2D view per layer), its caster list as indexed indirect runs of
    the device's limit, every command checked against the world's buffers first (DR-22).
  - Two spatial views of one world share its two maps and redraw them for their own plans (gap:
    maps per view are not built). A map drawn by a frame that failed holds nothing (`self.serial`).
  - `LINCE_STAGE_SHADOWS=off` draws none (before-and-after runs).

- **DW-3 — A splat cloud in a flat view: a cached image, refreshed in tiles on the splat worker's
  cut, drawn as one quad above the grid (temporary: not yet at the placement's stacking rank)**
  (C9.5, R32).
  - **Per (cloud, flat view)** (`Stage::show_splats_flat`): the image on screen with its region and
    scale, and at most one refresh under way. The image is premultiplied RGBA8 (UNORM,
    display-referred, W-44), at most 4 Mpx (the scale lowered to fit).
  - **Stale** (checked each compose of the view, `flat_splats_frame`): no image yet; the view's
    scale differs from the image's and has been steady for 150 ms; or the cloud's part of the
    viewport left the image's region (the region is the footprint ∩ the viewport, inflated by 25 %).
    A pan inside the region re-renders nothing. While the image's scale differs from the view's,
    frames keep coming so that the refresh starts once the scale has been steady 150 ms.
  - **A refresh:** the splat worker cuts by projected size at the view's scale (W-45, budget
    400,000), filters the stored height order to the cut (W-48, no sort) and splits it into tiles
    of 512 px by footprint; the Stage draws as many tiles a frame as fit 2.5 ms of U11's estimate
    (8 ns a key, 64 px a key and the tile's own px at 0.4 ns; at least one tile; a fixed share — the
    design's "what is left of the governor's target" waits for a flat-view governor's prediction),
    into a second image while the old one stays on screen; when
    the last tile's frame is known submitted, the images swap and the view is damaged. Chunks the cut
    asked for are uploaded first (the world's allowance, half of it in a flat view); tiles wait for
    them. Frames keep coming while tiles are left (`wants_frame`: full damage, a known cost of a
    refresh frame).
  - **Temporary: the quad is drawn at the bottom of the view's stream, right above the grid**
    (compose's flat branch, the coordinator's approval of 26 November), not as a Surface prim at
    the cloud placement's stacking rank: clouds are backdrops for now. **Follow-up:** rank it
    through the encoder's Surface prim path, agreed with render, so that a cloud placed among cards
    stacks like them.
  - A rotated flat camera shows no cached image (its blit is axis-aligned; gap).
  - Measured by the proof's `flat-splats` scenario (pan at 500 px/s, then one zoom step).

- **DW-4 — A spatial view's layer is remade when its view is resized** (render's known issue). A
  layer whose size differs from the view's target is retired with the order buffers that name its
  depth: their texture slots go with `drop_texture` at the last submitted frame, the images and
  sets once that frame has completed (`Spatial::retired`); the view draws a new layer from the next
  frame (its first frame after a resize redraws the world at once).

- **DW-5 — A latch that finds the last spatial frame still running steps down** (the coordinator's
  ask after H2's spikes; C9.3's reactive rule one frame earlier). A frame's timestamps arrive only
  when it completes; a frame still running at the next latch (past its prediction and the target)
  also delays the next one, which was recorded at the old tier: two late in a row. The governor
  remembers when the last frame was submitted (`submitted`); `overrun_steps` adds one tier past the
  target and two past 1.3 × it while that frame is still in flight, for this frame only (the
  floor moves when the timestamps arrive, as before). `LINCE_STAGE_GOVERNOR_OVERRUN=off` leaves it
  out (before-and-after runs).

- **DW-6 — A flat frame that carries refresh tiles leads by them** (agreed with render, beside its
  DR-51: the lead's inputs). `spatial::gpu_hint_ns`, which `arm_ctx` and the look-ahead give the
  clock as `governor_predicted` for every output now (one line in `arm_ctx`), returns for an output
  whose flat views have refresh tiles left the flat class's own estimate (`gpu_estimate(FullFlat,
  0)`, DR-51's tail included) plus 1.5 × the tiles' per-frame share (DW-3), and 0 otherwise; the
  lead's `max(measured, hint)` then covers a refresh frame only while tiles are pending, whatever
  class is armed. The GPU queue model's prediction at submission does not include the tiles (its
  fence corrects it). `LINCE_STAGE_FLAT_HINT=off` leaves it out.

- **DW-7 — A flip handled after the next vblank's latch still gets that vblank while the frame
  fits; the queue rule takes the GPU estimate capped like the lead** (agreed with render, in its
  `present/clock.rs`; a gap between 02a §1.2's `on_flip`, T = ts + period, and C10's `arm`, the
  first vblank whose latch is still ahead).
  - **Found** (H2, 26 November): runs at 89–91 % on time with few late frames had a vblank with
    no frame at every sixth vblank. A spatial frame's lead sits at its cap, period − 1 ms, so its
    latch is 1 ms after the flip that arms it; a flip handled later than that left the next vblank
    without a frame, and nothing counted it late. Under a measurer's hold the capped build slice
    released its throttled builds every 100 ms (CFS period, phase-locked to the clock), and when
    that landed just after a vblank the Stage handled flips 1.8–5 ms late at every sixth vblank
    for the whole run (diagnostic build, `target/next-world/measure/h2-frameless-1126/`: one run
    in 8 at that phase, 90.0 % on time, 170 frameless vblanks, 167 right after such flips; the
    other runs 1–12 flips handled over 1 ms late, each a frameless vblank). The coordinator has
    since made the build slice idle-priority with 10 ms periods; real use has such jitter too.
  - **Rule:** `on_flip` with a frame wanted, when the next vblank's latch has passed, composes at
    once for that vblank if the frame's measured cost fits before it (`fits_now`: compose CPU p95
    + the class's GPU p95 — not DR-23's half nor the governor's prediction, margins on top of it —
    + safety + the other outputs' compose, and the queue free in time); otherwise, as before, the
    first vblank that fits. A frame that then runs late is shown at the vblank it would have had.
  - **The queue rule** (`T − safety − g ≥ gpu.free_at`) takes `g` at most the lead's GPU share
    (lead − compose − safety − other outputs): an estimate above what the capped lead covers (H2's
    frame 792: a hint of prediction × 1.25 over the period, the queue free) otherwise held the
    frame from the next vblank of a free queue although the lead composes it at its cap anyway.
  - `LINCE_STAGE_LATE_FLIP=off` leaves both out (before-and-after runs). The proof's frame
    statistics count `frameless_vblanks` (no new frame between two frames at most four periods
    apart, the periods a late frame was shown late left out) and `longest_run_of_misses` (late
    frames and frameless vblanks in frame order).

- **DW-8 — A frame that missed its vblank on the GPU leads the next frames of its class** (agreed
  with render, in `present/clock.rs` and `stage/mod.rs`'s `frame_completed`; beside DR-51).
  - **Found** (flat-splats pan, 26 November): every late frame of the pan ran at the GPU's lowest
    clock (100–150 MHz, 100 requested; submit-to-fence only 0.5–0.6 ms over its GPU time, so no
    other user of the GPU), and they came in pairs: about 3.8 ms each against leads of 3.3–4.5 ms,
    the driver keeping the clock low for the second frame too. DR-51's tail counts a slow frame
    only once two are in the window, so the second frame led like the first.
  - **Rule:** a frame whose fence comes after its target vblank records its submit-to-fence time
    as its class's late time (`LeadEstimator::record_late_gpu`); a flat class's GPU term in the
    lead is at least that time while it is among the class's last 60 frames, at most half the
    period like the tail. Spatial frames keep DR-23's rule. The first late frame of a pair stays
    (the GPU's minimum clock, owner decision `05u` #41). `LINCE_STAGE_LATE_HOLD=off` leaves it out.

- **DW-9 — A spatial workspace's World from its saved records, kept in step on the Stage thread**
  (the coordinator's item 3; the split agreed with the Program and approved; the World's W-67).
  - **Calls.** `world_install(workspace, records) -> world` (the Program then shows it with
    `set_spatial` and the saved camera, `lince_world::records::camera`), `world_change(workspace,
    change)` for each applied J-24 operation (and a card's `3d.material` setting), `world_remove`
    (an empty World at the same index, so no view's index moves), `spatial_camera(view)` to save
    the camera, `set_flat(view)` to leave 3D on a view (its layer and order buffers retire past
    their frames; the World stays for the next `set_spatial`; the shell's workspace switch refuses a
    spatial view, so the Program goes flat first); `StageCtl::World(WorldCtl)` for tests (`Probe` answers what a World holds). A second
    install replaces the World in place: the old one's GPU objects retire past their frames, the
    views showing it draw again, and Dynamics keeps its statics until the new World's replace them
    (the same `StaticSet`, diffed).
  - **Rows.** Records name placements by pid; their rows are found through the Program's
    `set_item_pid` (looked up again when the placement table grows or a row is given to another
    placement) and followed each spatial frame: a light, a model or a cloud moves with its row.
    Each card's slab comes from its row — half extents (`half_ext[2]` the half depth the Program
    sets from `Placement.depth`) times its scale, resolved pose, summary colour as tint — through a
    dense per-row record of what it was made from: an unchanged row costs a compare (one pass over
    the workspace's rows a spatial frame), a moved, resized, recoloured, hidden or departed row
    changes its slab alone.
  - **Imports** run on an `imports` worker, never on the Stage thread: once per asset id whatever
    the worlds that want it, kept by id for every later World (models and clouds, `Arc`), landed
    through the Stage's mail. A cloud whose record goes stops drawing and sorting at once, even
    when its object's slot is reused.
  - **Terrain** tiles are built on the splat worker (`WorkerJob::Tile`, at most 8 started a frame,
    nearest first) for the tiles the view's camera wants, and released 2 s after nobody asked; a
    changed field re-tiles (every tile, for now: W-67 reports the change, not its reach).
  - **Colliders** are rebuilt at most once a frame after static geometry changed (slabs, models,
    tiles, the field) and sent to Dynamics as their difference (DR-43).
  - Interim: the ground-hole window (binding 6) is still not written, so terrain below the canvas
    plane stays under the ground; a removed cloud's GPU memory goes only with its World.

- **DW-10 — The shadow maps a frame redraws count in the tier it chooses** (C9.3's governor; the
  queue's item, "fold the shadow maps into `choose`"). Before, DW-2 added a redrawn map's cost
  (its caster triangles at U10, 0.1 ns a texel) after the tier was chosen, so a tier that fitted
  without the map ran over with it. Now the stale maps and their casters are planned and culled
  first; `SpatialGovernor::choose` takes each tier's own extra cost — the maps for tiers 0–3,
  nothing for tier 4, which draws and samples none — and the prediction the clock leads by counts
  the map at the tier chosen. The maps are drawn only if the tier chosen samples them. The plan and
  the caster culls now run whatever the tier (they did for tiers 0–3 already).
  **Off by default since 26 November** (the coordinator's ruling on the measurement: H2 58 s ×3, late
  4 [3–5] without, 6 [2–7] with, tier-0 frames 231 → 78 a run, the GPU unchanged): the maps'
  charge (caster triangles at U10's colour-pass rate) is likely too high for a depth-only pass. The
  cost is added after the choice, as before, until U10 and U11 are calibrated on this GPU;
  `LINCE_STAGE_SHADOWS_IN_CHOOSE=on` counts it.

- **DW-11 — A splat cloud's cached flat image is drawn at its placement's stacking rank** (DW-3's
  follow-up, agreed with render: its `scene/drawlist.rs`, the `build` call in `stage/compose.rs`
  and `Surfaces::alloc_slot`/`release_slot` in `stage/windows.rs`, exact edits). DW-3 drew the image
  as one quad above the grid: a cloud was a backdrop under every card. Now `show_splats_flat` names
  the cloud's placement (`item`), and the image is one Surface prim in the Stage's arena at that
  row, like a program window: a Stage surface slot whose record names the front image (premultiplied
  RGBA8, display-referred: no sRGB flag), the prim covering the image's region in the row's frame
  (origin the box's top-left corner), `DrawList::build`'s `stage_row` lookup pushing it at the row's
  place in the stacking order (per view: two flat views at two scales show two images). A swap
  rewrites the record and re-encodes the prim, and damages the view. The row's box becomes the
  cloud's footprint about its centre (as a window's box is its size), so the view's cull, hits and
  outlines match where the cloud lies; in 3D a cloud's row has no slab. A layer whose cloud went (its
  record cleared, DW-9) goes too: its prim, its slot (cleared, given back past its last frame) and
  its images retire. DW-3's two compose hooks and the fast path's condition on them are gone: a
  frame that changes only a program window takes the fast path with a cloud on screen. Tested:
  `world_gpu` (the cloud over the card below its placement, under the card above), on lavapipe with
  GPU-assisted validation, then with fast_gpu, marks_gpu and partial_redraw on the GPU with the hang
  watcher (partial_redraw's partial-frame count, 5 of 6, is render's known issue).

- **DW-12 — A world's buffers grow when it outgrows them; freed slots and mesh ranges are reused;
  retired GPU objects go every turn** (the resource limits of DW-9's interim, found while freeing a
  removed cloud's memory).
  - **Found.** A world's vertex, index, object and material buffers were sized once, at its first
    spatial frame (1.5 × what it held then, at least 1,024 each), and never grew. A records World
    holds only its slabs' box at install, so its first terrain tile or landed model made `copy_into`
    fail ("world copy past the end of its buffer") — that frame and every frame after it. The Stage
    never called `World::frames_completed` or `Meshes::frames_completed`, so removed objects' slots
    and meshes' ranges were never reused (a released tile came back as a new range). Retired GPU
    objects were dropped only inside a spatial frame: a view gone flat, a removed World, kept their
    memory until some spatial view composed again.
  - **Growth.** A world's records pass now runs before its buffers are sized for the frame; a
    buffer its contents no longer fit is replaced by one twice as big or 1.5 × what it needs, all
    four together with the world pass's and the shadow pass's sets (`WorldBuffers::grow`); the
    shadow maps, the holes and the samplers stay, so no map is redrawn. The next frame that records
    the world copies the old buffers' used bytes into the new on the GPU (`copy_grown`: a barrier
    after earlier frames' copies, one `vkCmdCopyBuffer` per buffer, a barrier before this frame's
    copies and passes; no staging). The old buffers are held until that frame is known submitted (a
    frame that failed copies again), then retire past it. One growth at a time; an allocation that
    fails is reported once and tried again when the world needs more. Order buffers and flat
    refreshes whose sets named the old buffers (an identity per generation, `arrays`) are made
    again, their orders copied again.
  - **What does not fit waits.** A table flush or a mesh upload that would pass its buffer's end is
    left for a later frame (after the growth): no frame fails for it.
  - **Each turn** (`spatial_turn`, from the Stage's mail, whether or not a view composes the world):
    growth copies settled, `World::frames_completed` and `Meshes::frames_completed` at the last
    completed frame, the retired GPU objects dropped up to it.
  - Tested: `world_gpu` `a_records_world_grows_its_buffers_as_its_models_land` (two imported models
    of 3,362 vertices, each landing past the buffers; the first still drawn after the second growth;
    no frame skipped; the old buffers dropped), on lavapipe with GPU-assisted validation, then on the
    GPU with the hang watcher (`crates/world/scripts/gpu-test.sh`).

- **DW-13 — A removed cloud's memory goes when it goes, not with its World; imported assets go
  when nothing holds them** (DW-9's interim; the World's W-68 does the same for models).
  - **When.** Right after the `world_change` that took a cloud's frame object away (its record
    cleared or replaced), and at every turn for any world (`release_gone_clouds`, before
    `World::frames_completed` can hand the object's slot to another object). Until then a frame
    already draws and sorts nothing of it.
  - **What.** The cloud's arena, colour stream and chunk table, and every view's order buffer and
    set for it, retire past the last submitted frame (dropped once it has completed, DW-12's turn);
    the flat layers showing it go (prim, slot, images); its residency, chunk rows and its hold on
    the imported file are dropped; its views' state is reset with the job generation kept, so a
    result still on its way is refused. Its index stays, holding nothing (a released cloud is a
    record of about 200 bytes), so no other cloud's index — which jobs, results, flat layers and
    the Program name — moves; indices are not reused.
  - **Assets.** The Stage's cache of imported clouds and models (shared by every World by asset id,
    DW-9) drops an asset nothing else holds (`Assets::release_unused`, after each change and each
    turn): a placement that asks for it again imports it again on the worker (the undo of a removal
    costs that import, never a Stage frame).
  - **Measured** (`world_gpu` `a_removed_cloud_gives_its_gpu_memory_back`, a 100,000-splat PLY,
    debug build, 26 November): the world's GPU bytes 13.90 → 8.56 MB at removal (5.34 MB freed:
    the arena, the chunk table, the colour stream, the view's order buffer); the imported file
    2.72 MB → 0. On the GPU the process's `drm-total-system0` (i915 fdinfo) fell by 1.1 MiB at once
    and stayed there a second later: the driver keeps the rest of the freed memory for its next
    allocations, as far as the kernel shows. Tested on lavapipe with GPU-assisted validation and on
    the GPU with the hang watcher; `spatial_records_null` `a_removed_cloud_and_model_give_their_memory_back`.

- **DW-14 — A records World's terrain change rebuilds only the tiles it reaches, the old ones drawn
  meanwhile** (DW-9's interim, with the World's W-69). Jobs under way for tiles the change reached
  leave the building set (their results are refused when they land), so those tiles are asked for
  again at once; a landing clears its key from the set only if it is that key's job. Tested:
  `spatial_records_null` `a_terrain_change_rebuilds_only_the_tiles_it_reaches` (two alike hills; the
  grown one's tiles rebuilt once each, the other's untouched, the tile count never drops while they
  are rebuilt).

- **DW-15 — The loading frames' static work leaves the Stage thread: colliders' arcs made on the
  workers, a sync that validates only what changed, a mesh arena that never moves** (the queue's
  item, DW-9's interim: "the loading frame's 2 ms of colliders and statics").
  - **Found** (the room of DW-9's measurement, release build, noisy diagnostic runs in the idle
    build slice): the colliders' build 0.03–0.05 ms; Dynamics' statics sync 2.5–10 ms; an import or
    a tile landing 5–23 ms — all on the Stage thread, inside frames (landings come with the turn's
    mail, which compose drains first). The sync built each new mesh's triangles and each new
    tile's heights from the arena (`mesh_triangles`, `tile_heights`), and validated every shape at
    every sync before checking it was unchanged (`is_valid` walks every height and index): O(all
    the geometry) at every colliders' version, i.e. every frame while tiles land. A landing grew
    the mesh arena's `Vec`, which reallocated and copied tens of MB of terrain vertices.
  - **Arcs from the workers.** A model mesh's collider arcs are made at import
    (`MeshData::collision_arcs`, `ModelMesh::collision`), a tile's heights on its tile job
    (`Tile::heights` is an `Arc`), and each `StaticSet` is seeded with them before a sync
    (`seed_mesh`, `seed_heights`, agreed with render; a test compares seeded and unseeded shapes
    shape for shape, local indices included).
  - **Only what changed is validated** (`StaticSet::offer`, agreed with render): an unchanged shape
    is the very shape validated when it was sent (`same_shape` compares every scalar, a NaN never
    equal, and arcs by pointer).
  - **The arena never moves** (the World's `mesh::Arena`): chunks of doubling capacity (64 Ki to
    1 Mi elements; untouched capacity costs no memory), each allocation inside one chunk, freed
    ranges reused within their chunk; global indices stay contiguous, so they remain the GPU
    buffer's offsets.
  - **Measured** (the room bench, release, quiet hold of 26 November 14:00, 3 runs each, clean
    snapshots): the longest records pass on the Stage thread 1.90 ms [1.84–2.04] before, 0.241 ms
    [0.225–0.266] after; the statics sync 0.12–0.20 ms; a landing 1.74 ms [1.73–1.93] (the model's
    meshes copied into the arena, which no longer reallocates).

- **DW-16 — Physics stands on every tile the field reaches, whatever the views look at; model
  meshes at a physics level** (Dynamics' asks of 26 November, agreed with Dynamics and render).
  - **Tiles.** Dynamics' Heights followed the drawn tiles, which come and go with the views (2 s
    after a view leaves): a card resting on a hill fell when the camera left it. A records World now
    keeps physics' own tiles: every tile the field reaches (`Terrain::candidates`), heights only
    (`terrain::tile_heights`, the same values as a drawn tile's vertices), built on the splat worker
    sixteen to a job, one job a spatial frame, nearest the camera first, kept by key with the field
    version they came from. A field change drops the tiles no effect reaches and rebuilds the ones
    it reaches (W-69), their old heights standing meanwhile. Each `StaticSet` sends them instead of
    the drawn tiles (`StaticSet::use_tiles`, agreed with render: the same checks as any shape, the
    origin the drawn tile's); a landing bumps the World's colliders' version, so the sync runs
    although nothing drawn changed. H2 and hand-built worlds keep the drawn tiles. Dynamics lifts a
    card buried by ground that arrives under it (its side).
  - **Model meshes.** A model mesh's collider is its coarsest detail level whose measured error is
    within 2 units at the product's 100 units a metre (`mesh::PHYSICS_ERROR_M` = 0.02 m), with only
    the vertices it names; the finest level when none is. One level per mesh (Dynamics: instances
    are mostly at scale 1).

- **DW-17 — The ground-hole window (binding 6) is written: terrain below the canvas plane shows**
  (DW-9's interim; the World's W-31). Each frame that records a world copies its window of drawn
  tiles around the view's camera (`Terrain::holes`: 64 × 64 tiles, one bit each, 512 bytes) when
  it changed, and the view block carries the window's parameters, so the ground plane gives way
  where a tile is the ground. A world without terrain holds zeros (before, the buffer was never
  written: its contents were whatever the driver gave). Two spatial views of one world share the
  buffer, the last view's window winning (as their shadow maps are shared, DW-2). Tested:
  `world_gpu` `terrain_below_the_canvas_plane_shows_through_the_ground` (a red card 200 units
  below the plane, in a valley, seen from above), on lavapipe with GPU-assisted validation and on
  the GPU with the hang watcher.

- **DW-18 — The 3D camera's controller: input taken at the frame's start and integrated to its
  presentation, the sphere's slide on the Stage thread, a follow that docks, the wheel dollies**
  (`05g` §15, `02e` §11 "Camera control", C9.6; on shell's DS-68; `stage/spatial/camera.rs`).
  - **Where.** At the start of each frame of a spatial view, after its records pass (so it
    collides with this frame's colliders) and before its cull. A scripted path (the proof's H2)
    skips it; any input drops the path.
  - **The product's rules.** Fly 400 units/s along the camera's own axes, the held commands
    combined and normalised, pitch included (up is the camera's up); turn commands 1.5 rad/s; a
    look drag 0.005 rad per logical px (device px ÷ the view's px per logical px); the pitch within
    ±1.5 rad.
  - **Gap — a camera already beyond ±1.5 rad** (the default camera looks straight down, −π/2): not
    snapped into range at the first key; it only comes back towards it (the pitch is clamped to
    [min(−1.5, p₀), max(1.5, p₀)]). A turn rebuilds the orientation from heading and elevation (a
    roll goes); a flight alone keeps it.
  - **Reading — dt.** The input is taken at the frame's presentation time (`take_camera_input(view,
    t_present)`), not its latch: the camera shown is where it is when seen, and a steady hold moves
    it by velocity × period every frame (latch times wander, presentation times do not); capped at
    50 ms; the first frame after a press integrates from the press.
  - **Deviation from `05g` §15** ("the sphere and its slide run on the physics thread … the Stage
    uses the answer in the next frame"): the slide runs on the Stage thread against the World's
    `Colliders` snapshot, as `02e` §11 and DS-68 have it. It costs microseconds (measured below),
    and this frame's input shows in this frame; the round trip would show it a frame later, or
    make the Stage wait. Dynamics keeps receiving the same static geometry (DR-43).
  - **Collision**, in normal mode, not following, when the World has colliders. A move starts from
    the camera when its sphere is clear; else pushed out; else from its last clear position (the
    product's); else from the first free of C9.6's 32 candidates. None free: the camera stays, edit
    mode opens (`set_edit_mode(true)`) and Content hears `UiEvent::CommandRefused` with the held fly
    command (`CAMERA_FORWARD` for the wheel) and the product's text (`NO_CLEAR_POSITION`) — once per
    blocked start, not every frame the key stays down. Edit mode flies freely. A rotation alone
    never collides.
  - **Models loading.** A records World with a model import pending does not fly, it only turns
    (`WorldSync::models_pending`): a model is not solid before it lands.
  - **Gap — the wheel in 3D** (the product ignores it): a step dollies along the view — the distance
    to what lies ahead (the colliders' ray up to 100,000 units, 1,000 when it meets nothing) becomes
    × 1.2^steps (the flat zoom's step; negative steps, away from the user, approach), at most 16
    steps a frame, slid like a flight.
  - **Gap — the follow** ("the camera docks in front of the focused item's face"). A focus that
    follows on a spatial view (shell's `follow_row`, an agreed one-off) docks the camera on the
    face's normal, looking at its centre with its up (the camera's orientation is the face's
    rotation), where the face fills 80 % of the view's width or height: position on three springs
    and the turn on a 0 → 1 spring of the flat slide's ω, landed within half a pixel at the face's
    distance, tracked when the item moves. Any input lets it go; collision is off while it
    follows. A focused card keeps its keys (DS-68), so a look drag ends a follow that Tab started.
    **Found:** before, `follow_row` gave a spatial view a flat slide that only the flat branch
    advances: `sliding` never ended and the output composed every vblank at rest after a Tab on a
    3D view (`spatial_camera_null` now checks the output rests).
  - **The camera's aspect follows its view** (a resize, another output); before, a camera kept the
    aspect it was saved with.
  - **A move skips its start's query** when the last slide ended provably clear (its last
    correction found no contact, `Colliders::slide_clear`) against the same colliders' version.
  - Tests: `camera.rs` unit tests (the rules above, the clear start, the arc); `spatial_camera_null`
    (a wall stops and slides the sphere, edit mode flies through, a blocked start opens edit mode
    with the message once, the look rate, the follow docks and the output rests).

- **DW-19 — Picking in 3D: along the camera's ray, the nearest face seen from the front that takes
  the point, unless static geometry is nearer; a model selects its placement** (`02e` §10.2 "Hit
  testing, spatial view" with its correction — picking takes the nearest hit; `stage/spatial/pick.rs`;
  in shell's `stage/input.rs`, main's one-off: the dispatch in `hit_with` and `hit_content`, the
  flat test's per-content dispatch extracted verbatim from `hit_in_view`).
  - **The ray** from the camera through the device pixel, the inverse of `rel_to_clip` (the
    camera's aspect follows its view since DW-18, so pixel and ray agree).
  - **Faces.** The view's visible rows (`visible`, as drawn), each a rectangle in its pose's plane,
    met from the front (seen from behind, a card shows its slab, not its content), nearest first; at
    equal distance the face drawn later (above) first. Each goes through `hit_content` with its
    level from `visible` (a spatial view never fills `level_of`): a program window, a native item's
    hit map, an item below Live as its body; a point a face lets through passes to the next one.
    Content, focus and typing are therefore the flat view's.
  - **Occlusion.** One ray through the World's colliders, cut at the farthest face met: a face
    farther than the nearest static geometry by more than 10⁻⁴ of its distance plus 0.01 units is
    hidden, with everything behind it. The tolerance keeps a face from hiding behind its own slab's
    front (coplanar, W-20) or the ground it lies on.
  - **Models.** Mesh colliders carry their placement's pid (W-72). A model the ray meets before any
    face takes the point is its placement's item, as its body (`region: None`): a press focuses it
    in normal mode and selects or moves it in edit mode, as a card's body; the wheel passes over.
  - **Nothing**: `Background` at the canvas-plane point under the ray (the camera's own above the
    horizon); a drag there is a look (DS-68).
  - **Gaps left:** in 3D the poses the Stage moved since the last flip (DS-54) are not consulted;
    edit mode's resize handles; a slab seen edge-on hides, but is not its card.
  - Tests: `pick.rs` unit tests (the ray projects back onto its pixel; a face's point in item space,
    scaled, from the front only); `spatial_pick_null` (a press on a face focuses its card, a wall in
    front hides it, a press on a model focuses its placement); shell's eight null suites (input,
    select, held, hidden_poses, program_input, tab, cursor, elements) the same 60 passes before and
    after the extraction.

- **DW-20 — A records World's buffers are sized once from what its records say it will hold, and
  a growth makes again only the buffers that must grow** (DW-12's growth; the coordinator's ask
  after the heavy room's figures).
  - **Found** (world_gpu `measure_a_heavy_room_landing`: the room bench's contents installed while
    the camera circles at 1920 × 1080 and 60 Hz, `LINCE_STAGE_WORLD_LOG=1`): the frames that went
    late while the room loaded followed its growths — a submit of 6.3–7.4 ms and 8.6–11 ms of GPU
    after the vertex buffer grew to 1.62 M vertices (45 MB, the old 23 MB copied), 2.7–4.0 ms after
    the model's growth; six doublings a load. Making or growing the buffers took 74–116 µs of CPU:
    the cost is the first submit that uses fresh memory (the kernel populates and binds it), in
    proportion to its size.
  - **Rule.** At its first frame a records World's buffers hold what its records say they will:
    every tile its field reaches and not drawn yet (65 × 65 vertices and an object each), the
    stitched index sets with the first tile (`terrain::STITCHED_INDICES_MAX`), an eighth more; a
    model that lands past that grows them by a quarter of what they need. A growth makes again only
    the buffers that must grow (`OldArrays` holds those alone; the others keep their memory and are
    not copied). A world without records doubles as before.
  - **Measured** (3 runs each, quiet holds, clean snapshots): before, 3–5 late frames a load (the
    first frame, the growths' submits, GPU spikes) and 6 growths; after, 1–2: the world's first
    frame (its submit 9.6–10.3 ms now binds the terrain's 38 MB at once) and an occasional GPU
    spike; one growth (the model's indices, 5.5 MB), whose frame is no longer late.
  - **Left:** a 3D workspace's first frame carries the binding of its fresh memory (about 10 ms
    with this terrain): making large GPU memory resident off the Stage thread is render's
    allocator's to do (proposed to main).

- **DW-21 — The spatial governor's rates are calibrated on this GPU, by a fit of flight frames**
  (C9.3: "every rate comes from the calibration step"; DW-10's follow-up).
  - **How.** `LINCE_STAGE_GOVERNOR_LOG=1` keeps each spatial frame's terms at the tier it drew
    (`FrameTerms`: triangles; lit fragments and taps; splats and their fragments at the `over`
    scale; the shadow maps' caster triangles and texels) with its serial and measured time;
    `h2-fly --records` writes them beside the frame records; `crates/world/scripts/fit-governor.py`
    fits each flight frame's copies-and-world GPU time (`gpu_ns[0]`: uploads, copies, the shadow,
    opaque and `over` passes) by least squares, every rate non-negative.
  - **Fit** (6,505 flight frames of two `h2-fly` runs, 26 November 17:24–17:27, quiet,
    `target/next-world/measure/calibration-1126/`): world triangles 22.9 ns (43,700 per ms; the
    design's 150,000), lit fill 0.335 ns/px with four taps (3.0 Gpx/s; 0.5) and 0.134 with one
    (7.5; 0.7), splats 20.1 ns (49,800 per ms; 125,000), splat fragments 0.115 ns (8.7 G/s; 2.5),
    shadow casters 3.9 ns (depth only, a rate of their own), map texels 0.263 ns, a world frame's
    fixed part 0.76 ms; the output pass's measured 0.87 ms at 1080p keeps U5's 0.4 ns/px. Per tier
    the fitted means are within 5 % of the measured (2.3–4.6 ms), where the design's rates
    overpredicted 1.4–2.6× before κ. R² 0.26: most of a frame's variance is spikes no term explains
    (other clients of the GPU, its clock); the two runs' fits agree on the main rates (triangles
    19–26 ns, 4-tap fill 0.32–0.36, splats 18–22, splat fragments 0.107–0.123, texels 0.22–0.23)
    and scatter on the 1-tap fill, the casters and the constant.
  - **Adopted** as this GPU's constants; κ corrects what drifts. A calibration per device at start
    (or a running fit) is the gap left.
  - **DW-10 remeasured with them** (H2's 58 s path, three runs each interleaved, 26 November 17:31–
    17:39, quiet but for two capped builds in the idle slice, load 2.7, the GPU 8 % busy with other
    clients; `target/next-world/bins/stage-proof-dw21` from a clean snapshot of 42cb2820;
    `target/next-world/measure/dw10-rates-1126/`): maps after the choice (the default) 99.83 % on
    time [99.71–99.89], late 3 [2–5]; in the choice 99.71 % [99.63–99.71], late 5 [5–6]; never two
    late in a row, no frameless vblank, GPU p50 4.2–4.5 ms and p99 10.2–11.0 either way. With the
    design's rates (10:17 the same day) it was 99.74 % and late 4 off, 99.60 % and late 6 on. The
    late frames are GPU spikes neither model predicts: counting the maps in the choice stays off.

- **DW-22 — The spatial governor reads the GPU's clock: a frame's prediction scales with the clock
  it will start at, and κ learns at the usual clock** (C9.3; the queue's item 1, H2's GPU spikes of
  13–17 ms that no term predicted; design issue 9).
  - **Found** (26 November 18:11–18:18, quiet; `bins/stage-proof-r6`, a clean snapshot of
    bc1aa533; H2 ×2 and `h2-fly` ×1 of 40 s with every frame's record, and beside each run a
    passive 1 kHz sampler of the GPU's requested and actual clock and every DRM client's render
    time from `/proc/<pid>/fdinfo`, `crates/world/scripts/gpu-clients.py`; joined by
    `gpu-spikes.py`; `measure/spikes-r6/`):
    - Every world frame over 9 ms (34, 37 and 41 in the three runs) either started at a requested
      clock of 300 MHz or less (29, 27, 30) or met one during the frame (5, 10, 8); all ten late
      frames started at 100–217 MHz. By start clock, against 350 MHz (the fly run's terms):
      100 MHz 2.07× at the median (p75 2.32, p90 2.48), 151–250 MHz 1.68×, 251–333 1.15×,
      384–700 0.85×, 701–1,000 0.51×, 1,001–1,300 0.37×.
    - Not another client's work inside the frame: this process's own engine time was 0.97–0.98
      (p50) of each frame's measured GPU time; other clients ran 1 ms or more inside 3 of 112
      spikes, each a low-clock frame too.
    - Not a pass, memory or a pipeline: spikes at every tier, tier 4 included (no maps);
      `LINCE_STAGE_WORLD_LOG` shows no buffer made or grown after the start; the world pipelines
      come from the late Prep step before a spatial view draws.
    - Not a wait of ours: `strace` of H2's ioctls shows no `I915_GEM_WAIT` (`SYNCOBJ_WAIT` only at
      start and stop): Lince never asks for a waitboost.
    - **Why the clock falls:** i915's RPS. During the runs it boosted the clock to 1,300 MHz 8.9–9.7
      times a second (in the 3 ms before 82 % of the boosts ghostty rendered, 76 % niri; niri's
      work followed 52 %: the display's boost of a flip whose job had not started by its vblank,
      and the iris clients' waits). After each boost its down-steps double every 32 ms interval
      (1,300 → 1,283 → 1,250 → 1,183 → 1,050 → 783 → 350/250) and, while the GPU stays awake,
      overshoot the efficient clock to 100 MHz (143 of 439 boosts were followed by 150 MHz or less,
      41 ms after the boost at the median). The requested clock was at most 300 MHz 9.7 % of the
      time, 300–1,000 MHz 68 %, 1,000 or more 22 %. κ, an EWMA of measured over predicted, followed
      the boosted frames down (0.37× the work), so the governor chose a heavy tier just as the
      clock fell. The boosts are the desktop's (niri, ghostty), not Lince's; a compositor Lince
      meets its clients' the same way (owner decision `05u` #41, the 350 MHz floor, removes them).
  - **Rule.** As each spatial frame chooses its tier, the governor reads the clock the driver
    requests (`stage/spatial/clock.rs`: i915's `gt_cur_freq_mhz` or xe's `freq0/cur_freq`, one
    `pread` of a file kept open, about 0.5 µs, not waking the GPU) and compares it with the clock
    spatial frames usually start at (the median of the last 128, by 25 MHz bins). The prediction
    scales by the cost of the one against the other: below the usual clock `usual / f` up to 2.4
    (the 75th percentile above; from the lowest clock the driver raises it during the frame), above
    it `(usual / f)^0.75` (the median). The choice and the prediction take it never below 1 (a
    boost lasts a few frames: chasing it would flicker the tiers); κ's correction takes the full
    ratio out, so boosted and slow frames teach κ only what the clock does not explain. The
    prediction the clock leads the next frame by carries the frame's own factor. No clock file
    (another driver, lavapipe): the ratio is 1, as before.
    `LINCE_STAGE_GOVERNOR_CLOCK=off` leaves it all out (before-and-after runs).
  - **Gap left:** the cap and the power are this GPU's (fitted on its flight frames); another
    device's driver ramps its clock otherwise — a calibration per device, as DW-21's rates.
  - **Tried and taken out:** the next frame's lead scaled by the cost of the clock requested at its
    arm (b10823b8 took it out again). Measured against the choice alone (26 November 19:07–19:11,
    H2 40 s ×3 each interleaved, `bins/stage-proof-dw22c` and `bins/stage-proof-dw24`;
    `measure/round6-1126/lead/`): 99.79 % on time either way, late 1 [0–3] against 2 [2–2]; the late
    frames still had leads of 8.5–10 ms. The clock read about 15 ms before the frame starts does not
    predict the clock it starts at (the driver's interval is 16–32 ms).
  - Tests: `clock` (the cost ratio's shape; the usual clock a median that boosts and dips do not
    move), `spatial` (a frame at 100 MHz predicted 2.4× and given a tier that fits; a boost no
    better a tier; κ unmoved by frames that take what their clock says).
  - **Measured** (26 November 18:28–18:40, quiet; one binary, `bins/stage-proof-dw22c`, a clean
    snapshot of 767bdeda, the rule switched off by environment for "before"; three runs of 40 s
    each, interleaved, the sampler beside each; hang watcher armed: no hang; median [range];
    `measure/dw22-1126/`):

    | | On time | Late | Longest late run | GPU p99 / max ms |
    | --- | --- | --- | --- | --- |
    | H2, before | 99.46 % [96.96–99.71] | 6 [3–12] | 1 [1–4] | 10.6 / 15.0 |
    | H2, after | **99.83 % [99.79–99.92]** | **2 [1–2]** | **1 [1–1]** | 10.3 / 13.0 |
    | flying by input, before | 99.58 % [99.58–99.67] | 5 [4–5] | 1 [1–2] | 10.7 / 13.6 |
    | flying by input, after | **99.75 % [99.71–99.92]** | **3 [1–3]** | **1 [1–1]** | 10.7 / 13.4 |
    | looking around, before | 99.67 % [99.58–99.83] | 2 [1–2] | 1 | 10.3 / 14.2 |
    | looking around, after | **99.83 % [99.83–99.92]** | **1 [0–1]** | 1 [0–1] | 10.3 / 12.7 |

    The tiers rose with κ no longer inflated by low-clock frames (H2's tiers 0–4: 0 / 2 / 23 / 44 /
    30 % before, 3 / 9 / 30 / 36 / 22 % after; GPU p50 3.9 → 4.5 ms). What stays late are frames
    that start at 100–233 MHz or meet it mid-frame (owner decision #41). One "before" run (96.96 %)
    had frames waiting 60–404 ms from submission to fence while the render engine was 90 % idle
    across every client: environmental, not GPU work.

- **DW-23 — A records World's clouds show in the flat views of its workspace** (the queue's item
  3; C9.5's cached image, DW-3 and DW-11). Before, only `Stage::show_splats_flat` (the proof, the
  tests) gave a cloud a flat layer: a workspace whose World came from its records showed its clouds
  in 3D only.
  - **Rule.** Each compose of a flat view (`flat_splats_frame`) first syncs it: every cloud that its
    workspace's records World holds for a placement (`WorldSync::cloud_placements`, a cloud not
    released, its placement's row known) has a layer at the placement's row, made again on the new
    row if the placement's row changed; a records layer of the view whose World is not the view's
    workspace's any more (a switch, a removed World) or whose cloud left goes (its prim, slot and
    images retire as DW-11's). O(the worlds and the World's clouds) a flat frame, no allocation when
    nothing changed. A landing cloud damages its workspace's flat views, so a view at rest takes it.
    Layers made by `show_splats_flat` are not touched.
  - **Buffers.** A World a flat view shows only for its clouds keeps buffers sized to what it holds:
    the records' reservation (DW-20: every tile its field reaches) waits for a spatial view, whose
    first frame grows them (DW-20's growth by the records).
  - Tests: `spatial_records_null` `a_records_world_s_cloud_shows_in_its_flat_views` (the cloud lands
    and shows at its row, leaves with a workspace switch and comes back, goes with its record);
    `world_gpu` `a_records_world_s_cloud_shows_in_a_flat_view_of_its_workspace` (installed, never
    shown in 3D: the image where the placement is, the corners clear), on lavapipe with GPU-assisted
    validation, then the GPU with the hang watcher.

- **DW-24 — Two spatial views of one World: a window of ground holes each, and shadow maps shared by
  plan** (the queue's item 4; DW-2 and DW-17's interims: two views shared one window, the last
  view's winning, and two maps, each view redrawing them for its own plans).
  - **Holes.** The holes buffer holds a window per spatial view of the world (`HOLE_SLOTS` = 4; a
    fifth view shares the last); a view takes the first window no other spatial view of its world
    has when it becomes spatial, copies its own when it changes, and its view block names it
    (`holes.z`, the World's W-75).
  - **Shadow maps.** A map serves any view whose plan agrees with the plan that drew it (DW-2's
    test without the view: the same light, casters and light serial, size, projection, a region
    within a quarter of its radius) — a spot or point light's map always, two suns' when the
    cameras are near. A plan no map serves is drawn into the layer the view read last, its home
    layer, or any other that no other view drew or read in the last two frames, never one the view
    uses this frame for its other light; each layer remembers its last view and frame. With every
    layer taken, the map image grows once to two layers per shadowed light
    (`SHADOW_LAYERS_MAX` = 4, `WorldBuffers::grow_shadows`: a new image, its layer views and the
    two sets; the old ones retire past their frames; every layer cleared once before a world pass
    samples the array), and meanwhile the plan shares its home layer. Each light of a view reads its
    own layer as before (a lagging map read where it was drawn, DW-2), the view block naming the
    layer (`ShadowGpu::layer`).
  - Tests: `spatial` `a_view_never_takes_a_shadow_layer_another_view_uses`; `world_gpu`
    `two_views_of_one_world_keep_their_own_hole_windows_and_shadow_maps` (two outputs, views 40,000
    units apart over a valley, two suns with maps, both cameras circling 3 units: the maps grow to
    four layers, 0 maps drawn in 2 s once settled — before, each view redrew the other's every
    frame — and the card in the valley under the first view shows through its own holes), on
    lavapipe with GPU-assisted validation (found there first: a grown image's new layers were
    sampled before any map was drawn into them, `VUID-vkCmdDraw-None-09600`; now cleared before
    the first world pass), then the GPU with the hang watcher.
  - **Gap left:** a third view whose plans differ from both shares a layer and redraws it.

- **DW-25 — C9.6 before edit mode ends** (the queue's item 5; DW-18 tested the camera's sphere at
  its next move, not when edit mode ended). `Stage::spatial_may_leave_edit`, which shell's
  `set_edit_mode(false)` asks first (shell's one line): each spatial view's camera sphere is tested
  against its World's colliders; a camera inside geometry moves to the first free of C9.6's
  candidates (backwards along the view and upwards, 2 radii a step, at most 32 sphere queries:
  `Colliders::clear_spot`), its view damaged; when some camera has none free, edit mode stays and
  Content hears the product's message once (`UiEvent::CommandRefused` with `NO_CLEAR_POSITION`;
  command 0: leaving edit mode has no id in the screen table — shell's to add). Views without
  colliders or with a clear camera change nothing. `WorldCtl::MayLeaveEdit` reaches it for tests.
  Shell's `set_edit_mode` asks it first since c531f380 (DS-80). Tests: `spatial_camera_null`
  `leaving_edit_mode_moves_a_camera_out_of_geometry_or_stays_with_the_products_message` (a camera
  inside a wall moves clear behind itself; inside a solid block nothing is free, the camera stays,
  the message once) and `edit_mode_off_tests_the_camera_first` (through `StageCtl::EditMode`: normal
  mode follows the move clear; inside the block edit mode stays, the message and no mode change).

- **DW-26 — A World's GPU memory is made on a worker, and a spatial output composes once it has
  landed** (the queue's item 1; render's DR-76 and its `ring_buffer`/`pin_staging_with`, 70ac0fdd;
  compose's deferral agreed with render).
  - **Found.** A 3D workspace's first frame spent 10–11 ms in submit and 3.2–3.5 ms in build (the
    heavy room, round 6): on i915 the first submission that names a new buffer object allocates and
    clears all its pages, and ANV names every allocation in every submission. The heavy room's
    first frame named about 66 MB of fresh memory (the World's buffers with DW-20's reservation
    for every tile its field reaches, its shadow maps, the view's layer images) and the 16 MiB
    staging ring, which DR-76 pre-faulted on the Stage thread inside that frame; a model's growth
    (5.5 MB of indices) cost 3.6–4 ms of submit in its frame.
  - **Rule.** A `world-memory` worker (`stage/spatial/memory.rs`) makes every large allocation of
    the worlds: a World's four buffers, its holes buffer and shadow maps; a spatial view's layer
    images; a growth (DW-12, DW-20); a shadow-map growth (DW-24); a cloud's buffers; each view's
    order buffer per cloud; and the staging ring at its 3D size, first. On an integrated GPU (or a
    CPU device) buffers are `DeviceMapped` (render's `Buffer::new` pre-faults them where they are
    made) and images take a host-visible device-local type, mapped, pre-faulted and unmapped; a
    discrete GPU keeps device-only memory. The Stage queues a job with a ticket held by whoever
    waits for it; the turn's end (`spatial_turn`) sends the queue, after any frame the turn
    submitted, so a page is not being given while that frame's submission names its object; the
    result lands with the turn's mail: samplers, descriptor sets and texture slots made on the Stage
    thread (tens of µs), the ring swapped in before any set names it. A result whose asker went (a
    World replaced, a view gone flat or resized again) is dropped: no frame named it.
  - **The first frame waits instead of carrying it.** `set_spatial` asks for the World's buffers and
    the view's layer at once. Compose's DR-24 deferral (render's edit, the late pipelines polled
    first for every output) holds an output with a spatial view while those are on their way:
    the frame comes at most a period later, whole. The wait counts only while an output is held
    back; after `WAIT_MAX_NS` (100 ms) the frame makes what is missing on the Stage thread, as
    before; a failed job is not waited for (asked again a second later).
  - **Growths.** The old buffers keep drawing and what does not fit waits (DW-12); no frame is asked
    for while a growth is on the worker (`wants_frame`); the landing damages the World's views.
    Order buffers whose sets named outgrown buffers or a resized layer's depth get new sets over the
    same order buffers (`SplatDraw::rebind`) instead of new memory.
  - **Before and after:** `LINCE_STAGE_WORLD_WORKER=off` makes every job on the Stage thread where it
    is asked, inside the frame, and holds no output back; `LINCE_STAGE_WORLD_MAPPED=off` keeps
    device-only memory, `=buffers` maps buffers alone.
  - **Gaps left:** a flat view's cached splat images and their order buffers are still made on the
    Stage thread, device-only, their pages given in their first refresh frame's submit; a
    submission of another output while the worker gives a new object its pages waits for that
    object (several outputs only); persistently mapped buffers count in the process's resident
    memory (render's note: VmRSS rises by the World's buffer sizes, GPU memory stays the same).
  - **Measured** (26 November 20:52–21:01, quiet but for two capped rustc builds in the idle slice,
    load 6.7 → 4.0, package 73–76 °C; one binary each from a clean snapshot of 8afd70cc,
    `bins/world-gpu-dw26` and `bins/stage-proof-dw26`, the variants by environment, three runs each,
    interleaved, the hang watcher armed: no hang; `crates/world/scripts/measure-memory.sh`,
    `summarize-memory.py`; results in `target/next-world/measure/dw26-1126/`). "Before" is
    `LINCE_STAGE_WORLD_WORKER=off LINCE_STAGE_WORLD_MAPPED=off`:

    | | Before | After | Images device-only |
    | --- | --- | --- | --- |
    | A switch into the heavy room's World (`measure_a_switch_into_a_3d_workspace`): its first 3D frame | late 3/3; compose CPU 15.2 ms [14.0–19.1] (submit 10.2 [9.7–10.6], build 4.2 [3.4–8.1]); GPU 10.5 ms | **on time 3/3; compose CPU 2.78 ms [2.59–3.25] (submit 0.82 [0.79–0.88], build 0.23); GPU 4.82 ms [4.69–5.18]** | late 1/3; submit 3.74 ms [3.70–4.14] |
    | its presentation after the switch | 46.8 ms [34.8–66.1] | 46.7 ms [45.8–52.2]; the output held back 1 [1–2] period | 45.5 ms |
    | late frames in the 4 s after (longest run) | 4 [4–5] (1) | 2 [1–3] (1): GPU spikes at the lowest clock | 6 [3–7] (1 [1–2]) |
    | The heavy room at the session's start: its first frame | late 3/3; compose CPU 15.2 ms (submit 10.4 [10.2–12.0]); GPU 11.2 ms | late 1/3; compose CPU 4.74 ms [4.70–5.24] (submit 3.11 [2.90–3.75]: the session's own targets, atlas and rings, DR-76's "not covered"); GPU 5.1 ms [4.5–10.7] | submit 7.33 ms |
    | The worker | — | 5 jobs and 99.7 MB a switch, the longest 14.3 ms [12.7–15.5]; nothing made on the Stage thread, nothing stale | |

    H2 with the World's memory mapped / device-only (40 s paced ×3 and 8 s back to back ×3,
    interleaved, 20:55–21:01): paced 99.79 % [99.75–99.83] / 99.71 % [99.67–99.92] on time, late 2 /
    3, longest run 1 / 1, GPU p99 10.18 / 10.08 ms; back to back (always tier 4: the GPU's own cost)
    world passes 2.28 ms [2.12–2.33] / 2.19 [2.06–2.20], output pass 1.09 / 1.07, GPU p50 3.19 /
    3.21 ms. Mapped memory may cost the world passes about 0.1 ms (4 %) at tier 4, inside the runs'
    spread; GPU memory 172.1 / 174.1 MiB, resident 395 / 389 MiB. Images device-only put 3.7 ms of
    submit back into the switch's first frame: both buffers and images stay mapped.
  - **Next:** two memory workers (the World's buffers on one, the ring and the layer on the other)
    would land a switch's memory about a period sooner (the worker's 5 jobs take 20–25 ms in a row);
    the flat images and order buffers through the worker; the session's first frame is render's.

- **DW-27 — F5's effect pipeline and tile on the GPU, and U13 on this GPU** (the queue's item 2,
  first part; `04c` C8; the World's W-76 check and W-77 tile program). `gpu/world/effect.rs`:
  `EffectPipeline` makes a program's pipeline for an effect image in the `over` format
  (premultiplied RGBA8): the tile program's two entry points translated with the Stage's naga and
  options, 16 bytes of immediates (the image's size, the time) in a pipeline layout of its own, no
  descriptor set, no blending (a tile replaces its pixels). `effect_tile` records one tile of a
  slice: the whole image is the viewport, so a pixel's coordinates are the image's, and the tile is
  the scissor and render area (`LOAD`: the other tiles' pixels stay), refused outside the image. The
  slice submission is render's, agreed 26 November evening (a slice takes a frame slot and a serial:
  `Stage::take_serial`, `FramePool::begin_slice`, `SliceEncoder::submit`, `FramePool::slice_done`);
  until it lands `effect_tile` is called by tests only.
  - **U13 measured** (26 November 21:10, the lock held, quiet, load 7.8, package 86–88 °C, the GPU
    6 % busy with the desktop's clients, its clock requested at 350 MHz at rest; in-crate
    `measure_u13` from a clean snapshot of 18c36368, `bins/stage-lib-dw27`, three runs of five, the
    hang watcher armed; `target/next-world/measure/u13-1126/`): a program of 3,208 operations over
    1024² px in sixteen 256² tiles takes U13 = **1.0–1.7 × 10⁻³ ns** an operation and pixel (medians
    of the runs; single renders up to 2.7 × 10⁻³ while the clock rises). At that U13
    `effect::tile_px` gives such a program the 256² cap, which takes 0.24–0.33 ms: a slice's 2 ms
    holds about six such tiles at the clock these renders ran at. **Reading for the bound:** the
    worst case must hold at the GPU's lowest clock, where DW-22 found frames up to 2.4× their cost at
    the usual clock: until a calibration at 100 MHz exists, the scheduler takes U13 = 7 × 10⁻³ ns
    (2.7 × 10⁻³ × 2.4, rounded up), so a 256² tile of a 4,096-operation program counts 1.9 ms.
  - Tests: `an_effect_tile_writes_shade_premultiplied_and_keeps_the_rest` (a flat effect's tiles
    write `shade` at each pixel's centre premultiplied; one tile keeps the rest) on lavapipe with
    validation and GPU-assisted validation (0 messages), then the GPU under the hang watcher.

- **DW-28 — F5 wired end to end: effect views, the effects worker, two-image rings, the scheduler,
  the flat mode** (`04c` C8; render's DR-80 slices and its agreed compose line; the World's W-78).
  `stage/spatial/effect.rs`, `gpu/world/effect.rs`.
  - **Showing an effect.** `Stage::show_effect(view, item, source, cadence)` (and
    `set_effect_source`, `hide_effect`, `effects_probe`; `WorldCtl::ShowEffect`, `EffectSource`,
    `HideEffect`, `Effects`) gives `EffectStats` (the program's state and diagnostics with lines,
    images, slices, tiles, GPU time, size, resolution and rate). A `world-effects` worker checks a
    program and makes its pipeline (W-76, W-77, W-78; never on the Stage thread; the null host checks
    only), and makes rings; programs are shared by their text's hash; an edited program is a
    candidate that replaces the shown one only once Ready (R33).
  - **Rings.** Two images in the `over` format, mapped and given their pages on the worker
    (DW-26's reason), placed in the scene's texture array as they land; the first asked when the
    program lands, at the size the view's last compose found (an output at rest composes nothing:
    asking it only at a compose stalled the first image on the GPU). A new size (the item's box at
    the view's scale × the resolution step; flat ≤ 2,048, a face in 3D ≤ 1,024 a side, ≤ 4 Mpx) asks
    a new ring once it has held 150 ms and differs by 25 %; its first image swaps in, then the old
    ring retires.
  - **The scheduler.** Candidates are the effect views in view (their row among the view's visible
    rows), program ready, ring there, with an image under way or due; sorted by visible area × time
    since their last image. One slice takes tiles in that order while its worst case stays within
    2 ms **and within the room before every output's next frame**, and its estimate within the
    budget: a bucket refilled at 25 % of the fastest effect output's period, at most one period's
    worth held (a full bucket lets one tile past it). At most one slice is in flight. It goes right
    after a frame's submission (the compose line) or alone at a turn when no output's latch comes
    within 3 ms; held back by the budget or the room, it asks a wake (`request_wake`) so an output at
    rest still gets it. Estimates come from measured ns a pixel (a rise followed at once, a fall
    slowly); the slice's estimate goes into the GPU queue model (`submitted`, `completed` when
    `slice_done` answers).
  - **Never delaying a frame (the rule).** The room is, over every output, its next frame's vblank —
    the armed one; after a pending flip the one after; idle, the first a frame armed now gets — less
    that frame's GPU estimate and the safety margin, less when the queue frees. The slice's *worst
    case*, not only its estimate, must fit: a slice can never push a frame past its vblank.
  - **Paced to frames.** A moving effect draws at most one image per frame of its view (found on the
    GPU: without it a cheap effect drew images back to back up to the budget, none of them seen); its
    image's time is the vblank of the frame expected to show it. A program that never reads its time,
    or a frozen cadence, draws one image (again for a new program or ring): no work at rest.
  - **Recording a slice.** Per image: its start (`UNDEFINED` → attachment, after the frames earlier
    on the queue that sampled it as the front), one rendering instance over its tiles' bounding box
    with a scissor and a three-vertex draw per tile (the box's other pixels loaded and kept), its
    finish (→ shader read) with the image's last tile. The finished image swaps in when its slice
    completes: the surface slot names it, the item is damaged.
  - **The flat mode.** A Surface prim at the item's row over its box (DW-11's mechanism: the draw
    list's `stage_row` through `flat_prims`), in a flat view and on a face in 3D.
  - **Resolution and rate (C8's rule).** An image that took more than two slices and two of its
    periods, twice in a row, steps the view down: resolution 1 → 0.75 → 0.5 → 0.35, then 60 → 30 →
    15 Hz; 120 images in a row of one slice each step it back up.
  - **Found on the GPU:** the worst-case model (U13 and a pixel's write) was below the measured time
    of small slices (one 200 × 100 tile: 9–67 µs against 13–14 µs): a slice's image start, rendering
    instance and timestamps cost a fixed part the model lacks. Counted (`over_worst`); the next step
    calibrates those parts at the lowest clock.
  - Tests: `stage::spatial::effect` units (a slice within its worst case and its room, tiles in
    candidate order; the budget at 25 %; image sizes), `spatial_effect_null` (the check off the Stage
    thread, findings with lines, a failed edit leaves the shown program, a still program known, no
    slice without a device, a hidden effect goes), `world_gpu`
    `an_effect_on_a_card_draws_its_image_and_rests_unless_it_moves` (shade at the card's centre and
    edge, nothing past the card, one image and no slice at rest, a moving edit's images each a slice
    within its worst case) and the in-crate tile test through the ring's start and finish: lavapipe
    with validation and GPU-assisted validation (only naga's 10684), then the GPU under the hang
    watcher (no hang).
  - **Gaps:** diagnostics reach the caller's statistics, not yet the Program's editor (a wire event,
    shell's); albedo and volume; a deform job; a calibration per device.

- **DW-29 — An effect slice's parts calibrated at the GPU's lowest clock** (DW-27's next step;
  the World's W-79). `gpu::world::effect::tests::measure_cost_at_the_lowest_clock`: rounds of four
  renders, each after the GPU idled 400 ms, timed by timestamps around the image's start, tiles and
  finish, the requested clock read before and the actual after — one 1-pixel tile (an image's fixed
  part), 64 of them in one rendering instance (a tile's), a light program over 1024² (a pixel's), a
  3,208-operation program's 256² tile (U13).
  - **Measured** (26 November 22:07–22:09, the lock held, quiet after 93 s, three runs of six rounds;
    `bins/stage-lib-dw28` from a clean snapshot of 043f6365; hang watcher armed: no hang;
    `crates/world/scripts/measure-effects.sh`, results in `target/next-world/measure/effect-cal-1126/`).
    Renders that started at 100 MHz, the GPU's floor: an image's fixed part 59–62 µs (18–38 µs at
    350 MHz); 64 one-pixel tiles 182–189 µs, so a tile 2.0–3.0 µs; the light program over 1024²
    927 µs, so a pixel 0.80 ns; the heavy tile 1,527–2,139 µs, so **U13 6.9–10.2 × 10⁻³ ns** (at
    350 MHz 606–819 µs; at 1,250 MHz 245 µs, U13 1.1 × 10⁻³).
  - **Reading.** DW-27's stand-in (U13 = 7 × 10⁻³ alone) let that 256² tile take 2.14 ms at 100 MHz:
    past the 2 ms bound. The bound is now `ns_per_draw` per image a slice draws into + `ns_per_tile`
    per tile + each pixel's `ns_per_px` + its program's operations × U13, all at the lowest clock,
    rounded up: `TileCost::INTEL_TGL_GT2` = 65 µs, 3 µs, 0.85 ns, 1.05 × 10⁻² ns, chosen by the
    device's name (`LINCE_STAGE_EFFECT_COST` for measurements); a device never measured takes it
    half again. The heavy program's tile becomes 240² (1.99 ms at its worst). A slice's measured
    time teaches its program's ns a pixel beyond those fixed parts.
  - On the GPU after it (`world_gpu` `an_effect_on_a_card…`, the hang watcher armed): no slice past
    its worst case (`over_worst` 0; before, all of them), the largest worst case 88 µs against 27 µs
    measured.

- **DW-30 — F5 measured in H2 and in a flat view; balanced tiles** (DW-28, DW-29; the World's
  W-80). The proof's effect scenarios: `h2-fly` with `LINCE_PROOF_EFFECTS=<n>` (an effect on n of
  H2's faces, `LINCE_PROOF_EFFECT_OPS` operations a pixel) and `flat-splats` with
  `LINCE_PROOF_SCENE=effects` (four 480 × 270 cards with effects, the view still then panned);
  `crates/world/scripts/measure-effects.sh` and `summarize-effects.py`. Every run with the hang
  watcher: no hang.
  - **Measured** (26 November 22:32–22:43, three runs each interleaved, quiet: capped rustc in the
    idle slice, load 3.8 → 2.5, package 76 °C, GPU 8 % busy with the desktop; `bins/stage-proof-dw29b`
    from a clean snapshot of 0624465b; `target/next-world/measure/effects-1126/`): H2 flown by input
    for 30 s with no effect / an effect on 4 faces of 314 operations / of 3,014: on time 99.67 %
    [99.33–99.83] / [99.56–99.78] / [99.56–99.78], late 3 / 3 / 3, longest run of misses 1 (2 once
    in each), GPU p99 10.50 / 10.55 / 10.32 ms — effects cost H2 no frame; their slices 0.13 / 0.27 ms
    on the GPU, the largest 0.61 / 1.24 ms against worst cases of at most 1.12 / 1.99 ms, none past
    its worst case; 0.4 / 2.9 % of the GPU; 27 images a second each (the faces in view about half the
    flight). Four cards of 314 operations in the flat view: on time 99.67 % still and panned, late 1,
    longest run 1, each 59.9 images a second, a slice 0.20–0.23 ms (largest 1.00 against 1.84 ms).
  - **Found:** with 3,014 operations, 116 [55–133] small slices took longer than their worst case
    in 10 s: 243² tiles left 237 × 27 edge strips, which keep most of the GPU's units idle and take
    about as long as a full tile. **Rule:** balanced tiles and a tile counted as at least `min_px`
    pixels (W-80); `effect::fits` refuses a program whose smallest slice could not fit; a slice held
    back for room retries 4 ms later, doubling to 64 ms (no busy wake while a heavy view yields).
  - **After** (23:09–23:12, three runs each, quiet, load 10 → 4.4 from builds before the hold,
    package 79–80 °C; `bins/stage-proof-dw30` from a clean snapshot of c56f8c9e;
    `target/next-world/measure/effects-dw30-1126/`): the 3,014-operation cards — **none past its worst
    case** (116 before), on time 99.00 % [98.67–99.33] still and 99.17 % panned, late 3 / 2, longest
    run 1; 42–44 images a second each (30 before), a slice 0.29–0.32 ms, the largest 0.99 ms against
    1.12 ms; 21 % of the GPU, the budget holding the rest back. The 314-operation cards unchanged:
    99.33 % still, 99.67 % panned, 59.8 images a second each.
  - **Reading.** The worst case at the lowest clock makes a dear program's slices small (one
    240 × 135 tile, 1.12 ms at worst, 0.3 ms as it runs): 4 slices an image, 670 a second for four
    such cards, each its own submission and wake. A worst case scaled by the clock a slice starts at
    (DW-22's reading) would allow larger slices, but the bound would then hold only while the clock
    holds: not taken.

- **DW-31 — F5's albedo mode: an effect as a world material** (`04c` C8 "Albedo"; the World's
  W-81). `Stage::show_effect_on_material(world, material, source, cadence)` /
  `hide_material_effect`: `shade` is evaluated in the meshes' texture space into a ring of two 512²
  images (× the resolution step), sampled through sRGB views (the world's lighting is linear), and
  the world pass draws the material with the engine's own shader, the ring's front image its base
  colour. The slices, scheduler and budget are DW-28's; a material is in demand while a spatial view
  shows its world, and its images are paced by that view's frames.
  - **The world's texture slots.** Two of the World's 64 slots (binding 7 of its set, the empty view
    until now: no model texture is decoded, W-50) are reserved for the ring when it lands, and each
    names its image once that image was first finished: the binding has no partially-bound flag, so
    every view it names must be shader-readable whenever a frame runs (found under validation: a
    fresh ring's images named at once were `UNDEFINED`, VUID-vkCmdDraw-None-09600). Naming a slot
    makes the World's two sets again over the same buffers (`WorldBuffers::set_textures`, the old
    pools retired past their frames; the slots are kept for its later sets and applied when its
    buffers land); both slots named, a swap is only the material's texture index (W-81), a table
    write the next frame uploads.
  - **Every slice leaves an image shader-readable,** its last tile or not, and the next slice
    starts from there (keeping its tiles) — for every mode, so no set ever names an image a frame
    could find mid-draw.
  - Tests: `world_gpu` `an_albedo_effect_colours_a_world_material` (an unlit box whose material is
    `shade(uv) = (uv.x, 0.25, 0.75)` shows that colour at its face's centre; one slice, 78 µs on the
    GPU against a worst case of 322 µs) and the whole `world_gpu` and `spatial_gpu` suites on lavapipe
    with validation and GPU-assisted validation (only naga's 10684) and on the GPU under the hang
    watcher.
  - **Gaps:** the albedo ring's size is fixed (not the material's projected size); a deform job for
    procedural vertices; volume.
