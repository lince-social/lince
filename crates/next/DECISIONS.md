# Decisions taken while building the program: `lince-next` and `lince-journal`

The Program workstream of the direct build (`.agents/reports/interface-architecture/05-staged-plan.md`,
"Execution from 24 November"; shared rules in `07-workstreams.md`). The design is `04*`, and the
`02*` files where `04*` keeps them by reference; `05*` are worked examples of it. Every place where
the code departs from the design, fills a gap it leaves, or chooses between readings is listed here
with its reason.

Entries are marked **gap** (the design does not cover it), **deviation** (done differently from what
it says), **interim** (stands in until another workstream's part exists), **reading** (a choice
between possible readings), **addition** (something the design does not ask for, added because a
requirement needs it).

## The saved scene (`crates/journal`)

- **J-01 — The saved-scene vocabulary lives in `lince_journal` for now** (interim). `05x` puts scene
  operations in `journal`, but the Stage, which emits most of them, may not depend on a crate that
  opens files (I1). The modules `pid`, `model` and `op` are pure data with no I/O and no
  dependencies; they should move to `wire` (or a types-only crate the Stage may name), leaving the
  codec, files, recovery and thread here. Asked of `main`. Until then the program adapts.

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
  entry is durable within 50 ms of reaching the journal when the disk is slow too. Entries are
  appended (`write`) as they arrive, so a crash of the process loses only what has not reached the
  journal thread; the 50 ms bound is for a crash of the machine.

- **J-13 — Snapshots are written by a helper thread; each starts a new segment; two are kept**
  (deviation). The design writes the snapshot on the journal thread, then drops the entries it
  covers. Serialising stays on the journal thread (it owns the copy); writing and `fsync` go to a
  helper, so a slow disk never holds back the next 50 ms sync. Each snapshot starts a new journal
  segment, so dropping covered entries is deleting files. The previous snapshot and the segments
  after it are kept ("archive the previous"), so when the newest snapshot is unreadable recovery
  falls back to the previous one without losing anything.

- **J-14 — Sequence numbers are never reused** (gap). After a crash the next segment starts above
  every entry found in any file, including entries of an unfinished batch that recovery dropped;
  otherwise a later recovery would find two entries with one number.

- **J-15 — What an ordinary crash leaves is not a notice** (reading). A torn last write and a
  dropped unfinished batch are reported as `torn_tail`; the user is not told. Damage elsewhere —
  a skipped region, missing entries, an unreadable snapshot or record, an op of a newer version —
  is a notice ("skipped with a notice", `05h` §1).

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

- **J-20 — Checks** (record). 44 tests. The crash test drives the state machine in simulated time
  against a disk model that keeps only synced bytes plus any prefix of the rest, sometimes with
  garbage: 250 trials × 3 lives, snapshots written, half-written and pruned; every recovered scene
  is a prefix of the batches, includes every batch older than 50 ms at the crash, and raises no
  notice. A second test kills a real process nine times while it saves (worst loss 10.9 ms, debug
  build, load average about 7). Others: every inverse restores the scene exactly (over 5,000
  random ops that apply), random undo back to the start, codec round trips and truncation, bit rot survived and
  reported, fallback to the previous snapshot, unknown ops skipped, slow syncs shorten the delay.
