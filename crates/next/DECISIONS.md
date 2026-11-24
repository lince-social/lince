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

- **J-20 — Checks** (record). 45 tests (journal 30, scene 15). The crash test drives the state
  machine in simulated time against a disk model that keeps only synced bytes plus any prefix of
  the rest, sometimes with garbage, and may lose files whose name was never synced: 250 trials × 3
  lives, syncs that take up to 20 ms, snapshots written, half-written and pruned; every recovered
  scene is a prefix of the batches, includes every batch older than 50 ms at the crash, and raises
  no notice; a crash of the process alone loses nothing. A second test kills a real process nine
  times while it saves (worst loss 0.12 ms, debug build, load average 7–15). Others: every inverse restores the scene exactly (over 5,000
  random ops that apply), random undo back to the start, codec round trips and truncation, bit rot survived and
  reported, fallback to the previous snapshot, unknown ops skipped, slow syncs shorten the delay.
