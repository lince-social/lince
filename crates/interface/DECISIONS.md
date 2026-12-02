# Decisions taken while building the program: `lince-interface` and `lince-journal`

The Program workstream of the direct build (`.agents/reports/interface-architecture/05-staged-plan.md`,
"Execution from 24 November"; shared rules in `07-workstreams.md`). The design is `04*`, and the
`02*` files where `04*` keeps them by reference; `05*` are worked examples of it. Every place where
the code departs from the design, fills a gap it leaves, or chooses between readings is listed here
with its reason.

Entries are marked **gap** (the design does not cover it), **deviation** (done differently from what
it says), **interim** (stands in until another workstream's part exists), **reading** (a choice
between possible readings), **addition** (something the design does not ask for, added because a
requirement needs it).

## The saved scene (`crates/scene`, `crates/journal`)

- **J-01 — The saved-scene model is its own crate, `lince-scene`** (deviation from `05x`, decided by
  the coordinator). `05x` puts scene operations in `journal`, but the Stage, which emits most of
  them, may not depend on a crate that opens files (I1). `lince-scene` holds the ids, the model,
  the ops with their inverses and the undo history: pure data, no I/O, one small dependency
  (`getrandom`, for ids). `lince-journal` holds the encoding, the files, recovery and the thread,
  and depends on it. The undo history moved too, because the Stage keeps the receipts (`02f`
  §15); its byte accounting uses an estimate of each op's size instead of the encoding.

- **J-02 — A position is an integer cell of 2²⁰ units and an `f64` offset** (reading). The brief
  for this round says "a cell and an offset in f64 world units"; the design's
  `WorldPos { sector: [i64; 3], p: [f64; 3] }` has a sector of 2²⁰ units (`02e` §11.2, "room for
  the roadmap"). `WorldPos { cell, offset }` is that, with offsets normalised into `[0, 2²⁰)` by
  `from_units` and stored bit for bit. The GPU's 64-unit cell (`RootGpu`) is derived at upload and
  never saved. A saved position is the centre of the item's box; z is its elevation in 3D.

- **J-03 — A 3D pose is the position (with its z) and an optional orientation** (reading).
  `02a` has `Authored.pose3d: Option<Pose3d>` without fields; `02c` §6.2 says "authored 3D pose
  (elevation, rotation), default upright at authored xy". So flat and 3D share x and y, z is the
  elevation, and `orientation: None` means upright.

- **J-04 — The stacking order is a list per workspace, changed by one op** (gap). The design lists
  "z" among the fields of `PlacementSet` without saying what z is. A rank per item needs a
  renumbering op whenever ranks collide; a list with "directly above X" positions gives exact
  inverses. `Stack { pid, workspace, at }` raises, lowers, restacks and moves an item to another
  workspace (at a given place in that order) in one op, so every inverse is one op too.

- **J-05 — Arrangement state is replaced whole** (gap). The design's `Tile { workspace, op: TileOp }`
  leaves `TileOp` unspecified; such ops would mirror every command of the arrangement model. One
  `SetWorkspace(Arrangement)` with the whole state (`02c` §6.1 `TileState`: mode, gap, columns with
  tiles, strip scroll, zoom, focus, saved camera, width presets) is a few hundred bytes at human
  rates and has an exact inverse. Per-item tiling states — floating, minimised, maximised,
  fullscreen, windowed fullscreen, scratch — are placement flags, as in `02a` `PlFlags`.

- **J-06 — An Area's geometry is typed; its behaviour is settings** (reading). Shape, reach, depth,
  the right-edge rule and enabled are typed: the Stage, the physics thread and Content all read
  them. Forces, sorting, scale, immunity, graph layout, Record rules, the Protein and the sound are
  settings keyed by the Area's id, each read by the thread that runs it (`05z` §1). The Dynamics
  workstream owns the physics schema; settings let it change without a journal format change.

- **J-07 — Settings are `(owner, key) → Value`; removing an entity removes the settings it owns**
  (gap). Otherwise every removed card would leave its settings behind forever. The inverse of a
  removal restores them; the inverse of an add restores settings the id held before.

- **J-08 — A placement's summary is saved** (reading). Title, colours and icon (`02a` `Summary`)
  are saved so that the first frame after a start draws every item as a labelled box at its place
  before any query answers (`05r` §11). Summary ops are coalesced like camera ops: only the newest
  per item among what the journal drains at once (`05n` §2 names cameras; summaries change while
  typing a title and are equally replaceable).

- **J-09 — A batch is recovered whole or not at all** (addition). `02f` gives each entry an undo
  group but does not say what recovery does with half a user action. The last entry of every batch
  carries an end mark; recovery applies a batch only when its end is read. A move of 300 items is
  all or nothing after a crash.

- **J-10 — Inverses carry the state they expect; the owner of the live scene keeps the receipts**
  (reading of R20 and of `02f` §15, "the Stage keeps ≤ 16 UndoReceipts"). `Scene::apply` returns
  the guarded inverse of every op. `UndoHistory` keeps at most 16 receipts and 16 MiB, checks each
  inverse op just before applying it (so two changes to one field in one action undo in order), and
  reports the ones whose fields changed since as conflicts, leaving them alone. The `SceneState`
  trait lets the Stage check against its own tables. Undo history does not survive a restart: the
  design does not ask for it (gap).

- **J-11 — Ops the journal's copy refuses are not written** (gap). Each op is applied to the shadow
  first; one that does not apply means the sender's state and the saved state disagree (a bug in
  the sender). It is reported (`Event::Rejected`) and not appended, so replay never fails for that
  reason.

- **J-12 — The commit waits 20 ms, less when syncs are slow** (reading). "`fdatasync` within 50 ms
  of the first unsynced op" leaves the length of the sync itself open. The journal waits 20 ms to
  gather a burst into one sync, shortened to 50 ms − 1.5 × the slowest of the last 16 syncs, so an
  entry is durable within 50 ms of reaching the journal when the disk allows it. Entries are
  appended (`write`) as they arrive, so a crash of the process loses only what has not reached the
  journal thread; the 50 ms bound is for a crash of the machine. Measured on this machine with the
  disk saturated by parallel builds (pressure "full" about 60 %): syncs average 26 ms and reach
  885 ms, so no design keeps 50 ms then; the stats record the time to durable for every sync.

- **J-13 — The journal thread never waits for the disk** (deviation). The design has the journal
  thread sync, serialise and write snapshots itself. The kill test showed why it must not: with the
  disk saturated, the thread sat in `fdatasync` (and in the `fsync` of a new segment) for hundreds
  of milliseconds while batches piled up in its queue, and a killed process lost batches 129 and
  280 ms old. Now the thread only applies, encodes and `write`s. `fdatasync` runs on a syncer
  thread over a shared handle of the segment while appends continue; a new segment's header and
  its name in the directory become durable with its first sync; a snapshot is encoded from a copy
  of the shadow and written, renamed and synced by a writer thread, which also removes the files a
  durable snapshot made unnecessary. Each snapshot starts a new segment, so dropping covered
  entries is deleting files. The previous snapshot and the segments after it are kept ("archive
  the previous"), so when the newest snapshot is unreadable recovery falls back to it without
  losing anything. After the change the kill test loses at most 0.12 ms.

- **J-14 — Sequence numbers are never reused** (gap). After a crash the next segment starts above
  every entry found in any file, including entries of an unfinished batch that recovery dropped;
  otherwise a later recovery would find two entries with one number.

- **J-15 — What an ordinary crash leaves is not a notice** (reading). A torn last write, a dropped
  unfinished batch, and a new segment that never had its first sync (nothing but a partial header,
  or junk with no whole entry after it) are reported as `torn_tail`; the user is not told. Damage
  elsewhere — a skipped region, missing entries, an unreadable snapshot or record, a damaged
  segment header with entries after it (they are read anyway), an op of a newer version — is a
  notice ("skipped with a notice", `05h` §1).

- **J-16 — A lost workspace record does not lose its items** (addition). When a snapshot's
  workspace record is unreadable, its items are kept on a recreated "Recovered" workspace.

- **J-17 — One wait-free queue per sender** (reading). The design's mailbox is single-producer;
  the journal has at least two producers (Stage, Content). Each sender gets its own ring (`rtrb`)
  and wakes the journal with an unpark; no lock is shared with an interaction thread. A full ring
  keeps the batch with the sender, first in line (`pump` once per turn); a dropped sender hands its
  waiting batches over for at most 2 s.

- **J-18 — The journal directory is locked** (addition). A second journal on the same directory is
  refused (`flock`), so two programs can never write one scene.

- **J-19 — A hand-written encoding** (reading). LEB128 integers, raw float bits, 16-byte ids,
  one-byte tags never reused; an unknown tag skips that one entry with a notice (`02f` §15.6). It
  keeps the file format the journal's own and does not need serde derives on types that may move
  to `wire`.

- **J-21 — The Stage hands batches to a `BatchSink`** (reading of I1, asked by the coordinator).
  `lince_scene::BatchSink { push, pump }` is the journal's sender seen through a trait: the Stage
  holds a `Box<dyn BatchSink>` and pumps it once per turn, and never names the journal crate.
  `VecSink` keeps batches in memory for tests and for running without a journal.

- **J-20 — Checks** (record). 45 tests (journal 30, scene 15). The crash test drives the state
  machine in simulated time against a disk model that keeps only synced bytes plus any prefix of
  the rest, sometimes with garbage, and may lose files whose name was never synced: 250 trials × 3
  lives, syncs that take up to 20 ms, snapshots written, half-written and pruned; every recovered
  scene is a prefix of the batches, includes every batch older than 50 ms at the crash, and raises
  no notice; a crash of the process alone loses nothing. A second test kills a real process nine
  times while it saves (worst loss 0.12 ms, debug build, load average 7–15). Others: every inverse restores the scene exactly (over 5,000
  random ops that apply), random undo back to the start, codec round trips and truncation, bit rot survived and
  reported, fallback to the previous snapshot, unknown ops skipped, slow syncs shorten the delay.

- **J-25 — A placement moves to another workspace with `Stack`; what may not move is
  `Scene::can_move`** (round 9, item 4; shell's "move item to workspace N"). `SceneOp::Stack {
  pid, workspace, at }` naming another workspace moves the placement there, at the top, the bottom
  or directly above a placement of the destination; its inverse puts it back in the old workspace
  directly above the placement that was below it (at the bottom when none was), so an undo
  restores the old stacking position. The op and its codec tag are the first round's. What is new
  is what a user's move may not break, `Scene::can_move(pid, to)`, which the command asks before
  it moves: a card an Area derives moves only to its Area's workspace; an Area with saved cards
  stays with them (not yet: moving them together); a room's member stays in the room's
  workspace; a placement in a reveal relation stays with its partner (moving a trigger and what it
  reveals together is not done yet); a placement naming a material (`3d.material`) stays where
  the material is; a light moves only to a workspace with room for it (8 lights, 2 with a
  shadow). Groups are not a workspace's (`Group` has none): a grouped placement may move alone.
  **The op itself does not refuse these** (deviation from checking everything in `apply`, J-11):
  the scene does not hold these ties as invariants elsewhere (a card, a reveal or a material in
  another workspace can be reached, from older files or other paths), so a refusing `Stack` would
  make the inverse of a move that mended such a state fail — an undo or a journal replay must
  always apply. Checks: scene tests (a move from the middle of a stacking order and its undo,
  above a destination member only, each refusal of `can_move`, the op still applying and undoing
  where `can_move` refuses; the random ops' inverses).

## The program (`crates/interface`)

- **J-22 — The user's changes to derived cards are saved, keyed by owner and row** (`05y` §3; the
  saving rule). A card an Area derives from its result is not a placement of the saved scene. When
  the user changes one (moves and pins it, resizes it, turns or restacks it) the change is saved as
  a placement whose content is `Member { owner, key, record }`: the owner's id and the row's key in
  its result (the backend's fixed key of the Record's uid, transport D3.3), with the Record's uid
  for reading. A placement keeps all the ways the user can change a card (position, natural size,
  orientation, pin, flags, stacking) and its ops and undo apply as to any placement. There is at
  most one override per (owner, row key) and its owner exists; an owner goes only after its
  overrides (`InUse`). `Scene::member(owner, key)` and `members_of(owner)` look them up; the codec
  gives the content tag 9.

- **J-23 — Any placement can be pinned, shown by a rule and layered** (`05u` #38: no separate
  class of interface elements; the Stage's `ScreenPin`, `Visible`, reveal and layer). A pin is
  `{ anchor, offset, scale }`: the point at fraction `anchor` of the box sits at fraction `anchor`
  of the usable rectangle plus `offset` logical px, the box its natural size times `scale`
  (anchor in [0, 1], offset finite, scale positive). Filling the usable rectangle or the output
  stays the `MAXIMISED` and `FULLSCREEN` flags. `Visibility` is `Always`, `EditMode`, `OnDemand`
  (whether it is shown now is not saved) or `Reveal { trigger, hide_ms }` by another placement,
  which then stays until what it reveals goes (`InUse`; `Scene::revealed_by`); a snapshot that
  lost a trigger shows the placement always, with a notice. `layer` (u8) orders whole layers, the
  stacking order applies inside one. The codec writes the new layout under new tags (placement
  field 11 for the pin, 12 visibility, 13 layer; op 17 for a whole placement; snapshot record 8)
  and still reads the first layout's tags (4, 5 and record 2), as shown always on layer 0 with a
  pin without offset. Checks: scene 17 tests, journal 31 (+1 ignored).

- **J-24 — A workspace's 3D world is typed records beside its placements** (the 3D workstream's
  field lists, `crates/world/HANDOFF.md` "For the Program: typed scene additions"; `lince_scene::spatial`).
  What the World is built from is saved typed, with the product's ranges checked on apply (an op
  out of range is refused, J-11): **materials** belong to a workspace (their own ids; at most 64,
  at most 16 with an asset texture; `SetMaterial` adds or replaces, `RemoveMaterial`; a material
  never moves to another workspace); a placement's **3D record** is keyed by the placement like an
  Area's and must fit its content — a light's for `Content::Light` (at most 8 a workspace, 2 with
  a shadow, maps 256, 512 or 1,024), a terrain effect's for a native placement of kind
  `terrain-effect` (its centre is the placement's canvas position), a model's or splat cloud's for
  `Content::Model` and `Content::Splat` (its asset the content's source, its pose the placement's
  position and orientation; scale in units a metre, an optional splat budget) — replaced whole or
  cleared by `SetSpatial`, removed with its placement (the inverse puts both back), and a content
  change it would no longer fit is refused; a workspace's **lighting** (ambient, exposure) is
  `SetLighting`, the World's defaults without one. Removing a workspace takes its materials and
  lighting (the inverse brings them back). The codec writes them under new tags (ops 18–21,
  snapshot records 9–11): older files read unchanged. A snapshot that lost a workspace or
  placement drops the records that named it, and the records past a workspace's limits (a shadow
  past the second is turned off), with a notice. Not yet: custom Castles carrying their items' 3D
  records. (The World built from them, with the setting `3d.material`: P-47.)

- **P-01 — The development data directory** (requirement of this round). Default
  `$XDG_DATA_HOME/lince-interface/dev` (or `--data DIR`, or `LINCE_INTERFACE_DATA`); the Cell's data in
  `cell/`, the scene journal in `scene/`. Before anything else, the program computes where
  today's Lince keeps the owner's data (today's resolver, `~/.config/lince`, a path — nothing is
  opened) and refuses a directory that is it, inside it, or contains it, as given and resolved.
  Then it sets the process-wide data directory override to `cell/` and checks that it took, so no
  code in the process can resolve the owner's directory afterwards.

- **P-02 — The development Cell stays on this machine** (gap). The Cell starts its peer services
  as in today's program. `LINCE_DISCOVERY_INTERNET=0` keeps it off relays (LAN discovery is off by
  default); the environment may only be changed before any thread exists, and `set_var` is unsafe
  in this edition, so the program restarts itself once with the variable set. Peer port 0 lets
  the system choose a free port, so the owner's running Cell keeps its own (6175).

- **P-03 — The adapter speaks Content's bus types** (interim until the `bus` crate of `05x`). Rows,
  patches, list operations, snapshots, deltas, groups, receipts and requests are the shapes
  Content's store takes in. Since the Backend boundary's revisioned changes landed (transport
  DECISIONS-BUS, d13378ff) the adapter is a translation between the session's messages and these
  types (P-05).

- **P-04 — Field ids are a fixed catalogue** (interim). `fields.rs` numbers the Record fields of
  today's Protein (head 1, body 2, quantity 3, kind 4, … links 16); a Record's uid is the row's
  Record id, not a field. Content takes the catalogue at start-up. The backend should name its
  fields itself; until then this table is the contract.

- **P-05 — The adapter translates the Cell's revisioned changes, on the Cell's runtime** (reading
  of `02b` §5.6; supersedes the first round's client-side diffing). One local session drives
  `watch`, `demand`, `acknowledge`, `resync` and `edit`, polling the engine's events and
  `Session::completion` beside Content's requests. Each subscription keeps the backend's own
  reference consumer (`nucleus::rows::Mirror`): it checks the chain (a gap is answered with
  `resync`, never applied) and names the Record of each patched row. Translation: keys pass
  through; rows become Record ids and field ids; `Insert` carries its row when the delta brought
  it; `Splice` passes through (Content keeps rows by key); a delta whose rows enter the window
  without an insertion (a demand change, a splice with new keys) goes to Content as a snapshot of
  the mirror, because Content's delta takes rows only with insertions. Content's demand becomes the
  backend's (`0..u32::MAX` is no window, no fields is every field); Content's acknowledgements
  (`BusEnds::acked`, any thread, never blocking) reach the adapter on a channel and the newest per
  subscription goes as `acknowledge`, whose answer may be the one catch-up delta (D7). Row
  revisions are the session's evaluation epochs (D3.7).

- **P-06 — List operations are the Cell's** (superseded). The first round computed them here
  (longest increasing subsequence, moves before the right neighbour); the Cell now does the same
  (D3.5) and the adapter passes them through.

- **P-07 — Edits through the adapter**: see P-17. The receipt's Record revision is 0 until the
  backend reports per-Record revisions.

- **P-08 — Fixtures go through the engine** (reading of `05o` §3). Records and links are made
  with the engine's actions, not written into the store, so facts, indexes and the live queries
  behave as they do for real edits. The relation view's 1,000 Records and the daily scene's 300
  carry a tag in their body (`[h1]`, `[daily]`) that their queries select with `text_contains`;
  links are of the kind `relates`, 2,000 among the 1,000 in 25 clusters with 80 % inside a
  cluster, so the force layout forms visible groups. The scene is written through the journal:
  two daily workspaces (30 native items of 13 kinds, 8 inactive Areas, a terminal and a GL
  program), and a graph workspace with physics on and one relation Area (its query, its card's
  fields, its graph layout), camera at zoom 0.164 for H3. The Area's 1,000 cards are derived from
  its result and not saved (J-22). Seeded; re-running keeps what is there.

- **P-09 — Text operations through the adapter** (interim). Content's sessions send byte splices
  (Content C-12). The adapter applies them in order to the field's text as it last saw it, saves
  the whole new text with `EditRecordText`, and answers with `Journaled` and `Synced` receipts for
  the last operation (a development Cell has no other replica, so "synced" means "nothing
  outstanding"). Operations already applied are skipped by sequence number. A save that fails
  sends no receipt: the field stays "Saving locally…" and warns after 10 s, which is true.
  Collaborative text is the backend boundary's (package D).

- **P-10 — The headless runs** (record). `headless` checks the adapter alone: the scene recovered
  from the journal, the Cell, the relation view's query live, edits through the engine (rename,
  quantity, create, delete, link), each answered by one delta; at the end a second subscription's
  fresh snapshot must equal what the deltas built, key for key and field for field, in a stand-in
  of Content's store. Quantity edits go as Content's `Mutate` through the adapter, so they are
  journaled (P-17) and their receipts counted. `e2e` runs the whole path: the adapter feeds
  Content's own bus ring (`bus_ring` on Content's wake) and takes Content's requests and
  acknowledgements; Content builds the relation view with the components (P-16); the real Stage on its
  null host draws it; the accessibility tree goes to the adapter thread without a platform side
  (P-20).

- **P-11 — The first window's interactions are scripted, through the Stage's input** (record).
  The window is the real Stage on its nested host inside the host compositor, with Content and
  the backend behind it. H3 goes through the Stage's pointer path (`StageCtl::Pointer`: hit
  testing, gestures by mode), so the measurement includes it: a left press on the background
  (a screen point over no card, found from the cards' saved boxes) and the pointer back and forth
  ±600 px at 750 px a second for four seconds (3,000 units at zoom 1); from zoom 0.164, 16 wheel
  steps in and 16 out over a background point at 120 ms (× 1.2 per step around the pointer,
  `05o` §3); at zoom 0.5 a right press on a card (the Stage's move) carried 425 px each way
  (a 1,200-unit diagonal) over four seconds at 120 Hz; two idle seconds. The camera is set
  between phases, untimed; then local echo (P-25). H1's held card goes through the Stage's
  pointer too, while the Stage's sweep pans the camera (P-27). The zoom is reported per wheel step too: from sending
  the step to the presentation of the first frame latched after it, and whether it met its
  vblank (frames come only per step, so frames over vblanks says nothing there). Each watchdog
  overrun is reported with its time after start and the phase it fell in. Every workload also
  runs back to back (`--back-to-back`: a headless output at 1000 Hz instead of the window, so
  frames follow each other at once and the interval between them is their cost; headroom is the
  display's period minus it). Latency is split into ours (latch to the flip: our CPU and GPU work
  and the swap) and the host's (flip to presentation: a nested host's own frame). Each phase is measured from the Stage's own frame records: frames, late frames
  and the longest run of them, Stage CPU and GPU time, latch to presented.

- **P-12 — The process's threads this round** (record against `05n` §1).

  | Thread | In `lince-interface` |
  | --- | --- |
  | `stage` | the real Stage: nested host in `window`, null host in `e2e` (stage D-60) |
  | `raster` | the Stage's raster worker |
  | `content` | Content's own loop over the wire rings and the backend bus |
  | `journal`, `journal-sync`, `journal-snapshot` | the saved scene (J-13) |
  | `backend` × 2 | the Cell's runtime; the adapter runs on it as a task (P-05) |
  | `dynamics` | the Dynamics thread; its worlds come from the Stage (the relation Area's graph arrangement, P-27) |
  | main | the program: start-up, scripted interactions, the run's record |

  Not yet: worlds made from the saved scene in general (one per shown workspace with physics on,
  its Areas and bodies from the placements; today only the relation view's world), the general
  worker lanes with demand tokens (`05n` §5; the Stage's raster worker is the only worker so
  far), a program watchdog over the Stage's and Content's heartbeats, priorities (`05n` §7).
  Since this table was written: `access` (P-20) and, with `--compositor`, the Compositor inside
  the `stage` thread (P-19).

- **P-13 — Ownership** (record). `crates/components` moved to the Content workstream on
  24 November; the program wires components into `lince-interface`.

- **P-14 — The window is measured with the frame path optimised and the backend not** (reading
  of "optimized build", `05o` §7, for a program that links the whole backend). A release build of
  `lince-interface` rebuilds the backend's ~600 crates optimised while the Backend workstream changes
  them under the shared target. The backend is not on the frame path: it answers once at the start
  and once per edit, never during pan, zoom or drag. `scripts/build-measure.sh` builds the
  development profile with the Stage, Content, wire, the text stack and the Vulkan binding at
  opt-level 3 without debug assertions, through `cargo --config` profile overrides (the root
  manifest is the coordinator's), leaving crates the backend shares alone so it is not rebuilt.
  Figures are labelled with this.

- **P-15 — H1 in the window: the physics thread and the arrows** (wiring of the Dynamics and
  Stage workstreams' interfaces). The links among the cards come from one query at start (the
  backend's `links` include; only links whose both ends are shown, R28) as pairs of placement
  rows. The Stage draws one edge primitive per link (its own edge set, one Stage style); with
  `--physics` the program starts the physics thread on the wire's Dynamics ends with a second
  command source of its own, and gives it world 0 (physics on), the relation Area's graph layout
  (the Dynamics workstream's defaults), one body per card at its row, and the links. The Stage
  marks the workspace's dynamics settled so the thread's `Awake` makes it sample poses. The H1
  drag is a held body (`Hold` at 120 Hz along the diagonal, then `Release`), as the Stage will
  send during a pointer drag. Only the shown workspace gets a world (hidden means no work).
  Superseded in the window by P-27.

- **P-16 — The components on the saved scene** (wiring of `lince-components`). Content installs the
  components once (`Components::install`). The relation view's Area is an item of its own, the bottom of its
  workspace, built by `Components::builder(Kind::ProteinArea(def))`; its definition comes from the
  saved settings (`area.protein` the query, `area.layout` the view, `area.card` the card's field
  list, default title, quantity and kind), each card property sized so the card fits its members'
  natural size (280 × 112 in the fixture: three clipped lines). Its members are the rows of its
  result, each a template card of the Area's definition bound to its Record (`items[..].record`),
  as the Area's own spawned members would be. The program subscribes for the Area (its
  subscription id, every field) before anything is built, so members have rows whether or not the
  Area item is shown; the Area finds the subscription open. A standalone Record placement gets
  `Kind::RecordCard`.

- **P-17 — Edits: journaled where the edit journal takes them** (reading of the Backend's D1).
  A scalar edit — quantity (an exact decimal; Content's U+2212 minus becomes `-`), start and due
  date (`YYYY-MM-DD` or none), slug — goes as `edit` with a fresh `op_` id: the session answers
  "saved locally" when the edit journal's flush returns, which becomes Content's
  `MutationJournaled`, and the applied result later from `Session::completion`, which becomes the
  `Mutation` receipt with its warnings or error. Titles and bodies still go through
  `EditRecordText`: a journaled text edit is a Loro update against the Record's text document,
  which the adapter does not hold yet (the session would have to open the Record's collaborative
  document; the Backend's D6). An Area's `Change` journals its quantity; concept and assignee
  changes are not supported by the backend's edit request yet, so they are refused, with a warning
  on the receipt when the quantity was saved. Creation and deletion are today's actions.

- **P-18 — A saved Area's query carries its arrangement** (gap: Content's subscribe has no
  arrangement, the backend's `watch` does). An `"arrange"` member of the query (groups on two axes,
  nearest date; the backend's `Arrange`) is split off and given to `watch`; the rest is the
  Protein. Content passes the query through unchanged, so a grouped Area is one saved string. When
  a snapshot or delta brings groups, the adapter sends Content the whole `Groups` from the mirror
  right after it: each axis's titles in order and every key's group index per axis (no group:
  `u32::MAX`); a result that stops being grouped sends empty groups.

- **P-19 — Other programs' windows** (the Compositor workstream's glue map, `04c` C7). With
  `window --compositor` (or `--program CMD`), the Compositor runs inside the Stage thread as the
  Stage's extension: its fd in the Stage's epoll set, dispatched at step 4, its events mapped to
  the Stage's surface calls (import on a buffer's first attach, dmabufs with their plane fds
  duplicated, shared memory through the Compositor's pread copy on the Stage's upload worker,
  single-pixel buffers as a 1 × 1 shared-memory buffer; each commit with the buffer's read fence,
  or with its explicit acquire and release points when the program uses linux-drm-syncobj (the
  Stage signals release points of buffers replaced before they applied);
  whole-window trees in the frame's own space, client-side shadows outside it), and the Stage's
  surface events back (release, frame done, presented with the output mapped to the
  Compositor's id, discarded). It listens on the first free `wayland-N` and offers the Stage's
  verified dmabuf formats and one output per Stage output. A new toplevel takes the saved Program
  placement of the shown workspace with its app id (once), else the next place in a row from the
  camera's centre, 900 × 600; it is configured to that size and activated. Input the Stage routes
  to a window (`program_input`, in the Stage's order) goes on the Compositor's seat: keys with the
  Stage's xkb masks (the Stage's keymap is handed to the Compositor whenever its serial changes;
  modifier masks on focus and on changes), pointer motion, buttons and the full axis frame at the
  surface under the point, keyboard focus as the Stage gives and takes it (Stage · shell's patch
  of 24 November). The Stage measures `local` from the origin of the tree's offsets
  (the placement box's top-left, settled with the Stage); root-surface coordinates are `local`
  minus the root surface's offset, which here is minus the frame's offset, so the glue adds the
  frame's offset back once — guarded by an end-to-end test: the real Stage on its null host, the
  Compositor in its loop, a real Wayland program whose frame sits at (26, 23) in its surface, a
  press on a known pixel arriving at the surface point under it. With `--xwayland` the Compositor starts Xwayland (from `PATH`)
  and programs the window starts get `DISPLAY` for it; X11 windows arrive as ordinary windows.
  Not yet: saving a new window's placement into the scene (through the Stage's `BatchSink`,
  P-22), starting the saved Programs' commands, popups' grabs and layer surfaces beyond the Compositor's
  defaults.

- **P-20 — The AccessKit adapter thread** (`05n` §1, `02f` §16). Content's per-turn updates
  (`BusEnds::access`) go to the `access` thread on a channel (never blocking Content). The thread
  keeps the whole tree — Content sends it whole once, and an assistive technology may start at
  any time, when AccessKit asks for all of it — pruning nodes no longer reachable when it builds a
  whole tree, and hands each update to AccessKit's Unix adapter, which does nothing while no
  client is active. If AccessKit asks before Content's first update, the next update it gets is
  the whole tree. Actions go from AccessKit's thread straight into Content's ring
  (`BusEnds::access_actions`, on Content's wake); Content resolves its node ids. The window's
  focus state is reported as focused (the host compositor's to tell). `e2e` runs the thread
  without the platform side and records the tree's size.

- **P-21 — Record ids are the backend's row keys** (supersedes the interned small numbers of
  P-05's first round). A Record's id in Content is `nucleus::rows::key_of(uid)`: the same in every
  process and every run, so state kept per Record (a card's accordion, `ViewStore`) can be saved by
  id, and the key of a Record's first row in any result is its id (membership in a keys-only
  result needs no row). The program keeps the uid of each id for edits; two uids with one key
  (about 2⁻⁶⁴ per pair) give the later one the next free number.

- **P-22 — The relation Area's members are placed by a stand-in for now** (gap, raised with
  `main`). The saving rule is the design's: derived cards are not saved, only the user's changes
  to them, keyed by (owner, row key) (J-22). Since stage 2bf79bbc an item is transparent to input
  where its hit map has no region (an Area's interior pans), and `Spawn` places a grid's or
  groups' cards, idempotent per (owner, row key), keeping members bound with `bind_member` where
  the user left them. The relation view's graph arrangement (with Dynamics) is not built in the
  Stage yet, so its Area's own item would spawn cards nobody places: until it is, the program
  places the relation view's cards itself, from one query of its result at start — a card with
  an override where the user left it; a fixture Record (slug `h1-NNNN`) in its cluster on the
  ring of radius 6,000, the layout the fixture's links cluster by; any other Record in a grid at
  the centre — and does not place the Area's item. Cards entering or leaving the result after the
  start are not placed or removed by the stand-in. Grid and grouped Areas can move onto `Spawn`.
  The ops of the user's gestures on placements — among them the op creating a derived card's
  `Member` on its first change — will be pushed by the Stage itself into the journal sender the
  program gives it as its `BatchSink` (J-21; agreed, in the Stage's next round), the program
  supplying each saved placement's id when it maps it and filling a Member's Record uid from the
  adapter's key → uid map if the Stage cannot know it. Superseded by P-27: the window and `e2e`
  run on the Stage's graph path, and the stand-in layout is gone.

- **P-23 — Drops on the canvas** (the Compositor's 1a0aac2f; `05d` §11). When a program starts a
  drag, the canvas accepts the best kind its offer can become — files and URIs, then images
  (PNG, JPEG, GIF, WebP), models (GLB, glTF), documents (PDF, EPUB), text — as a copy, and refuses
  the rest. A drop on the canvas is read on a worker through a pipe, never on the Stage thread, cut
  at the limit of its kind (64 KiB of URIs, 64 MiB of image, 128 MiB of model, 256 MiB of
  document, 16 KiB of text); the worker wakes the Stage's loop through a socket in its epoll set,
  and the next dispatch tells the dragging program the drop is finished. Not yet: routing the
  pointer to the drag while it runs (the Stage's drag mode), the placeholder ("Release to choose
  a Sand"), and making the item at the drop's place through Content — the data is counted and
  dropped until then.

- **P-24 — The window does not wait for the Cell** (`05h` §5). The saved scene is restored from
  the journal first (milliseconds); the Stage starts and draws it — the relation Area as a box
  until its content can be placed (P-22) — while the Cell opens on the program's thread. When the
  Cell has answered the relation view's query, the cards and their arrows go to the Stage thread
  through its extension (a channel and a socket in its epoll set: items are added on the Stage's
  own thread, between frames), then Content starts with them and fills them as rows arrive. The
  record has each step after process start: scene restored, Stage started, first frame, first
  frame showing the saved scene, Cell open, query answered, cards placed, snapshot sent, first
  live content. Derived cards are not saved (J-22), so before the Cell answers the relation view
  shows its Area and not its cards.

- **P-25 — Local echo is measured on its own** (`05o`: p95 ≤ 33.4 ms). Remote change latency (an
  edit through the backend reaching the frame, e2e's figure) is not local echo. In the window an
  echo card — one editable field bound to a Record's title — takes the keyboard by a press on
  it, then twenty keystrokes go 120 ms apart through the Stage's key path; each is measured from
  its sending to the presentation of the first frame latched after it, with whether that frame
  met its vblank. Content shows the text at once and saves it through the backend behind it.

- **P-26 — Capture through the Stage, nothing allowed by default** (the Stage's fd522760, the
  Compositor's f95d958b; `05u` #14). Capture clients are offered the Stage's capture formats.
  A frame a client asks for becomes a Stage capture: an output's picture (by the Stage's output
  index; what is not allowed for capture is left out) or one window by its root surface, into the
  client's dmabuf (imported on its first use) or shared memory (written by the Compositor's
  pool writer on the Stage's capture worker). Done and failed come back as the Compositor's
  capture answers; a cancelled frame and an ended session reach the Stage. No window and no
  native item is allowed for capture until a control says so; whether native items may appear in
  screen shares is a product setting, off until it exists. Not yet: the cursor in captures and
  transforms (always normal).

- **P-27 — The relation view through the Stage's graph path** (supersedes P-15 and P-22 in the
  window; asked by `main`). The window declares the saved relation Area to Content as a Protein
  Area (`Components::declare`): Content holds its query and arranges it as a graph; the Stage makes the
  workspace's Dynamics world from that arrangement, spawns each result row as a card hidden until
  Dynamics has settled it (`AfterPhysics`, 120 ticks), shows it where that step left it, and the
  layout runs on; the links (the `links` include, R28) become Content's edge set and the bodies'
  links. The program no longer queries the result, places cards or makes a world. It starts the
  Dynamics thread on the wire's ends (the Stage's shutdown stops it); places the Area's item with
  its persistent id, and the Area's saved members, bound with `bind_member` before their rows
  arrive (pinned where the user left them, R27); and gives the Stage the journal's sender as its
  sink with the workspace's id (J-21). The sink fills a new member's Record uid from the adapter's
  key → uid map; a saved program window gets its placement's id when it maps. In a graph layout a
  dragged card is held, released into the layout and not saved (the Stage's DS-11).
  H1's held card goes through the Stage's pointer: a right press on the card where it is now,
  then the pointer moved so the card follows a 1,200-unit diagonal while the Stage's sweep pans
  the camera 3,000 units. H3's points come from the cards' boxes as the Stage holds them
  (`ItemBox` over its items), read again before each phase since the layout moves cards. Time to
  rest is recorded: the Stage's view of Dynamics (a settled snapshot) sampled every 2 ms, at rest
  once held for 0.5 s, after the cards show and after each release; the scripts wait for rest
  for at most 40 s. The echo card moved below the Area (y 10,400), where no graph card goes. A
  run checks that the Area did not move (a press that missed its card would move it, and the
  Stage would save that).
  `e2e` runs the same path on the null host with Dynamics: it checks that the Area's cards are
  drawn with their text, then edits the result's first Record through the backend, shown on a
  card of its own below the Area, and times each edit to the frame that shows it.

  At the overview no card is built; since the Stage's DS-28 an item without a hit map is hit over
  its box, so H1's card is picked up by the pointer there too (the record says whether it was).
  Each phase also carries the Stage's
  per-input latency trace (DS-24: device to Stage, Content's round trip, wait for the latch,
  compose, submit to flip; and how many inputs lost a whole period between submit and flip), and
  the frames whose Stage work took over 8 ms, split into build, record and submit.

- **P-28 — Thread priorities: the frontend above the backend** (`05n` §7; the owner's priority).
  The process asks once whether raising is granted (the main thread asks for nice −10 and goes
  back). Granted: the Stage at −10, Content and Dynamics at −5, the backend normal, as `05n` §7
  ranks them. Refused (this machine: no `CAP_SYS_NICE`, nice limit 0, no RealtimeKit), the
  design's fallback: the frontend stays normal and every backend thread goes to +10. The values
  count from the nice value the process started with: an agent's session starts it at 5 (so
  the measured program runs at 5 while the owner's Lince runs at 0), the backend then at 15. The backend
  is opened on a thread that lowers itself first, so every thread the Cell starts inherits it,
  and the runtime's threads lower themselves as they start. Dynamics is a library's thread and is
  set by name. The run's record lists every thread's nice value. Measured with `--backend-load
  N` (N tasks running the relation view's query again and again) with the priorities off and on
  (`--no-priorities`). Lowering our own backend cannot help against another process's load (a
  build): only a grant to raise the Stage can, which is the owner's to give (a nice limit for the
  user, `CAP_SYS_NICE` on the binary, or RealtimeKit for `SCHED_RR`). Measured on the 25th (H3,
  3 runs each, interleaved): with 6 busy backend tasks no difference; with 12 (the backend tops
  out at its 4 SQLite workers, so the CPUs never saturate) lost periods 0.26% → 0.10%, frame
  interval p99 28–31 ms → 20 ms, local echo max 36 → 21 ms, overruns 2 → 0.

- **P-29 — The measured program runs in a scope of its own** (asked by `main` after Stage ·
  shell's reading of the graph-path stalls: long units with little CPU, the machine swapping,
  IO pressure near half). `scripts/window.sh` launches lince-interface with `systemd-run --user
  --scope --collect -p MemorySwapMax=0 -p MemoryLow=1G -p CPUWeight=1000`: its pages stay out of
  swap, 1 GB of its memory is kept from reclaim, and it outweighs builds (whose guard gives them
  CPUWeight 10) for CPU. It needs no root (the user manager delegates cpu, io and memory);
  IOWeight does nothing with this disk's scheduler. Each run records the scope as the system
  applied it, the program's nice value, and the machine's pages swapped in and out and major
  faults over the run. The same launch is a candidate for the product's own session. Each
  overrun in the record carries the Stage's stall instrument (DS-30): time on the CPU, waiting to
  run and blocked, major faults, and the thread's states as the watchdog saw them. Measured: the
  graph path's compose stalls of the unlocked smoke runs (0.6–1.9 s while the machine swapped)
  did not recur under the lock in the scope (H3's zoom phase: 0 late, p95 24 ms per step).

- **P-30 — The workload scenarios on the real program** (division agreed with `main`: render
  owns the synthetic suite in the Stage's proof binary; the program runs the same kinds of
  scenario where lince-interface has them). H3's idle phase now lasts five seconds after the layout
  rests and records the process's CPU time and wakeups per second (voluntary context switches,
  `/proc/self/task/*/schedstat` and `status`), by thread; the program's own rest watch, which
  samples every 2 ms, is reported apart and left out of the totals. Typing while the canvas
  moves: after local echo, twenty more keystrokes into the same field while the Stage's sweep
  carries the camera ±200 units at 400 units a second; with frames every vblank the frame that
  shows a keystroke is the one covering its input, so the figure is the Stage's per-input trace
  (class Key of that phase), not the first frame after the key. Not yet: a text-heavy view.

- **P-31 — The default elements: seeded once per workspace, restored before the first frame**
  (`05u` #38, `05ac`; the Elements workstream's `Workspace::defaults`, EL-02, EL-30). A workspace
  gets its default elements — the corner mark, the toolbar it reveals, the edit panel, the
  palette, the deletion dialog, the tooltip, the tutorial's card and Overview — as ordinary
  placements of the saved scene, `Content::Native { kind: "workspace.<kind>" }`, in one batch
  (undo group 0: not a user's action) with the workspace setting `elements.seeded`: a workspace
  without the setting is seeded when the program opens it, one with it never again, so a default
  the user removed stays removed and a workspace saved before the defaults existed gets them
  once. Each takes its default's layer and visibility (`Always`, `EditMode`, `OnDemand`, or
  `Reveal` naming its trigger's persistent id: the toolbar by the corner mark, 1 s); a pinned
  default its pin and natural size; a filling one the `MAXIMISED` (usable rectangle) or
  `FULLSCREEN` (output) flag and a pin at the top-left, where it stays at its natural size
  (640 × 480) if the user lets it stop filling; the tooltip neither (the Stage places it at its
  control when it shows). Their summary colour is transparent: an element is drawn by its rows,
  never as a placeholder box. The seed goes through the Stage's own journal queue before the
  Stage takes it, so the journal has the elements before any change to them.
  Restoring: on the Stage's thread before its first frame each saved element becomes an item of
  the canvas workspace with its persistent id (the Stage saves its moves: a pinned element's new
  pin, J-23), then is pinned, made to fill, layered and given its rule with the Stage's own
  calls (`set_item_pin`, `set_item_fill`, `set_layer`, `set_visible`, `set_reveal`); a reveal
  whose trigger is gone shows the element always. Content declares each one's builder
  (`Workspace::install`, `declare`: built as soon as it shows). The scene's rule, not the
  defaults' list, is what is restored: a moved or restyled default comes back as the user left
  it. Removing one is the user's path for any element: a selection (Ctrl + right click, or a press
  on its body in edit mode; the Stage's DS-35), `Delete`, the default deletion dialog; its
  confirmed `Op::DeleteItems` (and `Op::RemoveItem`) is carried out at the end of the Content turn
  (`World::on_turn_end`) as `World::remove`, after letting go of what the items held (a
  terminal's session); the Stage hides the placements for good and saves the removal itself, one
  undo group, the revealed toolbar of a removed trigger saved as shown always first (DS-36). The
  Program saves nothing of it; the seeded flag keeps a removed default removed. Checks: a
  null-Stage test places the seeded defaults, reveals the toolbar from the corner mark, carries
  it with the Stage's move (a right press on its Edit toggle: the toolbar is transparent between
  its controls, so a press there reaches what lies under it), receives the one
  batch with its pin, applies it and restores it in a second Stage where it was left; unit tests
  for seeding once, removals staying removed and the trigger rule. The corner mark lies under
  the toolbar it reveals (both bottom-left, same layer, the toolbar above): once the toolbar
  shows (and it stays shown in edit mode), a press there reaches the toolbar, so the corner mark
  can be moved only once the toolbar is off it (the Elements workstream's layout).

- **P-32 — Content and the Cell start with the window** (`05h` §5; supersedes the order of P-24).
  The Cell opens on a thread of its own as soon as the saved scene is read, while the Stage and
  Content start; Content starts as soon as the Stage has granted it, with the components, the default
  elements and the relation Area declared. Its requests for the backend (the Area's query) wait
  in a holder until the adapter runs and then go first, in order; acknowledgements before the
  adapter are dropped (there is nothing to acknowledge). The default elements are therefore live
  within Content's first turns, not after the Cell. The record adds `content_started_ms` and
  `elements_live_ms`: the first time the corner mark has a hit map from a Content turn that the
  last flipped frame contained.

- **P-33 — Terminals start their programs through the Backend's terminal module** (the Backend's
  fd985485; `05b` §8). Where the program installs the components, the sessions' on-open hook hands
  each new session's `SessionIo` to `adapter::terminal::start` with the session's grid, normal
  thread priority (`05n` §7) and `WAYLAND_DISPLAY` naming the Stage's compositor when it runs,
  so the windows a terminal's program opens open inside Lince. It runs on the Content thread and
  returns at once. Content's fonts gain a monospace face (DejaVu Sans Mono, face 1). Until
  terminals are saved placements with their own command, the measured terminal runs
  `bash --noprofile --norc` (runs compare; the product's default is the user's shell). Removing a
  terminal item will close its session (`SessionStore::close`) with the removal path of P-31.

- **P-34 — Measured runs: void phases are run again; the rest watch is told, not polling**
  (queue item 4 of round 3). A phase with any frame the host compositor never showed (nothing
  presented and latch to flip at least 900 ms: the nested host's 1 s timeout for an
  unacknowledged frame, which happens when another window takes the column in Niri) measured
  nothing about its frames: the record marks it (`hidden_frames`, `void`; `void_phases` for the
  run), and `scripts/measure-window.sh` keeps such a run as `<run>.void<k>.*` and runs it again,
  at most twice. A real stall still presents its frame and is never taken for one. The rest
  watch parks: the Stage unparks it whenever its view of Dynamics changes between awake and at
  rest (`StageStatus::set_dyn_awake` and `dyn_watch`, added to the Stage with `main`'s one-off
  permission: lock-free unless the value flips), so it wakes a few times a run instead of 500
  times a second, and each change is logged with its time.

- **P-35 — More workloads on the real program** (round 3; `05-staged-plan.md` Priority, and the
  owner's "programs' windows keep their native performance"). The window gains scenarios, each
  measured as phases with the Stage's frames and per-input trace: `--terminal` (a shell in a
  100 × 30 terminal: ten keys each timed to the first composed frame that draws one glyph more,
  the shell's echo through the pseudo-terminal and the emulator; then `seq 1 100000`, timed until
  the screen rests 500 ms, with CPU by thread); `--editor` (a generated 100,000-line Rust document
  in the code editor: 60 wheel steps, then twenty keys); `--pan-seconds N` (the canvas swept ±400
  units at 400 units a second while other programs' windows play); `--images N` (N pictures of
  640 × 360 written by `make-pictures.py` under the Cell's `files/pictures`, each an unsaved item
  showing `files/pictures/pic-<i>.png` through Content's `World::image_source`, a Fetch the adapter
  answers: the time from the camera on the grid until all have landed, then a four-second pan
  over them); `--seconds N` is now a phase
  ("hold") with CPU by thread; `--snapshot` writes the composed picture at the start and end
  (outside the measured phases; the Stage waits for its GPU to read it back) where the host can
  read its output back: the headless host of `--back-to-back`, not the nested host. `scripts/programs.sh`
  runs the same program natively under Niri and inside lince-interface: Firefox with a fresh profile
  in a temporary directory and every network service off, playing a local 1080p60 video served
  from 127.0.0.1 (`quality-server.py`; dropped and shown frames from
  `getVideoPlaybackQuality()`), windowed and fullscreen; vkcube; several programs while the
  canvas pans; the program's whole process tree's CPU, the GPU's busy share and clients during
  playback; `programs-summary.py` reads the results.

- **P-36 — Saved placements added while the program runs** (gap: nothing added a placement at
  runtime; every "add" needs it — the store's `Op::AddItem`, a custom Castle's Add, the Organ
  library's Add). What to add is decided on the Content thread or a Program worker (a `Request`:
  new placements with fresh persistent ids and offsets from where they go, their Area records,
  settings and groups, and what Content runs once they exist) and handed to the Stage thread
  through the Program's Stage extension (`adding::Ext`, wrapping the Compositor when it runs): a
  channel and one byte on a socket pair among the extension's sources, so the Stage's loop wakes
  and carries it out at step 4 — the Stage's own extension API, no change to its loop. There each
  placement becomes an item of the canvas workspace at the view's centre plus its offset
  (`Stage::view_camera`, a read-only getter added with `main`'s one-off grant), with its
  persistent id so the Stage saves the user's later changes (J-21), pinned, filling, layered,
  shown by its rule and, for a member, bound to its owner's row. The batch that adds them is one
  undo group of the Program's own range (the top bit set: the Stage's counter, from the wall
  clock's milliseconds shifted by 16, never reaches it) and goes through the Stage's own sink
  (`adding::SharedSink`: the journal's sender shared on the Stage thread), so it is ahead of any
  batch the Stage pushes after it — a move right after an add is never refused. Then Content runs
  the request's `done` through its poster and declares each item's builder (`store::declare`:
  a default element with the workspace components, a native component by its kind and settings, a Protein
  Area from its settings with a subscription of Content's own range, a code editor on the file
  its `editor.source` names — opened through that file's grant and saved back only if it did not
  change on disk, Content's C-92; anything else shows as its summary). The Program's components are a World extension (`store::Placing`) so code holding only
  the World can declare. At start, what was added in earlier runs (the store's kinds, Protein
  Areas other than the relation Area, and those Areas' saved members) is restored by the same
  placing function before the first frame and declared the same way. The store's catalogue
  (`Model::store`) lists the kinds the Program builds on the new core: a composition at 1,000 ×
  900 (CC11, C-86) starting from a one-part document valid by construction, the Custom Castles
  library and the Organ at the panel size 520 × 540 (EM70). The Organ's `Add { name, body }`
  places a composition with that document. At rest nothing of this runs.

- **P-37 — Custom Castles: capture, files, adding them again** (CC12; Content's C-89, shapes
  agreed with `main`). Content's outbox is drained at the end of each Content turn; the work runs
  on a thread of the Program's that sleeps until asked (`castles::Worker`). **Save**: a card of an
  owner stands for its owner; the items' persistent ids come from the Stage thread (an extension
  job); the saved scene from the journal (`Sender::read_scene`, a copy made on the journal's thread
  once the batches drained with the request are applied); the capture takes the items with the
  Areas they link (an Area named in their settings — a calendar's, a board's columns' — or owning a
  selected card), their layout children (the members and kept cards of what is taken) and their
  group members (the whole family of a group's root), until nothing more joins, refused past 256; program windows are left out (starting the program is
  what brings them back) and so is a layout child whose owner left. Positions are relative to the
  centre of the canvas items' boxes; a pinned element keeps its pin; a reveal whose trigger stays
  behind shows always. **The file** is a small saved scene in the journal's snapshot format — each
  record with its checksum, read by the journal's own decoder, its codec's tags and layouts — one
  workspace named after the Castle stacking its items, the Areas, groups and settings they need,
  and two global settings, `castle.name` and `castle.format` (1). A file from elsewhere is checked
  like any other: whole, no damaged record, of a known format, named (1–80 characters, no control
  characters), 1–256 items, consistent (`Scene::check`); the journal's codec now refuses setting
  values nested deeper than 32 lists (`MAX_VALUE_DEPTH`), so no file can exhaust its reader's
  stack. **The directory** is `custom-castles` inside the data directory: a new file per save
  (`<name's letters>-<8 hex>.castle`), written beside, synced, renamed, the directory synced; at
  most 4 MiB a file, 256 files, 32 MiB in all, checked before writing. The names the outbox gives
  back (Add, Delete) are used only as plain file names of that directory (`05u` #40); a file the
  library cannot read is left out of the list. **Add**: every placement, Area and group gets a new
  id and the references among them follow (owners, triggers, groups and their parents, ids inside
  settings); an item comes after what it names; P-36 places them at the view's centre, one undo
  group, and Content declares them; the answer (`Castles::done`) comes once they are placed.
  Answers go through Content's poster (`Castles::post_list`, `post_done`).

- **P-38 — File grants by gesture: minted off the Stage thread** (stage DS-42, `05u` #40; the hook
  `StageExtension::file_gestures` added with `main`'s one-off grant). The Stage calls the hook after
  every turn of its loop (never at rest); the Program's extension takes the gestures the Stage
  recorded (`Stage::take_file_gestures`: a choice confirmed in the interface's own picker) and hands
  them to a `file-grants` thread, because minting reads the file system (`FileGrants::mint`
  canonicalises the path and checks it is a file or a folder) and the Stage thread never waits on
  a file. That thread mints every path of a gesture — the gesture's mode and scope for a picked
  file, reading only for a dropped one (a drop is not consent to overwrite) — and answers through
  the extension's channel; the Stage thread then calls `file_granted` (each grant's `source` is the
  token's `file:<hex>`, its `name` the file's own name) or `file_refused` with the first failure's
  reason. Gestures made before the Cell opens wait on that thread for the engine's grants. Not yet:
  drops onto the canvas (`Stage::item_at` names the element; read-only grants from the drop's
  `file://` URIs), kept grants stored across restarts for pinned requesters, the picker's folder
  listing (`lince_workspace::picker::Folders`, once Elements lands it).

- **P-39 — Kept grants and dropped files** (`05u` #40; completes P-38 with the engine's
  `FileGrants::restore`, added under `main`'s one-off while the Backend is paused, and shell's
  `ProgramEv::DragRelease::item`, 0f9e09f8). **Kept:** a requester that asks with `keep` and is
  pinned to the screen when the user confirms (the Stage's rule) keeps its grant across restarts.
  The extension sends such a gesture with the requester's persistent id (`Stage::item_pid`; an
  unsaved requester keeps it for the run only), and the grants thread stores each kept grant —
  token, requester, canonical path, mode, scope, origin — in `<data>/file-grants.kept`: a JSON
  list, the path as its bytes in hexadecimal (a path need not be UTF-8), written beside, flushed,
  renamed over, the folder flushed; at most 256, the oldest let go. The file is never part of the
  saved scene, because a custom Castle copies its items' settings and no path may leave the machine
  with one. When the Cell opens, before any waiting gesture is minted, each stored grant whose
  requester is a placement pinned in the scene the program started from is put back under its own
  token (`restore` resolves and checks the path again); the rest are let go and the file is stored
  again. So the contract for a component is: the handle it received stays valid across restarts
  while it stays pinned, and it keeps that handle in its own settings like any state (the editor's
  `editor.source`); nothing is sent again at start. **Dropped:** a program's drag released over an
  element, off every window, names that element (`item`); the glue keeps it until the drop is read.
  A `text/uri-list` drop then becomes a gesture for that element: the local `file://` URIs (no host
  or `localhost`; percent-decoded; a NUL refused; comments, other hosts and schemes and a cut list's
  last line left out; at most 256), minted for reading only with `Origin::Dropped`, each path as
  the file or folder it is, never kept. The element hears `FileGranted` as from the picker. A drop
  on the bare canvas is still only counted (making an item of it is P-23's). Checks: the engine's
  `a_kept_grant_is_restored_under_its_own_token`; grants' store, restore and mint tests; the whole
  flow on the null Stage with Content and the workspace components' picker (a pinned component asks,
  Down and Return, the grant reaches it, stored; after a restart back under its token while pinned,
  let go when not); a real Wayland program's file dropped on an element (`programs::end_to_end`).

- **P-40 — Saved groups come back as groups** (stage DS-50, 9d8f578d). At load the Program reads
  the open workspace's groups from the scene (each `Placement::group`) and, once every saved
  placement is placed, makes the rows of each group's placed members one Stage group with its scene
  id (`Stage::group_rows`); the user's later Group, Ungroup and Detach are saved by the Stage.
  Groups are flat as the Stage keeps them: a placement belongs to its own group, a group's parent is
  not followed. A group with fewer than two members placed is left alone (one member is no group),
  and program windows are not regrouped at load (they map later). Check: two saved cards grouped by
  the user's GROUP (one batch: the group and both memberships), placed again from the saved scene:
  a drag of one moves the other by the same distance, both moves saved, and a Ctrl + right click
  selects both.

- **P-41 — The workspace model: the Program's side** (Elements' spec, `crates/workspace/HANDOFF.md`
  "For the Program: integration"; answers given to `main` on 26 November). `workspace::Feed` keeps,
  on the Content thread, what the panel shows and only the Program's operations change: the saved
  workspaces in order (a row's id is its position, trashed ones included, so ids stay put), the shown
  one, the settings, the default toolbar and corner mark, the command table and the bindings. It is
  read from the saved scene at start; each operation updates it, leaves as one batch of the
  Program's undo range through the Stage's sink lane (`Adder::save`, P-36), and the signals are set
  again from it. A refused operation sets nothing. **Workspaces:** renamed (trimmed, at most 80
  characters, never empty); created as "Workspace {n}", the first free n; trashed with the setting
  `workspace.trashed` (Int, Unix ms) — out of the list, into the trash with the days left of the
  retention, rounded up — and restored by clearing it. **Not yet:** showing another workspace
  (`SwitchWorkspace`, `OpenWorkspace`, the created one shown, trashing the shown one), because the
  Stage cannot switch a view's workspace; those say so in a notice. Purging after the retention waits
  for the same (a workspace's placements must go first). **Settings:** "Always show controls" is the
  toolbar placement's rule (Always, or revealed by the corner mark for 1 s), set on the screen at
  once and saved; physics is the workspace's `physics`; tiling a workspace setting
  (`workspace.tiling`) until the Stage arranges tiles; appearance, inspection, deletion confirmation
  and the trash's retention are global settings of the scene (`appearance.*`, `inspect.*`,
  `deletion.*`, `trash.retention-days`); out-of-range values are refused. Reload reads the kept
  settings again. **Commands** (`commands.rs`): the product's 121 commands (ids, labels, scopes,
  defaults, the two mouse commands; extracted from the product's table, the scopes' counts of SK24
  checked) are the editor's `command_table`; the palette's desktop commands are the same rows with
  each binding in physical keys and why it cannot run here (a Park command needs a Park session, a 3D
  one the 3D view, the rest not in this version yet), except those the core carries out: Overview,
  delete the selection and the palette (Stage commands), zoom in and out (the camera of the canvas)
  and the edit-mode toggles. `RunCommand` runs them as their binding would. The bindings file is
  `<data>/interface.lingua` in the product's layout (one `@interface-config` Record and its
  `lince.interface` Extension); reading refuses a broken file whole (an unknown command, a wrong
  scope, a command set twice, a combination that does not read) and the defaults apply with a notice;
  writing keeps the document's other fields, reads back what it wrote, and is atomic, on a thread of
  its own. The Stage binds the chords of the commands it carries out — every keysym its keymap may
  deliver for the key (a letter in both cases, a symbol with and without Shift), the modifiers as the
  wire's bits — at start, and after a save unbinds the chords that went and binds the new ones.
  **Windows:** the glue keeps each toplevel's title and sets `Model::windows` (the shown windows by id,
  titled, or "Window {id}") through Content's poster when a window maps, unmaps, closes or is renamed.
  **Not yet:** `placed`, `licences`, `overview_items`, the lesson (with `practice` and `samples`), and
  the edit panel's editors (`EditText`, `EditComponent`, `SurfaceEffect`).

- **P-42 — The cursor theme's arrow for hosts with a cursor plane** (render's DR-47: a cursor
  plane has no arrow of its own, so without an image for `CursorShape::Default` a program's cursor
  image would stay on the plane after the pointer leaves its window). The Stage reads no files (I1):
  the Program loads the theme's arrow once at start — `XCURSOR_THEME` (else `default`), the theme's
  inheritance through `XCURSOR_PATH` (the `xcursor` crate already in the lock file), `left_ptr`,
  else `default`, at the nominal size nearest `XCURSOR_SIZE` (else 24, 8–256) — takes the first
  frame of an animated arrow, the file's little-endian words as the premultiplied ARGB the Stage
  takes, and refuses an image over 256 px, a hotspot outside it or a file over 4 MiB. It hands it to
  `Stage::set_cursor_image` before the first frame. Hosts without a cursor plane (the nested host)
  keep their named cursors, so nothing changes there. Not yet: the output's scale (the image is
  chosen at scale 1 until the physical host's entry point gives one) and the other shapes.

- **P-43 — The pictures' workload keeps them at a scale they are drawn at** (P-35's `--images`;
  found in round 5: 0 of 100 pictures landed). The camera fitted the whole grid of 100 pictures:
  on the 1366 × 740 laptop panel that is zoom 0.333, below the Stage's Live threshold (0.45; it
  asks Content for an item's content from 0.36), so every picture was a summary, Content never
  built one and nothing was fetched — the levels of detail working as designed, the workload
  measuring nothing (on round 3's 1920 × 1052 window the fit was 0.47, above it). The camera now
  stays at 0.5 at least: the whole grid where it fits, else its top-left part, and the phase waits
  for the pictures the screen shows whole (`images.shown`; 56 of 100 on the laptop panel); the
  pan then brings more in. The run record also counts the adapter's fetches, refusals and bytes.

- **P-44 — Every saved workspace is a Stage workspace from the start; Content declares its items
  when it is first shown** (`05m` §1–§2, stage DS-54–DS-56, shell's a6ad551d; `main`'s recipe of
  26 November). At load the shown workspace is placed as before (the relation Area's: the
  workloads depend on it), then every other saved workspace not in the trash, in saved order: a
  Stage workspace with its persistent id, its saved flat camera (`set_workspace_camera`), its
  default elements (seeded once per workspace, P-31: the seeds of every workspace go into the
  journal in the start-up batch), what was added to it at runtime (P-36) and its groups (P-40);
  then `set_workspace_order` with the saved order of those not in the trash. Placing costs the
  Stage a few µs an item and nothing per frame while no view shows the workspace. **Content
  declares a workspace's items the first time the canvas shows it** (`spaces::Pending`, at
  `ShellEvent::WorkspaceShown`), so a workspace never shown costs Content and the backend nothing:
  no builder runs and no Protein Area subscribes (the fixture's two daily workspaces hold eight
  Protein Areas: declared at start they would query the Cell during every measured start-up).
  Until then the Stage draws a shown item's summary (DS-59), as during the touchpad's slide, whose
  strip shows the neighbour before the switch. A workspace trashed before this run is held as the
  saved scene had it (its contents cannot change in the trash) and placed when restored. At most
  100 saved workspaces (`MAX_PLACED`): each takes a Stage workspace and one more for its screen
  layer, and Stage workspace ids are bytes. **Switching** is the Stage's: `SwitchWorkspace` and
  `OpenWorkspace` (which then focuses its item, the camera following) are jobs of the Program's
  extension (`Adder::show` → `Stage::set_view_workspace(canvas_view(0), ws)`); the workspace
  commands (`workspace.next`, `.previous`, `.select-1`–`9`) are Stage commands bound like the
  others. The feed follows `WorkspaceShown`, whoever switched (the panel, a binding, the swipe):
  the shown workspace's own settings (physics, tiling, "Always show controls") and its elements'
  items become the panel's, additions and new program windows go to it. **Create** saves the
  workspace and its default elements as one batch of the Program's range, places it, gives the
  Stage the new order and shows it (Elements' spec). **Trash** may take the shown workspace: its
  neighbour (the next not in the trash, else the one before) is shown first; the last workspace not
  in the trash stays. **Cameras:** when the canvas leaves a workspace its camera is saved if it
  moved (`SetWorkspace { Cameras }`, group 0: not an undoable action); at the end of a run every
  moved camera is saved, except in a measured run (`--record`), whose workloads start from the
  saved camera. Not yet: the output's saved workspace shown at start (`Output::workspace`; the
  workloads would need to name theirs), the purge after the retention, spatial workspaces, new
  windows placed at the shown view (they go to the shown workspace at the start workspace's
  places). (P-45 does all of these but the spatial workspaces.)

- **P-45 — Desktop basics for park mode: where a new window opens, what each output shows at
  start, the trash's purge** (`05m` §2 and §5, Elements' spec "For the Program", P-19, P-41;
  P-44's "not yet"). **New windows:** a toplevel takes the saved Program placement of the
  workspace the canvas shows with its app id, once (each workspace's own, read from the saved
  scene at start and when a workspace comes back from the trash, kept by Stage workspace), and is
  configured to that placement's size; else it opens at the centre of the shown view, configured
  900 × 600. The view's centre is taken when the window first maps, not at its first configure
  (the user may pan in between). A further window opened while the view stays within a step (32
  units) of the last one's centre goes a step down and to the right of it, at most 8 times, then
  from the centre again, so windows opened in a row all show. A saved placement taken by a window
  that closes before it maps, or that maps after the canvas switched to another workspace, is
  given back; a window that maps again keeps its first place. **Outputs:** each output's record
  (`Scene::outputs`, keyed by the host's output name: the nested host's `window0`; the physical
  host's connector name once it exists, the monitor's identity left to it) is kept on the Content
  thread by the Stage's output number. When an output's canvas shows another workspace (whoever
  switched), the one it showed goes first in its history (at most 16, never twice) and the record
  is saved, as no user action (group 0). At start each output's canvas shows the workspace its
  record names, else the latest of its history that the Stage holds (a workspace in the trash is
  held, not placed), else the start workspace (the relation Area's, as before), before the first
  frame. A run of the workloads (scripted or recorded) names its workspace, the relation Area's:
  it neither reads nor saves the records. When the start workspace is not shown, its items wait
  for its first showing like any other workspace's (P-44) — the relation Area too, through a
  declaration that waits (`spaces::later`) — so its query and its layout do not run while it is
  hidden, and the measuring thread skips its waits for the cards. **The purge** (the agreed spec:
  at start; `trash.rs`): before anything is placed, every workspace in the trash for at least the
  retention (`now − trashed ≥ days × 24 h`, when the trash shows no day left) is purged with
  everything only it holds: its placements in an order the scene accepts (members before their
  owners; a ring of reveals broken by showing one always), the groups and parent groups nothing
  else names, its rooms, its settings, materials and lighting with it, its place in the outputs'
  records. What other workspaces hold of it lets go first: a placement it revealed is shown
  always (J-23), an override elsewhere of a card of one of its Areas goes with the Area, a
  membership of one of its rooms ends, a room elsewhere under one of its rooms loses its parent.
  The operations are chosen on a copy of the scene, each applied as it is chosen, so they apply in
  order to the journal's copy: they are its first batch (group 0), before the seeds. A workspace
  whose purge cannot be worked out stays in the trash, with a message. Not yet: a workspace whose
  retention ends while the program runs is purged at the next start (the trash says 0 days left
  meanwhile), and the trash's days are set at start and after each operation, not once a day;
  portals into a purged workspace stay (no rule names them). Checks: `Places` (saved once, given
  back, the view's centre, the cascade); a real Wayland program on the null Stage opening at the
  shown view's centre and, once another workspace is shown, at its saved placement and size; the
  output's record (history order, limit); on the null Stage with Content, an output starting on
  the latest workspace of its record the Stage holds and its record saved at start and after a
  switch; the purge (what goes, what lets go, the ops replayed, the retention setting, a ring of
  reveals); with the journal and the null Stage, a purged workspace placed nowhere and gone after
  a restart.

- **P-46 — Overview's items come from the Stage when Overview opens** (Elements' spec,
  `overview_items`; OV15–OV17). The Program listens for the Stage's `OPEN_OVERVIEW` beside the
  components (Content keeps every handler of a command) and asks the Stage thread, through its
  extension, what each saved workspace it holds shows: one pass over the placement table, the
  saved placements (an item with a persistent id: an Area's cards are its result, not the user's
  placements, unless the user changed one) that are neither hidden nor removed and have a size,
  bottom to top, with their boxes. A turn later the Content thread names each item by its title
  (the components' `item_name`), marks the one with the keyboard focus, and fits each workspace's
  boxes into its preview (900 × 180, the components' card) whole, centred and in proportion; the rows
  are the panel's workspace rows (trashed ones left out). Elements pinned to the screen are on
  the screen layer, not listed. Not yet: program windows (Overview opens an item by its item id;
  a window has none), and items moving while Overview is open (the list is taken when it opens).

- **P-47 — A spatial workspace's World from its saved records** (J-24; the split agreed with the
  3D workstream, its DW-9 and W-67, 7c283f84 and e1938aa0). A workspace whose 3D camera is in use
  (`Cameras::dim == Spatial`) is placed at load with its World: its items that are not pinned
  stand at their 3D poses (elevation and orientation) with their slab's depth (`half_ext[2] =
  depth / 2`), the placements that carry a 3D record — lights, models, splat clouds, terrain
  effects — become rows at their poses with their pids (Content builds nothing for them), and then
  `Stage::world_install` builds the World from the records (lighting, materials, each record with
  its placement's content, each card's `3d.material`, the asset folder `<data>/assets`); the Stage
  follows the rows, builds slabs, imports models off its thread, tiles terrain as a view looks and
  hands colliders to Dynamics. Installed at load like the rest of a workspace (P-44), not at the
  first showing: an install costs the Stage thread about a millisecond and its imports run on a
  worker, while a deferred one would have to replay the records' changes made meanwhile. A saved
  J-24 operation of the Program's (`Adder::save`, `record`) reaches the World first as one change
  (`world_change`), worked out from what the Program keeps of each spatial workspace (each
  placement's content, which carry a record, its materials): a material set or removed, the
  lighting, a record replaced or cleared, a carrier's content, a card's `3d.material`; an added
  or removed placement updates that index. **The setting `3d.material`** (`lince_scene::spatial::
  MATERIAL_KEY`) names one of the workspace's materials as a `Value::Pid`; the scene refuses any
  other value. **Showing one:** the Program's switch (`Spaces::show`: the panel, Overview, the
  output's record at start, `--room`) takes a spatial canvas flat first — its 3D camera kept to be
  saved, `Stage::set_flat` — then points the canvas at the workspace and, when it is spatial, shows
  it in 3D over its World through the 3D camera it was last seen with, else its saved one
  (`set_spatial`); a switch the Stage makes itself (a bound command, the swipe) to a spatial
  workspace is followed the same way once Content hears `WorkspaceShown` (`Adder::entered`).
  **Cameras:** the saved 3D camera is saved again like the flat one, when it moved (within the
  rounding of a round trip through the World's camera): when the canvas leaves the workspace and
  at the end of a run. **The room** (`fixtures::room`, `--room`): the development scene has a
  spatial workspace "Room" — four compositions standing as slabs 40 units deep (the second in the
  room's material), a lamp casting a shadow, a model (a tetrahedron glTF written to
  `<data>/assets/<id>/source.gltf` by `lince-interface fixtures`, which also adds the room to a scene
  from before it), a hill and its lighting; `window --room` starts on it in 3D without the script
  and holds for `--seconds`, recording its frames. Not yet: the Stage's own workspace commands and
  the swipe on a canvas shown in 3D are refused by the Stage (`set_view_workspace` refuses a
  spatial view: shell's), so in 3D the panel and Overview switch; a workspace's 3D mode toggled
  by the user (nothing saves `dim` yet); the start workspace (the relation Area's) is always
  flat; custom Castles do not carry their items' 3D records; formula effects draw flat and asset
  textures are not decoded (the 3D workstream's). Checks: the records, carriers and slab material
  of the room and every operation's change (unit); on the null Stage the room installed as at
  start (4 slabs, the lamp at its row, the materials), its model landing from the asset folder,
  shown in 3D (its hill's tiles built as the view looks), a saved lighting and a cleared record
  changing the World, and the canvas flat again on Graph at Graph's camera.

- **P-48 — The panel's `placed`: the shown workspace's Sands** (Elements' spec; EM71: "one card
  per Sand in the open workspace, named '{kind} {n}'"). A Sand is an item of one of the store's
  kinds (a composition, the Custom Castles library, the Organ). The Program keeps, on the Content
  thread, every Sand it declared with its Stage workspace, in order (`store::Placing::sands`):
  an addition joins the shown workspace's, a workspace's restored items join it when they are
  declared at its first showing, a removal through the deletion dialog or the store leaves.
  `placed` is the shown workspace's, each named by its kind's count ("Composition 2"), its size
  its natural size, compositions holding text; it is set again after each of these and when the
  canvas shows another workspace. Checks: the naming and filtering (unit).

- **P-49 — Licences and credits: a static list built into the binary** (Elements' spec,
  `licences`, "generated at build"; EM82). The panel lists the fonts the interface draws with (Lato
  with its own SIL Open Font License, DejaVu Sans Mono with its licence, both read from the
  repository's font folders at build) and the main libraries of the new core (Vulkan, text
  layout, shaping and glyphs, the Wayland compositor and protocols, physics, accessibility, the
  rings, the runtime, collaborative text, system calls, JSON, cursor themes), each with its
  authors and its licence's text: the MIT terms after a copyright line naming the authors, the
  Apache License 2.0 as the libraries ship it (`crates/interface/licenses/`), both for the
  dual-licensed. As the product's credits do, it names the main dependencies, not every crate
  they pull in; an entry is added with the dependency. Set once at install. Checks: every entry
  carries its licence (unit).

- **P-50 — The lesson engine, first slice** (Elements' spec `lesson`, PARITY TU1–TU40; the design
  `main` approved on 26 November, HANDOFF's next step 2; `lesson.rs`). Lessons are the external
  handbook's practice declaration (the practice lessons, then the reading ones, as the product
  looks a subject up), run by the reviewed `lince_practice::practice::Runner` on the Content
  thread. Elements' card shows what the Program sets in `Model::lesson` and hands back
  `Op::Tutorial`. **No I/O on the Content thread:** a `lessons` worker (lowered like the other file
  workers, `05n` §7) reads the handbook and `<data>/instinct-progress.json` at start, posts them to
  Content, then stays as the progress's writer. After every card command it writes the newest
  progress (the product's file and format, TU36: each step's state and each lesson's state under
  its subject, TU35's precedence), replaced atomically (a file beside it, synced, renamed, the
  directory synced). Older saves still waiting are dropped. **Starting:** `TutorialOp::Start {
  page, mode }` (Elements' d512235a). The Program sets `Model::lesson_pages` once the worker has
  read the handbook: the pages a lesson starts from, in the handbook's page order, then the
  lessons' subjects no page names, each with its title. The palette's practice rows (Free) and the
  card's "Start another page" (TU11, the running lesson's mode) push Start for them. The interim
  palette rows of the first commit, 3430e993, are gone. A page names an authored start, else a
  lesson's subject (its first step), else a step. A start at a later step visits that step, not the
  first: `Runner::start` marks step 0 Visited, so its earlier state is put back. A lesson running is
  discarded first (TU2), and the new one returns where that one came from. Starting remembers the
  workspace shown and edit mode, and creates the workspace "Instinct practice" (one batch of the
  Program's range, with its default elements, `workspace::create`), shown once placed (TU3). With no
  room for it (`MAX_PLACED`), TU3's notice, and the lesson runs without one. **Steps in this
  slice:** a reading step advances on Next. A step that names an operation offers Perform, but
  neither Next nor Perform performs it: the runner hears `Observation::Unavailable("This sample
  action is not on the new core yet…")`, Retry selects the step again, and Skip records it
  Unavailable (TU21). Steps carry no target yet, the operation-to-control table being the next
  slice's, so Assisted's gating (TU26–TU28; Elements builds the gate from `mode`, `practice`,
  `target` and `samples`, agreed with it) never engages. `samples` stays empty until the next
  slice places sample objects (TU5). **The card:** the title is the subject's handbook title. The
  intro is the subject's text unless the step is the subject (TU8). The instructions are the step's
  text, else TU9's line. The status line goes by phase (Ready, by whether the step names an
  operation; Unavailable's message; TU21's finished line; "Practice stopped."). `can_perform` is
  set for a step's operation. `next_page` is the next page that starts a lesson, once finished.
  `practice` is set while output 0's canvas shows the practice workspace (`WorkspaceShown`).
  `closed_summary` comes after Close, counting the workspace and the practice workspace's canvas
  objects (`store::Placing::sands`). **Ending:** Keep goes back to the workspace left and restores
  its edit mode; the practice workspace stays, a workspace like any other. Discard goes back the
  same way and trashes the practice workspace for good: `workspace.trashed` = 0 (`DISCARDED`), so
  it is purged at the next start, and it is out of the workspace list and the trash at once
  (`Feed::trash` leaves it out). The Stage's `TUTORIAL_RELEASE` (Ctrl+Shift+Escape, TU33) discards.
  A practice workspace trashed from the panel ends its lesson (TU34) and stays in the trash as the
  user put it. Continue starts the next page in the same mode. Not in this slice: the sample Cell
  (TU4), Perform through the features (TU18–TU19), targets and gating, recalling foundations (TU8),
  the Laboratory (TU38). Checks: the page's resolution, TU35's precedence, the card through a
  lesson, the progress file, the content source (unit); on the null Stage with Content, a lesson
  started from the palette's path and directly, Next, Perform, Retry and Skip, the progress saved,
  Close then Discard (back to Graph with edit mode off, the practice workspace listed nowhere and
  expired for the next start's purge), a start while a lesson runs, and Close then Keep.

- **P-51 — The handbook's source is never the owner's configuration** (HANDOFF's warning; made
  with `main`'s one-off in `crates/practice`, 7f7b4ba7). `LINCE_CONTENT` was not enough:
  `lince-practice` kept its resource library under `$XDG_CONFIG_HOME/lince` (else
  `~/.config/lince`) whatever it named, and loading a local handbook read that directory's
  catalogue and wrote the handbook's text into it. `content::set_library_root(root)` now sets the
  library's root once, before the content loads. lince-interface's start-up re-exec, the one that turns
  discovery off, also sets `LINCE_CONTENT`: an inherited value when it is empty or an absolute local
  path that exists outside the owner's Lince directory (links resolved), else the repository's
  `institute/trails` (from the build's manifest directory, a snapshot's own copy for a snapshot
  build), else empty, which means no handbook. A URL is refused: no network. After the data
  directory's override, `lesson::set_up_source` checks it again and sets the library's root to
  `<data>/content-library`. `Handbook::load` refuses to run before that, so a test or another path
  can never load the handbook through the defaults. Checks: the source rules (unit; links into the
  owner's directory refused); in `crates/practice`, a child process with a poisoned configuration
  directory loads the handbook with the root set and leaves the directory untouched.

- **P-52 — Spatial workspaces through the Stage's own 3D switch** (shell's DS-63, 0b38b256;
  `main`'s three changes). The Stage now leaves 3D and enters it on every switch
  (`set_view_workspace`, its commands, a slide's commit), keeping each workspace's World and the 3D
  camera it was seen with. The Program gives a spatial workspace's World and saved 3D camera to the
  Stage when it places it (`set_workspace_spatial` in `spaces::place`, so at start, on restore and on
  create alike). `Spaces::show` only points the canvas (no `set_flat` / `set_spatial` of its own),
  and the extension's `Entered` job is gone. `camera_op` saves `workspace_spatial_camera(ws)`: the
  camera a canvas shows it with now, else the one it kept. This mends the mixed case of P-47, where
  a stale camera came back after the Stage switched away from a workspace in 3D and the Program's
  own switch went flat again. Not yet: `set_workspace_spatial(ws, None)` when the user turns a
  workspace flat, which waits for `dim` being saved (next step 3). Checks: the room on the null
  Stage, switched to and from 3D both ways (the Stage's own switch and the Program's) with the
  camera kept, and the camera saved being the one it was left at.

- **P-53 — The 3D camera's keys are the command table's, bound on the Stage** (shell's DS-68,
  e2ea3717). The table already named them (`camera.forward` … `camera.look-down`, scope 3D canvas,
  defaults W/S, A/D, Q/E and the arrows). They now map to the Stage's held commands
  (`command::CAMERA_FORWARD` … `CAMERA_TURN_DOWN`), so they are bound at start with the others'
  chords (`Mods(0)` for the defaults) and rebound when the shortcut editor saves, and
  `interface.lingua` keeps them like any command. The Stage takes them only without keyboard focus
  while the pointer's output shows a 3D canvas, so they never steal typing. The palette does not
  run them once: a held key has no meaning as a single command, so its row says to hold the key
  over the 3D view (`commands::held`). Checks: the chords bound for the defaults (unit).

- **P-54 — The palette's edit-mode toggle asks the Stage** (fix of P-41's `run_command`). "Toggle
  desktop edit mode" and "Toggle edit mode" set only the workspace components' signal, so the panel
  thought edit mode was on while the Stage stayed in its normal mode: no edit gestures, no
  elements shown only in edit mode. They now ask the Stage (`World::set_edit_mode`), which answers
  with `ShellEvent::Mode`, and the components follow that, as for any other path. Their keyboard
  chords still wait for Stage commands of their own (shell's next round, with zoom). Checks: on the
  null Stage, the palette's toggle turns the Stage's mode on and off and the components follow.

- **P-55 — A workspace turned to 3D and back by the user** (Elements' `Op::SetSpatial { workspace,
  spatial }` and `Model::spatial`, f120699a, in the shape agreed with the Program; item 3 of the
  round). The View control (the toolbar's, the edit panel's General page) names a Stage workspace.
  The Program finds its saved workspace and the Stage thread turns it (`Spaces::set_spatial`).
  Spatial: it shows in 3D over its World through the 3D camera it kept. A workspace never spatial in
  this run gets a World at once, with no records yet (lighting by default, models from
  `<data>/assets`); its 3D records' later changes reach that World only once it is reloaded, since
  its index starts empty. Flat: the workspace keeps the 3D camera it was seen with, its World stays
  installed for the way back, and the Stage shows it flat. Each turn saves the workspace's cameras
  with the new `Cameras::dim` as one batch of the Program's range (undoable like any user change),
  the flat camera as the Stage holds it. `Model::spatial` is set from the Stage's answer, never from
  the press: at start for every workspace placed spatial, and after each turn that changed. Not
  yet: the commands `view.spatial` / `view.flat` (the product's table has none; added when one is
  agreed), and `Model::spatial` for a workspace restored from the trash spatial. Checks: on the null
  Stage, the room turned flat (its mode saved, its 3D camera kept) and back into 3D through that
  camera; Graph, flat, turned spatial over a World of its own, shown in 3D, and flat again.

- **P-56 — The hidden workspace's memory, measured through a switch** (`main`'s ask after shell's
  DS-66, which frees a hidden workspace's Stage streams 2 s after its last view leaves; `window
  --switch`). The Stage's share is small: 93 KiB for 3,000 prims. A heavy workspace's memory is
  Content's chunks, text and pictures, which only the real program shows. Once the cards show and
  the layout rests, the canvas goes to an empty, unsaved Stage workspace (`add_workspace`, no
  persistent id: nothing is saved of it) for 3.5 s, then back. The switch is the Stage's own
  (`WorkspacesCtl::Show`), as a bound command or the swipe makes it. Around each switch the run
  record keeps three samples: before, once the switch's first frame is composed, and 3 s later.
  Each sample holds the process's memory (`/proc/self/status`: resident, anonymous, file-backed,
  shared), the GPU memory of its DRM clients (each client once by `drm-client-id`, fdinfo's
  `drm-total-*` and `drm-resident-*` summed over regions), and what Content holds (items, built
  items, live row nodes, asked on its thread). The record also keeps the switch's first frame
  (Stage CPU, GPU, latch to presentation, late or not) and each switch's phase (frames on time).
  The pictures workload also gives each picture its summary thumbnail (Content's C-107), so an item
  first drawn as a summary shows its picture; the workload's camera stays above the Live scale,
  since a summary thumbnail is not what it measures.

- **P-59 — The picker's last folders, kept** (Elements' EL-49, 3750f846; round 9, item 2). The
  folder each picker's requester last chose in is kept in `<data>/picker-folders.json`: a JSON list
  of `{requester, folder}`, most recent first, at most 32 requesters (`folders::Kept`). It is read
  on the main thread at start, before Content runs (a file over 64 KiB, unreadable or not JSON
  counts as none; an entry with an empty requester, a relative folder or a requester already seen
  is left out), and set into `Model::last_folders` when the workspace components install.
  `Op::FolderChosen { requester, folder }` (the picker has already updated the signal) puts the
  requester first, drops the oldest past 32, and hands the whole list to the `picker-folders`
  writer, a lowered thread that writes only the newest list waiting, atomically (a file beside it,
  synced, renamed over it, the directory synced). A folder whose path is not UTF-8 is not kept
  (the file is JSON); the picker still opens there for the rest of the run. Checks: the list's
  rules, the writer's file read back after a restart, a damaged or hand-edited file (unit).

- **P-60 — `view.spatial` and `view.flat`, and a workspace restored in 3D** (P-55's "not yet";
  round 9, item 5). The command table gets two commands of the new core, after "Tiled view":
  `view.spatial` ("3D view") and `view.flat` ("Flat view"), desktop scope, no default chord (the
  product's table has neither; the user binds them in the shortcut editor). Run from the palette or
  a binding, they turn the shown workspace exactly as its View control does (`set_spatial`: the
  Stage thread turns it and saves its mode, the controls follow `Model::spatial` once it did). A
  workspace placed spatial after the start (restored from the trash in 3D) is marked in
  `Model::spatial` when it is placed, as those placed at start are. Checks: the table (123
  commands, 71 on the desktop, both runnable).

- **P-61 — Moving the selection to another workspace: the Program's side** (shell's DS-78,
  e729fb19, in the shape agreed with shell; J-25). Nine commands of the new core,
  `item.move-to-workspace-1`…`9` ("Move the selection to workspace N", desktop scope, default
  Mod+Shift+N), map to the Stage's `move_to_workspace(N − 1)` (the position in the user's order)
  and are bound at start like the other Stage commands. The Stage refuses the obvious cases itself
  and queues the rest; the extension takes the queue after each Stage turn, where it takes the
  file gestures. A move with nothing saved to move (no persistent ids, a destination with none)
  or no journal is carried out at once, for this run. Otherwise a `workspace-move` thread asks
  the journal for a copy of the saved scene (`BatchSink::read_scene`, a default method the
  journal's sender implements; the copy is made on the journal's thread, never on the Stage's)
  and runs `Scene::can_move` for each saved placement; the verdict comes back as a job on the
  Stage thread a few milliseconds later: refused with the first reason as a sentence
  (`Stage::refuse_command`, the Stage's notice), or saved as one batch of the Program's undo range
  (`Stack { at: Top }` for each, bottom to top, so they keep their order) and carried out
  (`Stage::carry_out_workspace_move`, which skips items gone meanwhile). Not yet: replaying an
  undo of that batch onto the Stage (lince-interface replays no undone op onto the Stage yet), and a
  moved light's or model's World following before a reload. Checks: the ops and the refusals'
  text (unit); the table (132 commands, the nine mapped); the Stage's side in shell's
  `moves_null`.

- **P-57 — The memory audit, from inside the process** (main's round 9, item 1; render's DR-66
  ledger and smaps groups). `memory::audit` samples the kernel's totals and threads by name;
  resident memory by mapping group from smaps (the binary's code, read-only data and data, the
  Vulkan driver, Mesa's loader, libc, other libraries, font files, glibc's main heap and its thread
  arenas — a thread arena's heap starts on a 64 MiB boundary —, thread stacks found by each
  thread's stack pointer from `/proc/self/task/*/syscall`, GPU buffers mapped, shared memory,
  other anonymous) with the largest mappings and every arena; glibc's `mallinfo2` (through the
  Stage's wrapper); the Stage's GPU ledger and the DRM clients; what Content holds; at rest, which
  code pages of the binary are resident (`/proc/self/pagemap`, named by crate from the symbols by
  `scripts/memory-code.py`). `--features heap-audit` swaps in a counting allocator: each Rust block
  carries a 16-byte header naming its thread's slot (or a scope's: the fonts), so the live Rust
  heap is counted by allocating thread, with each thread's arena; C allocations (the GPU driver,
  SQLite, libxkbcommon) are the allocator's in-use total less that. `window --switch` records the
  whole audit at rest, 3 s after each switch and after a trim asked for at the end;
  `scripts/memory-audit.sh` runs the cards, pictures and program (vkcube) sessions for any
  variants in one hold, `memory-summary.py` summarises. SQLite's own count reads null: the
  workspace builds it with `SQLITE_DEFAULT_MEMSTATUS=0` (the owner's `.cargo/config.toml`).
  **Findings** (fast-r11, clean snapshot of 41ce7d86, window0 at 60 Hz, 3 runs, medians): the
  cards session rests at 230.8 MiB (133.1 anonymous, 97.7 file): glibc's thread arenas 117 MiB
  resident (main heap 0.6), the binary's code 69.5 of its 239 MiB of functions and its read-only
  data 23.3 (about 6 of it PIE relocations made private), the Vulkan driver 4.7, libc 4.1, thread
  stacks 2.0 over 51 threads, other anonymous 6.5; glibc 106.5 MiB in use and 33.5 free in its
  arenas; GPU 86 MiB by DRM, 15.5 of it the Stage's ledger. Of the heap in use, **the Rust heap is
  31 MiB** (heap-audit, 2 runs): the Cell's runtime threads 10.6, the Stage 6.7, the Cell's
  opening 3.9, Content 3.1, the main thread 2.4, Dynamics 1.8, the handbook 1.1, the fonts 0.6,
  the rest under 0.3 each; with 100 pictures the Cell's threads hold 24 (their fetched bytes).
  **The other 76–77 MiB are C allocations**, the same in every session (made at start): the GPU
  driver, SQLite and the native libraries, not split yet (the heap-audit build now records each
  thread's arena, and the audit every arena's resident size, to split them by thread). Resident code by crate at rest: engine 7.3, nucleus 4.4, store
  4.3, tokio 3.3, serde_json 3.1, protein 3.1, std 2.8, the Stage 2.5, C 2.3, karma 1.8, naga 1.3,
  sqlx 1.3, lince-interface 1.2, cell 1.1, Content 1.0, netlink 1.0, redb 0.9; the frontend about 8 of
  the 69.

- **P-58 — Freed heap memory given back: a trim after start-up and after Content's releases**
  (main's round 9, item 1's cut; P-56's finding). A `trim` thread (lowered, like the file
  workers) sleeps until poked, waits until the pokes have stopped for 250 ms, then calls glibc's
  `malloc_trim(0)` (the crate's one FFI call outside the audit; it now denies unsafe code instead
  of forbidding it). Content pokes it once 8 s after start (the start-up's own garbage) and when
  16 items or more were released since the last poke, checked 2.3 s after the canvas shows another
  workspace (after Content's 2 s grace; a later switch puts the check off, so a run of switches
  gives one) or after a turn of component code that released items — never in the releasing turn
  itself. `--no-trim` turns it off. **Measured** (fast-r11, 3 runs each, trim and no-trim
  interleaved in one hold): 3 s after leaving the workspace, RSS 212.6 MiB against 232.0 (cards),
  230.0 against 258.4 (pictures), 217.1 against 234.1 (one vkcube window); each trim took 2.3–4.4
  ms on its thread and returned 14–17 MiB; the switches' frames on time in all 18 runs. A trim
  asked for at the end of a no-trim run returns 17–24 MiB (the start-up's garbage, hence the trim
  at 8 s). The first version also poked from the turn-end hook at once: in the pictures session
  a trim then ran during the switch back's rebuild and 2 of 3 runs had one late frame there,
  which is why every check is now delayed. **jemalloc measured, not chosen** (`--features
  jemalloc`: the Rust heap on jemalloc, one background purge thread, 1 s decay, no lazy state; it
  needs `EXTRA_CFLAGS=-Wno-error=int-conversion` to build jemalloc 5.3 with this GCC;
  `target/next-runs/r11-jemalloc`, both with the trim, 3 runs): at rest it is lower (cards 220.0
  against 229.0 MiB, pictures 236.9 against 261.4, vkcube 224.2 against 232.1), but 3 s after
  leaving the workspace it is higher (217.5 against 212.6, 234.2 against 230.4, 220.3 against
  216.9), and its own bookkeeping is large (cards at rest: 41 MiB allocated, 59 resident, 14 of
  metadata). The C heap (72 MiB in use in that build) stays glibc's either way. With the trim 8 s
  after start, glibc's rest figure drops by the 17–24 MiB a start-up trim returns, below
  jemalloc's; so glibc with the trim stays.

- **P-62 — Overview's live previews: the Program's `overview_spaces`** (Elements' EL-51, Content's
  ask; round 10, item 1). When Overview opens, the Stage-thread job that lists each held
  workspace's saved placements (`overview::held`, P-46) also reads, in the same pass, the world
  rectangle every shown row of the workspace covers — each row of its stacking order neither
  hidden nor removed, saved or not, a program's window too: the rectangle the Stage itself fits
  into a preview (its `workspace_content`, DS-76) — so the item buttons Overview places with its
  `fit` lie over the items the preview draws. `overview::Held` is a struct (stage, boxes,
  content). On the Content thread `set_overview` sets `Model::overview_spaces` (`OverviewSpace {
  workspace: the panel's row, stage, content, boxes }`) in the same turn as `overview_items`, one
  for each held workspace with a panel row (an empty one too: it gets its live preview and no
  buttons). A bound that is not finite gives `content: None`, so the boxes' union stands in (the
  Stage's own preview is broken then anyway). Not handled: rows that move between Overview's
  opening and the preview's first fit (the Stage fits when the preview first shows, a turn or two
  later). Checks: on the null Stage, two saved cards, an unsaved row inside the content and not a
  box, a hidden saved row in neither, and an empty workspace with neither.

- **P-63 — The Stage's driver settings, and programs launched without them** (render's DR-79,
  c2115cee, in the shape `main` gave). `main` calls `lince_stage::gpu::driver_env::set_for_process()`
  first, while the process has one thread (it refuses otherwise; lince-interface then says so on
  stderr and runs with the driver's defaults): `ANV_DEBUG=no-slab` unless the environment has the
  variable (the owner's value wins, even empty). Every program lince-interface launches drops it: the
  window's `--program` children through `launch::program` (the spawner, moved out of `window.rs`
  into a file with no other dependency on the crate), and the start-up restart (P-51), so the
  restarted process sets the variable itself and knows it as its own — inherited instead, it would
  be taken for the user's and passed on to every program. The run record keeps the settings in
  effect (`driver_env`). Terminal sessions too, under `main`'s one-off in the Backend's
  `adapter::terminal`: `Program::command` puts each name `launch::driver_vars` gives (render's
  `driver_env::names()`, the variables the Stage set) into the `PtyCommand`'s environment as
  removed, before the session's own variables. Not covered: the
  engine's command runner (the owner's backend: a proposal) and Xwayland (the Compositor's
  vendored smithay; it renders through the GL driver, which does not read `ANV_DEBUG`). Checks:
  `tests/driver_env.rs`, a test binary with its own one-threaded `main` (`harness = false`): the
  variable set for the process and named by `launch::driver_vars`, absent from a program launched
  through `launch::program`; a value the user set kept and inherited. A terminal session's shell
  sees a dropped variable unset and its own value win (`adapter::terminal`'s unit test, with
  `HOME` standing in: a test binary with threads cannot set its environment).

- **P-64 — The memory audit: at rest after the start-up trim, and the C heap by thread** (round
  10, items 2 and 3). `window --switch` takes its rest sample 10 s after the run's start at the
  earliest, after P-58's start-up trim (8 s after Content starts, once its pokes have stopped for
  250 ms): round 9's came at 3–4 s, before it, so its rest figures held the start-up's garbage. The
  heap-audit build records every (glibc heap, thread name) pair a Rust block was made in, in the
  order first seen, with the live bytes of that pair's blocks — two more header bytes name a
  block's pair, and a block `realloc` moves to another heap moves its bytes — the heap read from
  glibc's chunk header (the size word before every block: 0x2 mapped on its own, 0x4 a thread
  arena's, whose heap starts on a 64 MiB boundary; else the main heap). It replaces round 9's
  latest arena per thread name, which named one arena for a name shared by several threads (of
  the four `sqlx-sqlite-worker`s, the last). `scripts/memory-heaps.py` joins each heap's resident
  memory (the audit's `arenas_kib`, the main heap's group) with its pairs: resident less the Rust
  bytes is the C allocations and free memory of the threads that used that heap (an arena left
  at a thread's exit goes to the next new thread, so a heap can name several); a heap that no
  Rust block names belongs to threads that make none (Mesa's queue threads); blocks mapped on
  their own are glibc's `mapped_blocks` less the Rust ones. `memory-audit.sh` takes a variant's
  `NAME=VALUE` options as that run's environment (`slab=<bin>,ANV_DEBUG=`: DR-79 off).

- **P-65 — A kept create-only grant is kept read-write once its file is made** (Content's
  create-only file grant, `main`'s one-off, 01e55ad3: `FileMode::Create`, the engine's
  `Mode::Create`). The kept record is written when the grant is minted, so it says "create"; the
  engine refuses to restore a "create" grant once its file exists, so after the first save a
  restart would lose the user's grant to the file they made. The `file-grants` thread registers
  `FileGrants::set_on_created` when the Cell opens (the engine calls it on the saving thread after
  the file is made); the token comes back as a message to the thread, which sets that kept
  record's mode to read-write and stores the kept file again (atomically, as every change). A
  token that is not a kept "create" record changes nothing. Checks: the record rewritten and
  restored with its file after a restart, another record left as it was (unit; the engine's own
  test covers its half).


- **P-66 — `CAP_SYS_NICE` used at start and never passed on** (`05u` #37, the owner's decision of
  27 November; the Seat workstream under `main`'s one-off). In park mode the session's binary may
  hold `CAP_SYS_NICE`: the park module's `programs.lince-park.gpu.priority` gives it through a
  `security.wrappers` entry. It is used for the Stage's GPU queue (the ladder REALTIME → HIGH →
  MEDIUM, D-83, when the device is made on the raised Stage thread) and for the frontend's nice
  values (P-28's plan: the Stage −10, Content and Dynamics −5, the backend normal; no real-time
  scheduling, which could starve the desktop). The NixOS wrapper raises the capability into its
  inheritable and ambient sets before it execs the program, so every program the program starts
  would inherit it. `caps::clear_inherited` runs on the main thread right after the start-up
  re-exec, while the process still has one thread:
  - it empties the ambient set (`PR_CAP_AMBIENT_CLEAR_ALL`) and the inheritable set (`capset`),
    and keeps the permitted and effective ones. Capability sets are per thread and a new thread
    copies its creator's, so no later thread holds an inheritable or ambient capability, and
    what any of them starts holds nothing;
  - it runs after the re-exec, which needs the ambient set: the restarted process holds the
    capability only through it. A binary with file capabilities gets them again at the re-exec;
  - without any capability it changes nothing, silently, and everything falls back (the ladder
    to MEDIUM, P-28's plan to lowering the backend).

  The program keeps the capability in its own permitted and effective sets for its lifetime, as
  the GNOME and KDE compositors do. It uses it only at start. Dropping it from every thread after
  start would need each thread to drop its own copy. The run record's `priorities` gains
  `queue_priority`, `capabilities` (the sets at start and after the clear, the thread count then,
  whether anything is still passed on) and `children` (each running child's name, nice value and
  capability sets). `tests/children.rs` (harness = false) takes the wrapper's state in a user
  namespace: a launched program holds the capability without the clear, and nothing after it,
  from the main thread and from a later thread (no `CapPrm`, `CapEff`, `CapInh` or `CapAmb` bit).

- **P-67 — Launched programs start at the process's base priority** (`main`, 27 November). A nice
  value is a thread's own, and a new process or thread copies its creator's. A program started
  from the raised Stage thread would run at −10, as Xwayland did, and from Content's at −5.
  `launch::remember_base_nice` keeps the process's nice value at start (in `main`, before any
  thread is raised). `launch::at_base` runs a start with the calling thread at that base and then
  gives the thread its value back. What it starts begins at the base with no window in between;
  setting the child's value after it started would miss what the child started meanwhile (its
  threads, `xkbcomp`). Lowering the thread needs no grant; raising it back needs the grant that
  raised it, which a raised thread has. Covered starts:
  - Xwayland (`programs.rs`, the Stage thread);
  - the window's `--program` children (`window.rs`, the main thread, already at the base);
  - terminal sessions already started at the base: their reader thread takes P-28's `Normal`
    before it spawns.

  The Stage's own worker threads (upload, images, imports, splats, pipelines, capture,
  world-effects) would also inherit the Stage's −10 under a grant, above Content's −5, where
  `05n` §7 ranks workers normal. So `Plan::apply` also marks a raised thread `SCHED_RESET_ON_FORK`
  (`priority::reset_on_fork`, one `sched_setscheduler` through `libc`, `main`'s approval): a
  thread or process it starts begins at nice 0 when its own value is below 0, which is the base
  in a session started at 0. The thread keeps its policy (`SCHED_OTHER`) and its value. The flag
  is not inherited, so a worker's own workers are unmarked. `at_base` stays the exact guarantee
  for programs, whatever the base. Tests (`tests/children.rs`):
  - a program started through `launch::at_nice` from a thread below the base starts at the base;
  - a thread raised by `Plan::apply` is marked and its worker is not;
  - with a grant, the raised thread's worker and the program it starts read nice 0.

  The base-priority checks need room under nice 19, so the shared build guard (nice 19) skips
  them. The nice-0 check needs the grant itself: a capability in a user namespace does not lower
  nice values. The test says what it left out, and the owner's TTY run with `--priority` shows
  the real case in the run record: `stage` at −10, `content` at −5, the workers at 0.

- **P-68 — `window --host drm`: the displays themselves, wired minimally** (`main`'s approval, 27
  November; Seat's one-off). `--host nested|drm` (default nested; not with `--back-to-back`). The
  Stage thread's third branch calls `lince_host_drm::open(DrmConfig::from_env(), DeviceConfig {
  wsi: false, .. })` after the thread took its class, so the queue's ladder runs on the raised
  thread with the capability. It then runs the same `run_stage` as the other hosts, so the
  compositor, Xwayland and `--program` work unchanged. A failure to open the displays is printed
  before the thread ends. The run record gains `host` (the host's own counters: on the displays,
  each output's frames, flips, direct and overlay frames and plane tests, and the GPU's clock
  floor read only, host-drm's H-26). The floor is never set by lince-interface: the session's unit
  sets it (`05u` #41). Never run here: the owner's live desktop owns the displays. It is checked
  by building, by host-drm's mock tests and by the nested and headless paths unchanged. The
  owner tries it in a real Park session.

- **P-69 — The boards in the program: installed, their notification elements as defaults, their
  components from the store with their view state saved** (`main`'s round 11, item 1; Boards' API and
  contracts; `05u` #38; parity N, C, A, O). `boards.rs`, `saving.rs`, `store.rs`.
  - **Installed** in Content right after the field catalogue (`boards::install`), with one notice
    log subscription for every bell, panel and toast stack: each workspace has its own three (N33)
    and they share the log, so a toast shows in each and closing one closes every copy.
  - **The notification elements are defaults**, ordinary pinned placements seeded once per
    workspace (P-31's rule, marker `notifications.seeded`, so a removed one stays removed): a new
    workspace gets them with its other defaults (`elements::seed_ops`), an earlier one at start
    (`store::seed_components`). The bell (48 × 48, the corner layer) is revealed by the corner mark
    with the toolbar's 1 s delay, after the toolbar's controls (offset [676, −4], its button level
    with the toolbar's), and "Always show controls" shows it too. The panel (420 × 640) sits 16 px
    from the right and 12 px from the top in the menu layer (N7: above the toolbar and the edit
    panel), shown always: closed, it draws nothing and takes no input. The toasts (376 × 480) sit
    16 px from the left and 64 px from the bottom, above the corner controls and under the edit
    panel (N29).
    - Gap (N1): the bell's parity place is inside the toolbar, before the Edit toggle. The toolbar
      is Elements' element and hosts no other component's control, so the bell is its own element beside
      it, which the user moves or removes like any element.
    - Gap (N7): a pinned element has a fixed size, so the panel's height no longer follows the
      output's (its bottom 8 px above the bell). 640 fits a 768 px output under the 12 px margin,
      and the user resizes it.
    - Known issue: the Stage keeps a revealed element shown while the pointer is on it or its
      trigger, so with the pointer on the toolbar the bell hides after 1 s while the toolbar stays.
      Asked of shell through `main`: elements revealed by one trigger keep each other shown.
  - **Restored through the additions' path**: `store::restorable` takes the components' default kinds
    and `adding::place_with` resolves a reveal's trigger among the elements placed before it (the
    corner mark); `store::declare_in` declares them.
  - **The store adds three components** (the Castles group): the calendar, 840 × 680 (C72); the
    assertion view, 900 × 680 (A45); the ontology, 520 × 540 (O1). A new assertion view's Protein
    is "Assertion list" (A6) written as a query the adapter reads, every Record, at most 100:
    `{"source":"record","limit":100}`. Boards' `DEFAULT_QUERY` is a name, not a query.
  - **View state saved as placement settings** (`saving.rs`, for any component). At the end of each
    Content turn in which component code ran, each watched item's reader gives its settings, and what
    changed goes out as `SceneOp::Setting`s in one batch of group 0: no undo step, as a camera.
    Nothing runs at rest; a turn pays a few peeks and comparisons per watched item.
    - The calendar (C74): `calendar.year`, `.month`, `.start`, `.end`, `.setting-end`, `.area`
      (name, query) and `.zone`.
    - The assertion view (A41): `assertions.query` and `assertions.chosen` (concept id, name).
    - A setting that does not read restores as a new item's (C75, A42).
  - **Today**: `Boards::set_today` with the local date (chrono, as the backend's crates read local
    time) at install, then at the next local midnight through one Content timer at most an hour
    away. Content's clock is monotonic and stops while the machine sleeps, so a midnight slept
    through is seen within an hour of waking.
  - **The Areas a calendar links** (C54): the Protein Areas declared in the workspace the first
    output shows (`boards::note_area` at their declaration, `boards::shown` at each switch).
  - **Events between components** (`05ac` §4, Lince's essence). Opening edit mode emits
    `edit-mode-opened` and the panel closes (N6). `notifications-opened` turns edit mode off (N6).
    `open-information` opens edit mode at the edit panel's Information page (N17). Not wired yet:
    `open-record` (Records' Record view, as it lands), `edit-query` (no Protein editor yet),
    `Date selected` (a date field's picker).
  - **The pattern for every component crate** (`main`, round 11), mirrored by Records and Life:
    - one line in `store::COMPONENTS`: the kinds it builds, which are its defaults, how one is
      declared, and its seed marker and ops;
    - its store entries in `store::KINDS`;
    - its fields in `fields::FIELDS`, checked with every component crate's `FIELDS` by
      `every_component_field_has_an_id`;
    - its view state through `saving::watch`;
    - its installation in `window::run`'s Content set-up.

- **P-70 — Overview's items again after a carried-out move** (shell's DS-81, OV29). After every
  move it carries out (checked or not, from the command or from a drag between previews), the
  Stage thread gives Content Overview's items and live previews again: `Ext::moved` makes one pass
  over the placement table (`overview::held`) and posts the result through Content's poster, which
  Content hands the extension at start (`Adder::content`). Moves are rare. While Overview is
  closed nothing shows the result and its next opening asks again, so no open state is tracked
  (the workspace components do not expose it). `PREVIEW_MOVE` needed nothing else: the extension
  already checks every queued move with `Scene::can_move` and refuses it under its own command.

- **P-71 — Undo receipts beside the journal's scene** (`main` approved the design, round 11; `02f`
  §15; the scene's `UndoHistory`). A deviation from `02f` §15's "the Stage keeps ≤ 16
  UndoReceipts": the Stage holds no copy of the saved scene, and an inverse needs the old state of
  every op (a removed placement's whole content, its Area record and settings; a setting's old
  value), which only the journal's copy has.
  - The journal thread records the guarded inverse of every applied op of a batch whose group is
    not 0, one receipt per group (at most 16 receipts and 16 MiB). Group 0 is never undone:
    cameras, outputs' records, view state, the purge, seeds.
  - Each receipt carries a label named from the scene before the batch applied (`undo::label`):
    the heaviest change names it, so "removal of 'Kanban'", "move of 3 items", "move of 'Notes' to
    'Daily'", "resize of …", "change of workspace '…'".
  - `Sender::undo(redo)` is answered in queue order, after every batch its sender pushed before,
    so a just-saved drag is undone at once. It applies each inverse whose expected state still
    holds, newest first, and reports the rest as conflicts left alone (R20). It journals what
    applied as one unit of the action's group and records those ops' own inverses as the redo
    receipt (`UndoHistory::undo_into`).
  - Any new user action (a batch of a group other than 0) clears the redo history. The history
    lives in memory for the run.
  - The newest labels are kept for the palette (`Journal::undo_labels`), updated before an answer
    leaves.
  - Not yet (the Program's side, part 3, against a stand-in until shell's `Stage::replay`): the
    command, the replay onto the Stage and Content, and `main`'s conditions (per feature, never
    destroying user data, a notice with Show for an undo off screen).
  - Tests: scene `an_action_is_named_by_its_heaviest_change` and
    `an_undone_action_is_redone_and_undone_again_with_its_label`; journal
    `an_action_is_undone_redone_and_journaled` (ordering, labels, redo cleared, group 0, recovery).

- **P-72 — The threads' drafts kept beside the workspace** (Boards' T84, T85; `main` agreed the
  plan, round 11). `drafts.rs`; `Boards::drafts()`.
  - **The file**: `<data>/thread-drafts.json` (never the owner's Lince data: runs use the dev data
    directory and tests a temporary one), version 1, one entry per thread (its text, mentions as
    byte ranges and Records, attached parts as the backend's `MessagePart` JSON).
  - **Saving**: whenever the drafts' revision moves, at most every 250 ms, through one Content
    timer, so a burst of typing copies the drafts once and never per keystroke. A lowered writer
    thread writes the newest list beside the file, owner-only, then renames it over the file and
    syncs the directory.
  - **Restoring** at start (the file read before Content starts, off its thread): Boards' `restore`
    refuses a draft over its limits, and each refusal becomes a notice.
  - **A file that does not read** (not a regular file, over 16 MiB, invalid) is kept untouched,
    and nothing is saved that run; the notice says so, as the notice log does with its own history
    (N42).

- **P-73 — F5's effect records from the adapter, and the adapter's computed subscriptions as
  plug-ins** (`main` approved the plan and the one-off in the adapter, round 11; the 3D
  workstream's DW-28 to DW-31, stage DS-83).
  - **The data.** No Protein predicate selects Records that have an extension, and including the
    extension in every Area's query would cost every card a join. So the adapter answers a query of
    its own, `{"effects":"lince.wgsl"}` (`adapter/effects.rs`): every live Record with a
    `lince.wgsl` extension, a row each with `uid`, `extension` (the JSON text) and `quantity`.
  - **Its cost.** One computation is an index range over the extension table
    (`record_extension_namespace` is on (namespace, record_uid)): as many rows as there are
    effects, plus their quantities in one query. It is computed again only for a sync event that
    can change it, the dependency index's rule (D4):
    - a fact whose payload names the `lince.wgsl` extension (set, changed, cleared);
    - a quantity change or a deletion of a Record already in the result;
    - a refresh after missed facts.

    Any other batch costs a look at its facts.
  - **The machinery factored out** (`main`'s request: Records and Life add their own queries).
    `adapter/computed.rs` holds what Boards' queries, Sand packages and the effects shared: a
    feed per subscription, one computation at a time (again once if a change came meanwhile),
    acknowledgements, demand, resynchronisation, unsubscription, the notice log listened to while
    a subscription shows it, a failure closing the subscription with why.
    - Each component plugs in a type implementing `computed::Query`: `concerns(event, rows)`, with the
      newest rows for a rule on the result's members; `rows(engine)`; `reads_notices()`.
    - The component adds one parse branch in `Adapter::request`'s `Subscribe` arm calling
      `computed_subscribe`.
    - Boards' `concerns` rules are unchanged: the notice log follows its log, a month follows
      facts and the forecast, the rest follow facts. A sync event that changes no data (the
      ephemeral tick, presence) concerns none.
    - Which subscriptions an event concerns is decided before the session takes the event and
      computed once it has handled it.
  - The Content side (items given their effects, the editor, the albedo rule) follows.

- **P-74 — Components hosted in other components' views: `lince-component-hosts`, a contracts crate**
  (`main`'s design, round 11; Boards' B-45 and B-52).
  - **The crate.** `crates/component-hosts` holds only keys (newtypes around the call) and handle traits,
    no logic, and depends on `lince-content` only. The hosts (components, lince-records,
    lince-life) depend on it and look a part up with `World::ext::<Key>()`. The providers
    (lince-boards, lince-life) do not: the Program adapts their own functions into the shapes when
    it installs them (`boards::install_hosts`).
  - **Its first keys**, all installed from Boards' functions:
    - `AssertionEditor` (saved mode: the Record card, the full Record view);
    - `AssertionDraft`, with `AssertionDraftHandle`'s take_json, set_disabled, clear and entries,
      each entry as plain JSON (a creation form);
    - `DatePicker` (a Record's start or due date).
  - **Adding a part** is three small edits: a key in the crate, an install line in the Program, a
    lookup in the host. Component workstreams add keys through `main`.
  - **The Record card** shows the hosted editor, editable, in place of the assertions' text when it
    is installed, and the text without it (components' `card.rs`, main's one-off).
  - **The call window** (Boards' B-51) is a default element with its own marker
    (`communication.seeded`), so the workspaces that already had the notification elements get it
    once. It is a second boards line in `store::COMPONENTS`: one component can bring several sets of
    defaults, each line a set. It is pinned at the top right like the notifications panel, 500 ×
    640, in the panels' layer, under the notifications panel, and draws nothing while closed;
    the threads' call bars open it (`open-call`).

- **P-75 — Todo and Kanban in the store; the built-in components' own settings saved** (round 11, queue
  item 4; `05ah` #34, C-108; the saver of P-69). `component_settings.rs`, `store.rs`.
  - The store adds the Todo (520 × 540, Sands, as the product's) and the Kanban (4,760 × 720, the
    design's board, `05e` §12).
  - Saved as they change, and restored when the item is declared again:
    - a Todo's settings: `todo.protein`, `todo.show-ids`, `todo.new-task`;
    - a Kanban's query (`kanban.query`). A new board's query is plain Records with the concept
      "task", by due date, written as a Protein the adapter reads;
    - an editor's picked file (`editor.source`, through its kept grant).
  - A setting that does not fit the component's bound reads as a new item's.

- **P-73, continued — F5's Content side** (`effects.rs`).
  - **Matching.** Content holds the effects query's rows. One computation gives every item that
    shows one of those Records its effect: an Area's card or a Record card, by its `record`. It runs
    when the rows or their cells change or the Stage places items, never per frame, and hands the
    Stage only what changed (shown, a new program, hidden) through the extension
    (`Adder::effects`). The extension shows each effect on every output's canvas view; the Stage's
    scheduler draws it only where its workspace shows, and only once for a program that never reads
    its time.
  - **The program.** The selected program is the extension's default effect, by the rule its
    quantity matches, else the fallback. The new core's subset takes `fn shade(uv, t)` and no
    resources, while the product's programs read `ShaderInputs`. So such a program's `shade` is
    renamed on its own line, and a `shade(uv, t)` is appended after the user's last line that calls
    it with the product's inputs: the time from `t`, the Record's quantity and the item's size as
    constants, the rest zero.
    - The user's lines keep their numbers, and the report is `(record, source_revision(user
      text))`, so the code editor showing that text marks the findings where the user wrote them.
    - A quantity change is a new program until the Stage takes inputs (`set_effect_inputs`, queued
      for the 3D workstream).
    - The product's own programs pass the subset's check once rewritten (test).
  - Mesh effects in a spatial workspace (the albedo rule) and volume effects wait. Albedo needs the
    Stage to map a material's id to its World slot (an accessor in World and the Stage). The editor
    is next.

- **P-71, continued — undo's part 3** (shell's DS-84, e1ef1639). `undo.rs`; the extension; the
  table's `edit.undo` (Ctrl+Z) and `edit.redo` (Ctrl+Shift+Z), mapped to the Stage's
  `UNDO`/`REDO`, so the palette and the keys reach the Stage's queue.
  - **The order of an undo.**
    - The extension takes the Stage's undo requests each turn after the workspace moves. It holds
      them while a move is being checked: an undo must follow the action it undoes.
    - It asks the journal on the Stage's own lane (the shared sink, so the answer follows every
      batch saved before it), and waits for the answer on a thread of its own.
    - It replays the answer in shell's order: `Stage::replay` over the whole list, then the
      Program's share in order (a removed placement placed again through the additions' path with
      its id, settings and Area; an added one removed with `Stage::remove_unsaved`), then
      `Stage::replay` again for the ops that named a placement placed meanwhile.
    - Content then declares what came back and removes what went: placements only, never a Record.
  - **What the user reads:** "Nothing to undo."; "N changes were not undone: they changed since.";
    an undo touching no shown workspace names it ("Undid move of 'Kanban' in workspace
    'Daily'."); ops the live state cannot show yet (settings, workspaces' own values, 3D records)
    show from the next start, which a notice says.
  - Not yet: the notice's Show action (Content's notices carry no action yet), and the palette's
    label from `Journal::undo_labels` ("Undo move of 'Kanban'").

- **P-76 — Runs: long work with progress, a Stop and data at its end** (Content's C-122, agreed
  with Life; `main`'s one-off in the adapter). `adapter/runs.rs`; the adapter's `Run` and `Stop`
  arms.
  - **Plugging in.** A component plugs its runs in like its computed queries: a parser in its adapter
    file, listed in `runs::RUNNERS`. The parser gets the spec, the Record the run is about and
    Content's id → uid for the Records the spec names (Life's simulation names up to 32 rules), and
    returns a `Run`. A spec no component reads is refused with a receipt.
  - **Each run is its own task**, never awaited in the request loop, so a Stop is never queued
    behind a run. At most four previews run at once (Life's Q4).
  - **Stop ends the work**, not only its display. It sets the run's flag, which blocking work
    checks at most about 10 ms apart, and aborts the run's task at its next await.
    `Receipt::Stopped`, with the newest partial result, goes out at once, and a stopped run's end
    is never reported. Test: blocking work returns and does nothing more.
  - **Progress** is latest-only. It wakes the loop only when none was waiting, and goes out at most
    once per 16 ms per run, through a timer that runs only while progress waits. The newest one
    not sent goes out before `Receipt::Done`, which carries the run's data (a `Reply` the component's
    crate types) or its error.
  - **A reading that follows the data** (Life's K48, K50) waits in `RunCtx::changed`. It resolves
    at the first data event after the version the run last saw, so a change between two
    evaluations is not lost. The adapter bumps the version on facts and refreshes, and only while
    runs are under way.
  - Karma's Simulation service (`simulation::karma_preview`) is installed when the adapter starts.
    Its preview yields after every step, so an abort ends it at its next await.

- **P-77 — Shell's arrangements and per-item states at load; C2's commands** (stage DS-85 7dadd805,
  DS-86 cfb7066c; agreed with shell, round 11).
  - **At load.** Each workspace's saved arrangement goes to `Stage::set_arrangement` once its
    members are placed (the shown one in `window.rs`, the others in `spaces::place`). An undo of an
    arrangement lands through `Stage::replay`.
  - **Whole flags.** Each placement's whole flags go to `set_item_flags` after its id and pin: an
    addition, a restored placement, a default element, a 3D carrier, and a window's saved place
    through `set_window_flags`. The Stage applies floating, minimised, maximised and fullscreen,
    and saves the user's toggles only for the rows given flags. The Program no longer maps
    maximised and fullscreen to fills. An element now carries its flags, not a fill. Not yet given
    flags: the relation Area and its saved members (`window.rs`).
  - **The table.** The product's commands now run on the Stage: the Tiled view, the tiling toggle,
    the width's cycle, directional focus and move (hjkl and arrows), floating, maximise,
    fullscreen and windowed fullscreen. New commands without the product's ids, Desktop scope:
    `layout.free`, `.columns`, `.row`, `.column`, `.grid`, `item.cycle-width-back` (Mod+Shift+R),
    `item.minimize`, and `item.move-*-arrow` (Mod+Shift+arrows, as niri does).

- **P-78 — F5's editor: a Record's effect program in a code editor, previewed as it is typed and
  saved into the Record** (`main` approved the plan in round 11; R33, `05g` §16, stage DS-83,
  components' `save-document` hook e2fa2cdb). `effect_editor.rs`, `effects.rs`,
  `adapter/effects.rs`, `adapter/actions.rs`.
  - **The item.** A native kind `effect-editor`, never offered by the store: an editor is always
    of a Record. Any component opens one by emitting the named event `edit-effect` with the Record's
    `RecordId`; the command `effect.edit` ("Edit the selected Record's effect", Interface scope,
    unbound) opens one for the first selected item that shows a Record. It is one line in
    `store::COMPONENTS`, the Program's own component on the component crates' seam.
    - Saved by the Record's uid (`effect.record`), with its id (`effect.id`) for a Record no
      result has named yet, and the program's name (`effect.program`). Declaring it interns the
      uid, so the adapter can name the Record of a save from the first request.
    - `store::restorable` now restores every kind a component crate builds, not only the store's kinds
      and the default elements. Before, what an event had placed — Records' full Record view too —
      was saved and never came back after a restart.
  - **What it edits.** One program of the Record's default effect: the one its quantity selects
    when the document opens (the rule it matches, else the fallback), kept by name from then on.
    One document per Record (`editor::effect_doc(record)`), shared by every editor of it.
    - A Record with no effect opens on a starter program in the product's contract
      (`shade(uv, inputs)`), which both checks accept (test). Its first save makes a surface
      effect of that one program.
    - Gap: the effect's rules, its other programs, its mode and its numeric bindings have no
      editor yet; that is the Record components' shader editor, to be built on this document.
  - **Live preview.** At the end of each Content turn in which a document's text moved
    (`World::on_turn_end`: one comparison per open document a turn, nothing at rest), the text
    becomes the candidate of every item that shows that program (`effects::Installed::preview`),
    through the existing `Change::Show`, which the Stage takes as `set_effect_source`: the last
    working program stays on screen until the new one is ready, and a failed one leaves it (R33).
    - The report is `(record, source_revision(text))`, so the check's findings come back for
      exactly that text and the editor marks their lines.
    - A Record with no effect yet shows the program being written.
    - When no item shows the program (no card of the Record, or its quantity selects another
      program), the Stage checks nothing. The World's check then runs on a Content worker and is
      reported through the same `ShellEvent::EffectChecked`, so the editor always marks findings.
    - The preview is checked as the new core's subset checks it; a save is checked as the product
      checks it (the engine's `Extension::validate`). They can differ, and a save's refusal says
      the product's reason.
  - **Saving.** Ctrl+S reaches the Program as the editor's `save-document` event. The action
    `save-effect` carries the program's name, its text and `base`, the revision
    (`source_revision`) of the saved text the document stands on. `adapter::effects::Save::action`
    writes it and `actions::parse` reads it back (test).
    - The adapter reads the stored extension when the action runs, replaces that one program,
      raises the revision by one and sends the engine's `SetExtension`. Whatever else changed in
      the extension meanwhile is kept.
    - **A deviation from the hand-off's "revision current + 1 from Content's copy":** the
      extension's revision changes with any change to it, so Content's copy can be behind without
      any conflict in this program. The save is refused only when this program's saved text is no
      longer the one the document stands on: "The saved program changed since it was opened here.
      Save again to replace it." Saving again then sends `replace`. Nothing is overwritten
      silently, and the user has a way forward without a reload command.
    - **Changed.** The heading above the editor names the Record, the program and where the text
      stands: nothing while it is the saved text, "changed, Ctrl+S saves", or "not saved yet" for a
      Record with no effect. A refusal leaves the heading as it is and puts "Not saved: {why}" on
      the editor's status line; the text is kept. The code editor has no changed mark of its own,
      so the heading is the Program's.
    - Saving the saved text sends nothing.
  - **A saved program that changes under the editor** (another device, another editor of another
    Cell): a document without changes of its own is opened anew on the saved text; one with
    changes keeps the user's text, and its next save is the refusal above.
  - **Removing the last editor of a Record** closes its document; its unsaved text goes with it,
    and what shows the Record's effect shows the saved program again.
  - Syntax colours are the Rust-like ones (keywords, comments, numbers): the code editor has no
    WGSL set. Asked of Content through `main`.
  - Tests: `effect_editor::tests` (the stage double: opens once the query answers, typing shows
    on the card with the typed text's report, a refused save stays changed, a changed program is
    replaced by saving again, a save that goes through, the last editor closing; the settings
    round trip; the starter under both checks), `adapter::effects::tests` (one program replaced
    at the next revision with the rest kept, refusals, a first save), `adapter::actions::tests`
    (the action read back whole), `store::tests` (what an event placed is restored).
  - Not yet: the albedo rule (below), mesh and volume effects, `set_effect_inputs`.

- **P-79 — What the Program says in a line: `World::notices` said through the transient notice;
  undo's Show; the palette's undo names** (`main`'s rules of round 12; Elements' EL-50 notice,
  extended under main's one-off; P-71's "not yet"). `notice.rs`, `undo.rs`, `workspace.rs`,
  `commands.rs`.
  - **The finding.** Content keeps short messages for the user in `World::notices`. Only the
    Program (16 places) and the code editor (a refused file pick) push them, and nothing showed
    them: "Nothing to undo.", the workspace limit, a failed save of the shortcuts and the lesson
    engine's messages went unseen.
  - **The drain.** At the end of each Content turn in which component code ran, the lines pushed since
    are taken and said through the workspace components' notice (`refused::say`): the ordinary element
    pinned at the bottom centre that already says a refused command's reason, gone ten seconds
    after its newest message or at Dismiss. `main`'s rules:
    - each notice is said once (the lines are taken);
    - the lines of one turn are said together, in order, one under the other, and none is cut;
      what the notice still shows — earlier lines, or a refusal's reason — stays above them while
      the notice is there, up to three earlier lines;
    - a turn without lines pays one emptiness test, and nothing runs at rest;
    - the text is a polite live region named "Notice", so a screen reader says it when free. A
      refused command stays assertive under its own name.
  - **Why not the notification log.** `05ac` §4 has the interface report notices into the log that
    the bell, the panel and the toasts show, and they stay until closed. These lines answer what
    the user just did and are stale seconds later; as toasts they would pile up and fill the saved
    history. Reports the user did not just cause (a drafts file that does not read) belong in
    the log: not moved yet.
  - **Undo's Show.** An undo or redo that touched no shown workspace says "Undid move of 'Kanban'
    in workspace 'Daily'." with a "Show" button, which shows that workspace on the first output's
    canvas (the first one touched, when several). The button stays while its line shows and closes
    the notice once pressed. The notice's action is Elements' `NoticeAction`, added under main's
    one-off.
  - **The palette's names.** Undo and Redo are listed by what they would do: "Undo move of
    'Kanban'", "Redo removal of 3 items"; their plain names when there is nothing. The journal's
    thread keeps the newest labels current (`Journal::undo_labels`). The workspace model reads
    them at the end of a Content turn in which component code ran — opening the palette is one — and
    sets the palette's rows again only when a label changed. A turn pays one short lock and a
    comparison.
    - Gap: a label read in the turn the palette opens can be one action behind, when the journal's
      thread has not yet taken a batch the Stage saved in the same instant. The next turn corrects
      it.
  - Tests: `notice::tests` (lines said once, in order, in one notice; an action stays with its
    line and closes the notice; a turn's lines never cut), `undo::tests` (only the line that names
    the workspace offers Show), `commands::tests` (the names), lince-workspace's
    `rn_a_message_of_the_programs_offers_its_action_and_is_named_a_notice`.

- **P-80 — Flags for the relation Area and its saved members** (P-77's "not yet"; stage DS-86).
  `window.rs`. The relation Area and each of its saved members get their placement's whole flags
  through `Stage::set_item_flags`, after their id, like every other saved placement. The Stage
  applies floating, minimised, maximised and fullscreen at load and, from then on, saves the
  user's toggles for them; before, a toggle on a relation card or on the Area itself was applied
  for the run and never saved. A member saved maximised now opens maximised.
  - The placing is one function, `place_relation`, so it runs on the null Stage in a test.
  - Tests: `window::tests::the_relation_area_and_its_saved_members_keep_their_flags`.

- **P-81 — The lesson engine, second slice: a step's operation confirmed by what the components
  report** (queue item 5; Boards' B-46, `05ah` #35; TU16–TU21). `lesson.rs`.
  - **The names.** Components report what the user did as named operations
    (`World::report_operation`). `lesson::performs` maps each name to the practice operation it
    performs, with the component crates' own constants:
    - the notifications' "open the notifications panel" → `ShowNotice`; "close a notification
      toast", "delete a notification", "delete all notifications" → `DismissNotice`; closing the
      panel maps to nothing, since it keeps every notice (N10);
    - the calendar's "open a dated Record" → `OpenDatedRecord`; the threads' "send a message" →
      `SendPracticeMessage`; the assertion editor's "apply an assertion" → `ApplyAssertion`;
    - the ontology's five (a vocabulary, a concept, a parent, an assertion, an identity) →
      `ReadVocabulary`, as B-46 says;
    - the Todo's "complete a task" and "undo a task" → `CompleteTask`, `UndoTask`.
    - Life's "simulate unsaved rules" → `PreviewRule` (Life: the name is reported once a run is
      confirmed). Life's "complete a scheduled entry" performs none of the lessons' operations.
    - Not reported by any component yet: the stopwatch's Start and Stop, a rule saved or paused in
      Karma, commands. Life suggests the names "start the stopwatch", "stop the stopwatch", "save
      a rule" and "pause a rule" for its next round.
  - **The reports are taken at the end of every Content turn**, lesson or not. Before, nothing
    took them, so `World::ops.done` grew for as long as the program ran. A turn without a report
    pays one emptiness test.
  - **TU17.** A report that performs the current step's operation, while the practice workspace
    is the one shown, is its result seen. The card says so, and the next Next records the step
    Practiced without doing it again. Without Next the step does not advance.
  - **TU18, TU19.** Otherwise Next or Perform:
    - performs the operation where a sample can be made here. Only the notice samples can: the
      sample notice ("The prepared sample action was confirmed.", source "Instinct practice
      {session}") is reported to the notice log, so it toasts, and `DismissNotice` dismisses it
      there. Dismissing before showing says "Open the sample feedback first, or Skip.";
    - else waits for a component to confirm it ("Waiting for the feature to confirm the result…"),
      and a report then records the step Practiced at once. After 30 s without one the failure
      line shows with Retry; a report that comes late still confirms it.
  - **TU20.** Off the practice workspace no report counts, and Next on such a step says "Return
    to the practice workspace, switch to Free or Close."
  - **The sample notice goes with the lesson** (TU29): on Keep, Discard, the release shortcut, a
    trashed practice workspace and a new start.
  - **What still says "not on the new core yet":** every operation no component reports (88 of the 97).
    Skip records it Unavailable, as in the first slice.
  - **Gap, deliberate:** the samples that change Records (a task to complete, a Record to assert
    on, a thread to write in) wait for the sample Cell (TU4). Until then Next never performs such
    an operation: it only recognises that the user did it. A lesson's text may ask for a sample
    that is not there; practising must not be pointed at personal Records.
  - Not in this slice: the operation-to-control table and the cut-out (TU13–TU15), Assisted's
    gating, the sample Cell and sample objects (TU4, TU5), recalling foundations (TU8).
  - Tests: `lesson::tests` — the names; Next performing the notice samples and waiting for a
    component; a result seen before Next; a late report; the sample notice cleaned up.

- **P-82 — The desktop session: `window --session`, "Log out of Park", and a package of the new
  core for the Park module** (queue item 6; `main`: prepared, not switched to; P-66 to P-68).
  `config.rs`, `window.rs`, `workspace.rs`, `commands.rs`;
  `institute/packaging/linux/park-next.nix` and `park-next.md`; one attribute in `flake.nix`.
  - **`--session`** is the new core as the desktop: no script, other programs' windows and
    Xwayland, on the displays themselves (a later `--host nested` tries it inside a running
    compositor), and no end until the user logs out. `--seconds` is not read.
    - The main thread sleeps on a channel until "Log out of Park" or the Stage's own end (a guard
      in the Stage thread sends when it returns, fails or unwinds). A session at rest wakes
      nothing for it.
    - Logging out ends the run as any run ends: the Stage stops, the cameras are saved, the
      journal closes.
  - **"Log out of Park"** (`session.logout`) runs in a session only; in any other run the palette
    still says it needs a Park session. The other Park commands stay unavailable.
    - Its key is Mod+Shift+E, bound in a session only (P-84).
  - **The package** `lince-interface-park` builds `lince-interface` (the workspace's `fast` profile, the
    engine's compiler wrapper as CI's) and installs `bin/lince-park-session` and the session's
    desktop entry, which is what the Park module asks of a package.
    - `flake.nix` gets one attribute among the Linux-only packages. Its dependencies are the
      ones the flake's own package vendors (`cargoDeps`), so no hash is written twice.
    - It declares `passthru.lincePark.clearsInheritedCapabilities = true`, so the module's
      `gpu.priority` leaves the capability with it.
    - The launcher keeps the new core's data apart from today's Lince
      (`$XDG_DATA_HOME/lince-interface/park`), names the packaged handbook as `LINCE_CONTENT`, fills
      the data directory at the first start (`lince-interface fixtures`), starts the programs listed
      in `session-programs`, and leaves out the module's `--directory`, which names today's
      Lince's Cell.
    - Nothing selects it: `programs.lince-park.package` keeps its default. The owner's system
      configuration is untouched.
    - **Evaluated, not built here** (`nix eval`: a derivation named `lince-interface-park-0.8.0`,
      `lincePark.clearsInheritedCapabilities = true`, `providedSessions = [ "lince" ]`). Building
      it is an optimised build of the whole program in the nix sandbox, outside the build slice
      that keeps builds from the owner's desktop.
  - Not yet: a launcher and a chosen terminal, a clean stop on SIGTERM, the screen locker.

- **P-83 — Custom Castles carry their items' 3D records** (queue item 5's second part; J-24,
  P-37, P-47). `castles.rs`, `adding.rs`, `spaces.rs`.
  - **Captured:** each taken placement's own record (a light's, a terrain effect's, a model's or
    splat cloud's) and the material its slab shows (its `3d.material` setting), as the Castle's
    own material. The Castle file is the journal's snapshot format, which already holds them.
  - **Added again:** every material gets a new id, and the settings that name it follow, like any
    other id in a setting. The extension saves, in one batch and one undo group: the materials in
    the workspace the items go to, the placements, then each placement's record.
  - **The live World follows:** the batch goes through `Spaces::world_changes`, so a spatial
    workspace shows the lights, models and materials at once. Before, an addition never reached
    the World's index, and a record saved later for an added placement was ignored until a
    restart.
  - **In a spatial workspace an addition stands at its 3D pose** with its slab's depth, as it
    will after a restart (`place_in` with the workspace's World known). Before, additions were
    placed flat and changed pose at the next start.
  - Limits are the scene's own (64 materials and 8 lights a workspace, 2 of them with shadows).
    An addition that would pass one is refused by the journal for that operation; the rest of the
    batch stands.
  - Gap: a model's file stays in this data directory's assets. A Castle file carried to another
    machine brings the record, not the model.
  - Not checked on a GPU: the 3D workstream is paused, and no change of this slice is on a GPU
    path. Tests are at the scene's level (`castles::tests`).

- **P-84 — The Program's own commands by their keys** (a gap found with P-82; stage DS-56).
  `commands.rs`, `workspace.rs`, `window.rs`.
  - **The gap.** The Stage bound a chord only for the commands it runs itself. The commands the
    Program runs — zoom in and out, the two edit-mode toggles, the 3D and flat views, an effect's
    editor, the session's end — ran from the palette only: their keys did nothing.
  - **The rule.** Such a command is bound on the Stage under the Program's own id,
    `PROGRAM_BASE + its place in the table`. The Stage runs none of those ids, so it delivers a
    bound chord to Content as `UiEvent::Command` (DS-56: "a command the Stage does not run itself
    is Content's"), in input order, and the workspace model runs it exactly as the palette does.
    Only a command that can run is bound: "Log out of Park" in a session only.
  - A chord follows the shortcut editor's saved bindings like any other (`stage_bindings`,
    `rebind`).
  - `PROGRAM_BASE` is 0x0002_0000, a stand-in in the Program until the wire names the range
    (every id of `lince_wire::screen::command` is 0x0001_xxxx or above 0x8000_0000). Asked of
    shell through `main`.
  - Tests: `commands::tests::the_stage_binds_the_chords_of_its_commands`.

- **P-85 — F5's albedo rule: a mesh effect shows as the material its card's placement names**
  (`main`'s approval and its condition on reused slots, round 12; P-73's "not yet"; DW-31).
  `effects.rs`, `adding.rs`, `spaces.rs`, `world3d.rs`; two read-only accessors under `main`'s
  one-off: `WorldSync::material_slot` (`crates/world`) and `Stage::world_material`
  (`crates/stage`).
  - **The rule.** A Record's effect in mesh mode goes onto the material that the item's
    placement names with `3d.material`, as that material's base colour
    (`Stage::show_effect_on_material`), while the item's workspace shows in 3D and its World has
    the material. Otherwise it shows on the item, as a surface effect does: a flat workspace, a
    workspace shown flat, a placement that names no material, a material that is gone.
  - **Who decides.** Content only says the effect is a mesh one (`Change::Show { mesh }`). The
    Program's extension on the Stage thread knows the placements, their settings and the Worlds,
    so it decides (`Ext::match_mesh_effects`). `world3d::Index` now keeps the material each
    card's slab shows.
  - **Reused slots, by construction** (`main`'s condition). The World gives a removed material's
    slot to the next material. So:
    - every method of `Spaces` that changes a World's records, a workspace's World or its mode
      moves a counter (`world_rev`): saved operations, an addition, an undo's replay, a restored
      workspace, the View control;
    - after every job the extension compares the counter and, when it moved, matches every mesh
      effect again, in the same extension turn, before any frame;
    - what no longer goes where it shows is hidden first, and what is shown as a material is
      remembered with the material's id, not only its slot. An effect never stays on a slot whose
      material is gone and never shows on the material that took the slot, even when the removal
      and the new material come in one batch.
    - A turn in which no World changed pays one comparison; nothing runs at rest.
  - **Two items naming one material:** the first by item id has the material; the other shows
    its effect on itself.
  - **`Stage::world_material` gives no slot for a workspace shown flat**, although its World is
    kept for the way back: nothing of the World is drawn then. This is one line more than the
    accessor `main` approved.
  - **Found on the way:** a placement added with a `3d.material` setting (a Castle's card, P-83)
    was not told to the World until a restart. `Index::change` now gives the World its slab's
    material at the addition.
  - Not checked on a GPU: the 3D workstream is paused. The test is on the null Stage, where the
    Stage keeps effect views and checks programs without a device.
  - Tests: `world3d::tests`,
    `a_mesh_effect_shows_as_its_cards_material_and_never_on_the_one_that_takes_its_slot`
    (the material removed while its effect shows; another taking its slot, in a later batch and
    in the same one; a workspace shown flat; no slot for a flat workspace or an unknown
    material), `effects::tests` (a mesh effect says so; a volume effect waits).

- **P-86 — The Program's command range is the wire's, and every command of shell's has a row**
  (round 13, the owner's wrap-up; `main`'s one-off for the lines in `crates/wire`).
  `crates/wire/src/screen.rs`, `commands.rs`, `workspace.rs`.
  - **The range.** `lince_wire::screen::command::PROGRAM..PROGRAM_END` (0x0002_0000 to
    0x0002_FFFF), with `program(index)` and `program_index(command)`. The Program's own
    command of a table entry is `program(its place in the table)` (P-84's rule). The
    stand-in `commands::PROGRAM_BASE` is gone. The value did not change, and nothing saved
    names these ids (the bindings file names commands by their text), so a run behaves as
    before.
  - **Rows for shell's commands.** A command of the Stage's that a user runs must be
    findable in the palette. The table gives each a row and `stage_command` its id:
    - tabs (stage DS-87): the product's `item.group-next`, `-previous`, `-earlier`, `-later`,
      `-detach`, `-dissolve`; two new rows, `item.group-join-left` and `-right`, because on
      the new core a compact group forms by joining the neighbouring tile;
    - scratch items (DS-88): the product's `item.scratch-mark` and `-unmark` on
      `TOGGLE_SCRATCH`, `item.scratch-show` and `-hide` on `SCRATCH_CALL`;
    - the switcher (DS-89): the product's `focus.recent` and `focus.recent-previous`
      (Alt+Tab, Alt+Shift+Tab by default);
    - `workspace.back` (DS-70), new.
    The layouts, widths, directional focus and move, item states, undo and redo had rows
    since P-71 and P-77.
  - **Scratch commands are toggles.** The Stage has one command that marks or unmarks the
    item with the keyboard, and one that calls a parked item or parks the called one. Each
    of the product's four ids runs the one that does what its name says for the item it is
    meant for. Run on the other kind of item it does the opposite: "Mark this item as
    scratch" on a called scratch item unmarks it. A parked item cannot have the keyboard, so
    this needs a called one. Exact commands need the item's state in the Program, or one-way
    commands from shell: left open.
  - **Not given a command:** the product's groups from a selection (`item.group-create`,
    `item.group-add`) and its width and height steps (`item.shrink-width` and the like). The
    palette lists them as not available yet, as before.
  - **The Stage's own extra chords go with their command's default.** The Stage binds a few
    chords by itself beside the table's defaults: Ctrl+Y for Redo, the logo key with Tab and
    with Shift+Tab for the switcher. Before, they stayed bound when the user unbound the
    command or gave it another combination, so a chord ran a command the shortcut editor
    showed without it. Now `stage_bindings` lists them for a command while it keeps its
    default combination and not otherwise, and the start's `rebind` takes them off the
    Stage. A chord of theirs that the user gave to another command is that command's.
    - Gap: the shortcut editor shows one combination for a command. The second one is not
      listed there.
  - **`Shift+Tab` and the hardware keys reach their commands.** With Shift, the keymap
    delivers `ISO_Left_Tab` for Tab. The key table scanned two ranges of keysyms that held
    neither it nor the XF86 keys, so "Alt+Shift+Tab" bound nothing a keyboard could send.
    The table is now built once for a set of bindings, in one pass over every keysym a key
    name can have (`keysyms_by_name`); before, each bound command scanned the ranges again.
  - **A workspace restored from the trash is named at once** where items say which
    workspace they are in (`Model::workspace_names`, Elements' switcher rows). The list was
    set before the Stage had placed the workspace, and not again.
  - **Not run.** The owner's wrap-up asked for code only: `cargo check --tests` passes for
    lince-interface and the wire on the shared tree, and for the wire on a clean snapshot of the
    commit. The tests that state these rules (`commands::tests`, the wire's
    `the_programs_commands_have_a_range_of_their_own`) have never run.

- **P-87 — Events between components that no component's Program side hears are carried in one place**
  (round 14). `src/carry.rs`, `crates/component-hosts`, `crates/boards/src/assertions/view.rs`.
  - **Why a file of its own.** Each component's `<component>.rs` hears what opens that component. An event
    whose answer is another component's, or the Program's own (the file picker, the grants), had no
    owner, so five of them were emitted and dropped.
  - **A chosen folder is answered with its path.** Karma's firmware setup keeps its project
    folder as text the user may also type, and the backend's firmware steps take a path. So
    "folder-chosen" carries the granted folder's real path, read from the Cell's grants
    (`FileGrants::grant`, a table lookup on the Content thread). This is the one place where a
    path reaches a component; the component cannot read or write through it, only name it to the backend.
  - **"open-file" with a path opens through that grant.** The path is turned into the place
    inside the folder the user chose for that castle (`file:<grant>/<path inside>`), and sent
    on as the file components' own "open-file". A path outside every chosen folder is refused with a
    line: nothing is granted without the picker.
  - **Two events share the name "open-file"** (the explorer's `OpenFile`, the firmware's text).
    Each listener takes its own payload type and ignores the other.
  - **Boards' assertion view takes a query** (`State::take_query`, `Boards::set_assertion_query`):
    its subscription has no owner, so the Protein Castle cannot issue it again; the view issues
    it itself and its settings save the query it lists now.
  - **"file-moved" is passed on as `SOURCE_MOVED`** with a type in `lince-component-hosts`, so a component
    that shows files follows a move without depending on the file components.
  - Tests (never run): `carry::tests`.

- **P-88 — The desktop's settings are `park.json` in the data directory, and its programs are
  table commands** (round 14; chunk 5b). `src/desktop.rs`, `launch.rs`, `commands.rs`,
  `workspace.rs`, `window.rs`.
  - **The rules are copied** from the engine-free `crates/host/src/{launch.rs,
    launch/programs.rs, external.rs, external/screenshot.rs, input/pointer.rs}`: what a valid
    program is, the bounds of a chosen command, which commands may run while locked, which
    capability a command may ask for, which repeat, the built-in screenshot command, the
    default terminal. Labels are English (the interface's language is `app.rs`, not ported).
  - **The file keeps Park's shape**, so a user's file can be copied over. Unknown top-level keys
    are skipped (the displays, the keyboard and the devices are chunk 5c's); inside a part,
    unknown keys are refused as before. A file that does not read gives the defaults and a line;
    the file is left as it is.
  - **A program starts on a thread of its own**, which then waits for it (no unreaped child, no
    process start on the Content thread), at the process's base priority (`launch::at_base`), as
    a client of the Stage's socket with literal arguments (`launch::direct`; no shell).
  - **Only in a desktop session** (`--session`): outside one the commands stay "requires a Park
    session", as the product's scope says.
  - **The pointer's settings override the environment's** where the file has one
    (`PointerSettings::apply`); natural scrolling is one choice for touchpads and mice, as in the
    product. The host applies a setting only to devices that have it, which is the product's
    resolution per capability; `PointerSettings::resolve` (for showing the effective values of a
    device) was not copied: nothing shows them yet.
  - **Open:** the repeat of a held key, the lock state, capture access for the screenshot
    command (HANDOFF, round 14).
  - Tests (never run): `desktop::tests`, two lines of `commands::tests`.
  - **Round 15:** a held brightness or volume key repeats (`commands::repeating` marks the
    commands, `Stage::set_repeating_commands`, stage DS-118), and the locked rule hears the
    Compositor's session lock: Content gives its flag to the Stage thread (`desktop::lock_flag`,
    `Adder::locked`), which stores `Programs::locked` into it after each of the programs' turns.
    A locker's request counts as locked (`Compositor::is_locked`). The glue still never answers
    `Event::LockRequested` (no lock surface is shown, `confirm_lock` is never called): the
    Compositor's.
  - **Round 15, the rest of Park's file** (`crates/park/src/commands.rs`): its `keyboard` and
    `devices` apply at start where the interface document names none
    (`desktop::with_park_input`: the new interface keeps both in `interface.lingua`, so a
    copied `park.json` is the fallback, checked by the same rules). Its `outputs` are the
    displays' (`desktop_settings::apply_displays`: scale, place, adaptive sync). **Dropped, with
    the reason:** an output's mode, refresh, rotation, colour mode and "disabled" are not
    applied from the file — a mode set at start has no Keep or Revert, and a wrong one leaves
    the owner without a picture; magnification waits for a host that magnifies (render's).
  - **Round 15, hardware keys** (`crates/park/src/external_commands.rs`): the brightness,
    volume, mute, media and capture keys now reach their commands whatever has the keyboard
    (stage DS-118, `bindings::hardware_key`); before they ran only while nothing was focused.
    The product's "not while a program inhibits shortcuts" is not checked: the Stage's binding
    table does not hear `ShortcutsInhibitChanged`.

- **P-89 — The canvas background is settings of the scene, and the Stage thread holds a copy**
  (round 15; chunk 5b, `canvas_background.rs`). `src/background.rs`, `adding.rs`, `window.rs`.
  - **Where it is saved.** The theme's background colour, grid colour, grid spacing and grid
    thickness are scene settings under `Pid::NIL` (`canvas.background`, `canvas.grid`,
    `canvas.grid-spacing`, `canvas.grid-thickness`); a workspace's own are the same keys under
    the workspace's id (the trash's mark is kept the same way). No new scene field, and the
    journal saves them like any setting. A value not chosen has no setting.
  - **What shows.** A workspace's own choice, else the theme's, else the Stage's default
    (`shell::Background::default`): an untouched scene looks as before. Colours are the screen's
    encoded values, as the Stage's literals are. The numbers keep the old tokens' bounds
    (spacing 8 to 128, thickness 0.5 to 4).
  - **One function for the editor:** `background::set(w, None | Some(workspace), Canvas)`. It
    keeps the choice in Content, saves the settings that changed (`Adder::record`: not an
    undoable action, the editor's Reset is the way back) and sends it to the Stage thread
    (`Adder::canvas`), which holds every look (`Ext::canvas`) and gives a workspace its
    background when the scene is placed at start, when a workspace is created or comes back
    from the trash, and when a choice changes (`Stage::set_background`, stage DS-119).
    `background::saved` and `shown` read the choices back for the editor's fields.
  - **Left out:** the pattern's strength (the old `CanvasPattern` token). The grid shader takes
    a `strength` already; a workspace's factor is a field of `shell::Background` and one
    multiplication in `stage/compose.rs`, render's file.
  - Tests (never compiled or run): `background::tests`.

- **P-90 — Opening rules are decided by the glue, from a catalogue Content hands it** (round
  15; chunk 5c). `src/opening.rs`, `programs/opening.rs`, `adapter/opening.rs`, `adding.rs`.
  - **The rules stay the product's.** A rule is a Record with the extension
    `lince.park.opening-rule`, read and checked with `nucleus::window_opening::Rule` itself (the
    type, its bounds, its matching): no copy to drift. The order is the interface document's
    `opening_rules` (the product's field of `interface.lingua`); a rule Record the list does not
    name decides nothing, as before.
  - **Loaded through a computed query** (`{"opening": <namespace>}`, `adapter/opening.rs`, as
    the Records with a shader effect are): one read of the extension table by namespace and the
    titles in one query; computed again only for a fact that names the extension or touches a
    member. **Saved** with the action `save-opening` (`SetExtension` after the product's own
    check, `window_opening::revision`). The window-override namespace is served by the same
    query.
  - **Why the glue decides.** A window's first configure must carry the rule's size, and it is
    sent in the Stage thread's turn that hears the program: asking Content would delay every
    window by a turn or more. So Content keeps the rule Records (one effect over the rows) and
    hands the Stage thread the rules in order whenever they change (`Adder::opening`,
    `Programs::set_opening`); the glue decides alone (`Catalog::decide`: the first enabled rule
    whose conditions the title and app id meet; a rule that does not read stops the walk).
  - **What a matching rule does.** Its size is the size the program is configured to (pixels,
    or a fraction of the first output's usable area), over a saved placement's. When the window
    maps it goes to the rule's workspace — the saved workspace whose id is the rule's number
    (`Stage::workspace_of_pid`; the product's workspace ids are the scene's small ids) — else
    the workspace the rule's output shows, at that workspace's own view centre. Then floating
    (`Stage::set_window_flags`) and maximised (`Stage::program_maximise`). A dialog takes no
    rule.
  - **"Reapply opening rules"** runs (`window.reapply-opening`): for each selected program
    window the rules decide again; a move to another workspace is asked as the user's move
    command is (`Stage::ask_window_move`: checked against the saved scene and journaled by
    `Ext::workspace_move`), a size is one configure, the flags are the user's toggles; a line
    per window says what was done.
  - **Not done:** a window's own overrides (`lince.park.window-opening` on the window's
    Record: the glue does not know a new window's Record); the rule's `focus` (the Stage's
    focus policy gives a new window the keyboard); the rule's output when the rule also names a
    workspace the Stage holds (the workspace wins, no view is switched); the product's stamp
    that refuses a reapply when rules changed between the request and its carrying out (the
    glue decides and applies in one turn, so there is nothing to go stale); the list and the
    rule's editor (chunk 5d: `opening::rows`, `set_order` and `save` are ready for them).
  - Tests (never compiled or run): `opening::tests`, `programs::opening::tests`,
    `adapter::opening::tests`.

- **P-91 — A program window's profile is its saved placement, made when it first shows** (round
  15; chunk 5c, Park's `presentation/records.rs`). `programs/profile.rs`, `adding.rs`,
  `records.rs`.
  - **Before:** a Program placement was only ever read (P-45: an app's window reused a place
    the scene already held); nothing made one, so a window the user opened was forgotten at the
    end of the run, and its Record's identity lasted one run.
  - **Now** a window shown with an app id and no saved placement gets one in the turn it maps
    (`Ext::dispatch`, only in a turn in which the glue's count of mapped windows moved): a
    `Content::Program` placement in the saved workspace it opened in, at its centre and size,
    saved as one batch of group 0 (not an undoable action), and named to the Stage
    (`set_window_pid`), which saves the user's later moves and flags to it. A dialog gets none,
    nor a window without an app id, nor one in a workspace with no saved id.
  - **Given back when the window goes away** (`Programs::profile_release`,
    `Places::give_back`): the next window of that app in that workspace takes it in this run
    too, so closing and reopening a program adds no placement. The place given back is the one
    the window opened with; where the user left it is in the saved scene, read at the next
    start.
  - **The window's Record is one across runs:** its identity is the placement's id as a Record
    uid (`records::identity_of`: `r_` and the 128 bits as 26 Crockford digits). The glue tells
    Content each shown window's app id and placement when a window maps
    (`records::window_profiles`), so the header shows the app id (`window::Windows::set_app`).
    A window without a placement keeps an identity made for this run, as before.
  - **Not kept**, of what the product's profile held: the window's theme overrides (the theme's
    work), its exclusion from capture (render's, chunk 5b), and the command that starts it again
    (`Content::Program::command` is saved empty: the glue is not told which command a window
    came from; `desktop::start` would have to pass an activation token the window answers with).
    An app id that changes after the window mapped is not told again until the next map.

- **P-92 — The store's Terminal is a kind like any other, with a shell session of its own**
  (round 15; chunk 5c, the old `terminal.rs`, "Open shell"). `src/terminal.rs`, `store.rs`,
  `window.rs`.
  - The store offers "Terminal" (kind `terminal`, among the Sands, 860 × 560: 100 × 30 cells).
    Its placement is saved and restored as the store's other kinds are (`store::KINDS`); what
    ran in it is not kept: a restored Terminal starts the shell again, as the product's did.
  - **One session per Terminal** (`terminal::open`: a key per declaration, from a counter), so
    two Terminals are two shells; a session's key was shared before only because the one
    terminal was the measured run's.
  - **The user's shell, with its start-up files** (`adapter::terminal::Program::command`
    `None`); the measured run's terminal keeps `bash --noprofile --norc` so runs compare
    (`terminal::command` chooses by the session's key).
  - **Removing a Terminal ends its shell** (`terminal::close_removed`, called where the
    removal is carried out). The items' sessions are kept in a thread-local of the Content
    thread: the removal's closure has no World.
  - Not done: a Terminal's size in cells following its box (the component's own, as for the
    measured one), the working directory of a restored Terminal.
  - Tests (never compiled or run): `terminal::tests`.

- **P-93 — Symbol fallback faces are in the font database, named as fallbacks by family** (round
  15; chunk 5c, `crates/mobile-presentation/src/theme.rs`). `window.rs` (`font_db`, faces 5 and 6),
  `crates/content/src/text/mod.rs` (`FALLBACK_FAMILIES`), `licences.rs`.
  - Noto Sans Symbols 2 and DejaVu Sans are faces of the database, so the raster worker has
    them like any face a run may come back with (`TextSys::face_of_run` finds a fallback run's
    face among the registered blobs). Content's `TextSys::new` appends them to Parley's
    fallback families for Latin, common, inherited and Han text, as the old theme did, by
    family name and only when the database holds the family: the headless tests' database
    (`ui_font_db`) is unchanged, and so is their layout.
  - Cost: two more faces registered at start, 1.4 MB of font data copied once
    (`face_from_bytes` takes owned bytes), their glyphs rasterised only when a text needs one.
  - Their licences are in the panel's list (DejaVu Sans under DejaVu's, Noto Sans Symbols 2
    under its own OFL text).
  - **Not done: the CJK face** (`theme/cjk.rs`, Noto Sans Mono CJK JP, 16 MB). The old theme
    loaded it at the first text that needed it. The database here is fixed when Content and the
    raster worker start (`Arc<FontDb>`): loading it at start would copy 16 MB into every run,
    and adding a face later needs `TextSys` (Content's) and the raster worker (render's) to
    take one while running. `FALLBACK_FAMILIES` already names its family and scripts for the
    day the face can be added.

- **P-94 — The product starts this interface on its own data and its own Cell** (the switch,
  28 November; code and compile checks only, never run). `lib.rs`, `product.rs`, `window.rs`,
  `backend.rs`, `config.rs`; `crates/lince`; `utils::instance`. The whole account is in
  `HANDOFF.md`, "The switch".
  - **A library with two faces.** `product` is what `crates/lince` calls; `development(args)` is
    the `lince-interface` binary's former `main`, unchanged, and holds everything that keeps this
    program off the owner's data (the refusal, the development directory, the networking
    re-exec). The product's path has none of that: there the owner's directory is the one to
    work on. The driver's cases keep their temporary Cells either way.
  - **The Cell is opened once, by the product, and lent** (`Backend::lent`): the product's
    start-up around the Cell (options, admin bootstrap, facade, information service, the claim
    made first) stays the product's, as the old path's `CellHandle` had it. The cost: the
    window shows only after the Cell is open, not while it opens (`05h` §5 holds for
    `lince-interface`, not yet for the product). Opening the Cell inside the window's `cell-open`
    thread with the product's steps as a closure would give that back.
  - **The data directory is the product's, flat**: the Cell's files and the interface's lie in
    one directory, the scene in `scene/`. The files the port already reads in the product's
    shape (`interface.lingua`, `park.json`) are then the product's own.
  - **The relation view is a workload's need, not the window's** (it was the window's since
    round 1): any other run shows whatever the saved scene holds, and an empty scene gets one
    workspace. No starting content is invented for a first start beyond the default elements.
  - **What ends a run is the caller's to carry out** (`window::After`): an owner backup and a
    restart need the Cell stopped, and only its owner stops it.
  - **One claim mechanism, outside the interface** (`utils::instance`), so the server, the
    administration commands and the facade's checks claim without linking the interface.
