# Handoff: `lince-tools-life`

The time and habit tools of the new interface core — the Time Castle with the work timer and
time limits, the Karma Castle, frequency, trust and instinct — built on `lince-content` (and the
shared controls of `lince-controls`) only (`05x`). What each tool can do is its parity list
(`PARITY.md`, status table at its end); how it does it, and every departure from the design, is
in `DECISIONS.md` (LF-1 onwards). Demeter is not here: the owner is changing it (`07` §2).

## State (28 November, the end of round 3)

**The round ended early.** By the owner's decision of 28 November the work is the frontend's performance
refactor; rebuilding more tools is parked. What was in the tree and close to done was finished and committed:
the Time Castle on the Stage's turn and its anchored cards, and the fix of a round-1 defect. Nothing is
uncommitted. The queue that was left is under "Next steps", in its order.

| Part | Module | State |
| --- | --- | --- |
| The shared second | `src/clock.rs` | built, tested: armed only while a built readout reads it (LF-3); `Clock::mono_at` gives the Stage's monotonic moment of a wall-clock instant (for a turn the Stage is told) |
| Civil time, countdown text | `src/civil.rs` | built, tested |
| Curves as strokes | `src/draw.rs` | built, tested: polylines mitred so joints stay closed at any zoom |
| The Time Castle's face geometry | `src/castle/geometry.rs` | built, tested: the dial and the timeline, the cursor's phase, the seam's rate, the turn of a fixed cursor's dial |
| The Time Castle's entries | `src/castle/entries.rs` | built, tested: rows to entries, lanes, the upcoming order, time labels |
| The Time Castle | `src/castle/{mod,face,geometry,entries,panel,cards}.rs` | built; tested on the stage double (`tests/castle.rs`, 17) and on the real Stage's null host (`tests/null_stage.rs`, `tests/castle_cards_null_stage.rs`); measured (`DECISIONS.md`, "Measurements (28 November, round 3)"). Round 3: a fixed cursor's dial is a node the Stage turns, its labels upright (LF-29); floating cards placed by the Stage beside points of the dial (LF-30); hover cards (LF-31); the straight face's peek and the button's tint (LF-32); a running band no longer leaves the face between two drawings of the dial. Not built: cues (the core's audio), band animations and sliding cards (the Stage's), band drag (the owner's decision) |
| The work timer | `src/castle/timer.rs` | standalone built and tested; bound to a Record built (the adapter answers its query and actions); hosted rows for the Record view (`Life::work_timer_row`, `work_logs_row`, LF-14) |
| The typed contract | `src/queries.rs`, `src/actions.rs`, `src/runs.rs` | `LifeQuery::{Schedule, WorkLog, KarmaRules}`, `LifeAction::{Timer, WorkLog, DeleteWorkLog, SaveRule, PauseRule, DeleteRule}`, `LifeRun::{Simulate, Reading}` with the reply types `SimReport` and `Reading`, round-trip tested; the adapter answers all of them (`crates/next/src/adapter/life.rs`, `adapter/life/karma_runs.rs`) |
| The Karma Castle | `src/karma.rs` | the rule table (one live query; create, edit several, save, pause, resume, delete; selection, filter; checks before saving; "@name" tokens accented, K18), tested on the stage double (`tests/karma.rs`), wired into lince-next; a cell is re-made only when its editor opens or closes (LF-24) |
| Karma's Simulation panel | `src/karma/sim.rs` | built on Content's runs (LF-19–LF-23); tested on the stage double (`tests/karma_sim.rs`), on the real Stage's null host (`tests/karma_null_stage.rs`) and end to end on a real Cell through the adapter (`crates/next/src/adapter/life/live_tests.rs`) |
| Karma's readings (hints) | `src/karma/hint.rs` | first cut (LF-25): pointing at a field's cell for 0.35 s shows each token's reading, each a run that follows the Cell's data — three changes at once, then one a second (LF-28) — and is forgotten when the pointer leaves. Not built: what a token names (K46, K47), the rule's bindings (K49), the keyboard's way to the hint |
| Frequency, Trust, instinct | — | not started; parked |

Made for this crate in other crates: `World::set_strokes` in `crates/content` (`2cd14860`, main's one-off);
the Protein Area's "Record selected" listener in `crates/components` (`9fbcb57f`, main's one-off); the Stage's
anchored cards and `Spin` with its upright form (Shell's `2df72886`, `4e08c643`: stage DS-93, DS-94).

## Round 3 in one paragraph

Committed: `f6ee643f` (a reading waits for a change first and follows three at once, LF-28; with `2401622f`,
the real-Cell tests waiting on events only) and the commit that carries this hand-off (the Time Castle on the
Stage's turn and anchored cards, hover cards, the peek, the tint, the running-band fix; LF-29–LF-32). Tests,
last run on the committed code on 28 November at 10:27: 73 in this crate pass (38 unit; 17 + 6 + 6 + 2 on the
stage double; 1 + 1 + 2 on the real Stage's null host); clippy clean on this crate (`--no-deps`). Life's 11
adapter tests in lince-next (4 against a real Cell) last passed on 28 November at 01:24, with the cards already
in the crate. Measured under the lock: a fixed cursor's tick is 41.7 µs, the same as a moving cursor's — the
countdowns, and at the seam's steps the seam — where it was 77.2 µs, drawing the dial again about every 1.7 s
(`DECISIONS.md`, "Measurements (28 November, round 3)"). The commit's own tree was checked from a snapshot for
this crate (`cargo check -p lince-tools-life --tests --examples`); lince-next was not checked on it — it names
nothing that changed here (`face::nearest`, `face::rests`, `Geometry::{face_every_ms, seam_every_ms}` are used
inside this crate only). At the round's end the target directory's profiles and the snapshot directory were
deleted: the next agent's first build is a full one.

**Not tested, so look here first if something is wrong:**
- Nothing of round 3 was seen in the running program (no nested lince-next run, no GPU): the cards beside the
  face, the strings, the turned dial with its upright labels, hover cards and the peek are checked on the stage
  double and on the Stage's null host only.
- Hover regions on a turned dial: the double does not turn regions, so "Cards: on hover" is tested with the
  moving cursor and on the straight face; that the Stage turns a node's hit regions is the Stage's own test
  (`spin_null`).
- A wall clock that steps (suspend, a correction) is tested with the fake clocks only.
- Cards jump to their places (the Stage does not honour `AnchoredLayout::slide` yet), and a hover card is placed
  below the region under the pointer, not 16 px right of and below the pointer itself.

## Build, test, measure

- Build and test only through the guard: `crates/tools-life/scripts/cargo.sh test -p lince-tools-life`
  (dev shell, `target/next-life`, two jobs, the shared measuring-lock guard; `ENGINE=1` adds the
  engine's compiler wrapper for `lince-next`).
- A commit's own tree is checked in one snapshot directory with `target/next-life-snap` only (07 §4: a
  snapshot never shares a target directory with the shared tree), `cargo check` of the packages the
  commit touches; delete `target/next-life-snap` when a round ends.
- Tests on the stage double use `tests/common/mod.rs`: the field catalogue, a fake wall clock
  (`FakeClock`, `pass` moves it and runs Content's timers), snapshot and patch helpers;
  `tests/null_stage.rs` (the Time Castle), `tests/castle_cards_null_stage.rs` (its cards placed by the
  Stage, a real press on one, the dial and its labels turned) and `tests/karma_null_stage.rs` (the
  Simulation) drive the real Stage's null host: a real press or real keys; frames only when something
  changed. `castle_cards_null_stage.rs` asks the Stage thread about its own state through a small
  extension (a socket pair wakes it; no dependency added). A run's answers are fed as `Body::Progress`
  and `Receipt::{Done, Stopped}` (`tests/karma_sim.rs`).
- Clippy for this crate alone: `crates/tools-life/scripts/cargo.sh clippy -p lince-tools-life --no-deps
  --tests --examples` (without `--no-deps` it also lints the crates it depends on, with other workstreams'
  uncommitted work).
- A test that tells the Stage a turn uses a monotonic clock that runs with its fake wall clock
  (`tests/common`: `setup` calls `Clock::set_mono`; `mono_ns`), or every seam step would see the two step
  apart and tell the turn again.
- Measure: `crates/tools-life/scripts/cargo.sh build -p lince-tools-life --profile fast --example
  measure`, record the tree beside the binary (`git rev-parse HEAD; git status --porcelain; git diff |
  sha256sum` into `target/next-life/fast/examples/measure.tree`), then `crates/tools-life/scripts/measure.sh`
  (takes the lock with `take-lock.sh`, waits for quiet, three runs with the ambient conditions,
  releases; `LIVE=<lince-next's test binary>` also runs the real-Cell tests three times in the same
  hold). Every block of ticks covers the same two minutes of the same schedule, so settings compare on
  the same work; p10 is a tick with no seam step. Figures in `DECISIONS.md`, "Measurements".

## API

- `Life::install(&mut World)`; `Life::clock()` (the shared second; `Clock::set_source` replaces
  the wall clock); `Life::set_zones(Rc<dyn lince_controls::schedule::Zones>)` (the Program's zone
  database, as for the schedule editor).
- `Life::builder(Kind::TimeCastle(CastleDef::new(sub, timer_sub, device_zone)))`; settings to save:
  `Life::castle_settings(w, item)`; `Life::close(w, item)` when it is closed (its cards go with it);
  `Life::set_castle_source(w, item, filters, name)` after the `edit-schedule-source` event.
- A clock's floating cards are items the Stage makes for it (`World::spawn`, arranged
  `Arrangement::Anchored` in the dial's node, their points sent with `World::card_anchors`): the Program
  saves nothing of them and need not know them. `Clock::set_mono` replaces the monotonic clock a turn is told
  in (tests; the Program leaves it: the turn's own time, `World::now_ns`).
- Events (in the clock's scope): `Record selected` (the Record, `u64`), `open-what-if` (`u64`),
  `open-rule` (`Arc<str>`), `customise-item` and `edit-schedule-source` (`ItemId`).
- `Life::builder(Kind::Karma(KarmaDef { sub, filter, sim }))`; settings to save: `Life::karma_settings`
  (the filter and the Simulation form, `karma::sim::SimForm`). Events (in the castle's scope):
  `open-simulation` (the castle's `ItemId`), `simulation-limits-wanted` (a `u64` token) answered by
  `simulation-limits` (JSON text, `karma::sim::SIMULATION_LIMITS`). The operation "simulate unsaved
  rules" is reported when a run is confirmed (K97).
- Runs (`runs::LifeRun::spec`, `World::run`): `Simulate(SimRequest)` ends with a `SimReport`;
  `Reading { source }` reports a `Reading` as its partial result for as long as it is under way.
- Hosted rows for the Record view: `Life::work_timer_row()`, `Life::work_logs_row()`.
- The Program's field catalogue must name `lince_tools_life::FIELDS` (Life's range 80–99).

## The Program side (`crates/next`), committed

- `4373c9ac` (P-69's seam): `crates/next/src/life.rs` — `TIME_CASTLE` ("life.time-castle"), `install`
  (Life with `ZonesDb`, a chrono-tz database the schedule editor could share), `declare` (settings read
  with defaults for anything unreadable, watched through `saving::watch`), `forget`, `seed_ops` (no
  default elements), `starting_settings` (the device's zone from `TZ` or `/etc/localtime`); store `KINDS`
  ("Time Castle", 420 × 420, Sands) and `TOOLS`; `window.rs` installs Life after the boards; fields
  80–96 and Life's `TOOL_FIELDS` line.
- `a79f0bf0` (P-73's plug-ins): `crates/next/src/adapter/life.rs` — `Computed(LifeQuery)` for the
  schedule (Schedule rows given Life's names, the forecast's status as a row), a stopwatch's Record and
  the Karma rules; `mutation` (the stopwatch's Timer/WorkLog, journaled) and `engine_action` (Karma's
  SaveRule/PauseRule/DeleteRule); `adapter/mod.rs`'s `mod life;`, Subscribe and Action arms and the
  `estimate_min` write; `crates/tool-hosts`' `WorkTimer` and `WorkLogs` (agreed with Records), installed
  in `life::install`.
- `fe98babc`: the Karma Castle's kind "life.karma" (its filter saved, K26) and store entry (980 × 620).
- Round 2: `life.rs` saves and restores the Simulation form (`karma_settings`, `karma_def`: one setting
  per field while it differs from a new castle's, `karma.sim.*`; anything over its limit comes back as a
  new castle's).
- **Life's runs on the Program's P-76** (`c47d2f95`: `adapter/runs.rs`): `adapter/life/karma_runs.rs`
  (Life's, LF-26) — `run(spec, record uid, &dyn Fn(u64) -> Option<String>)`, Life's line in
  `runs::RUNNERS`; `Simulate` (a preview: at most four at once) awaits the engine's
  `PreviewKarmaProposal` inside the run's task and answers a `SimReport` with names resolved; `Read`
  evaluates `PreviewKarmaReading`, reports each new value as `Progress.partial` and waits for
  `RunCtx::changed()` (the Cell's next data event), then for its turn: three changes at once, then one a
  second (LF-28). Stop aborts the run's task; the
  engine's preview yields after every step, so the work ends at its next await. lince-next installs
  `simulation::karma_preview` at the adapter's start (the Program's line).
- `adapter/life/live_tests.rs` (Life's): the castles against a Cell in the test's own directory, with
  the backend's Karma fixture (`crates/engine/tests/support/karma.rs`, included as the Simulation
  service's tests do): the rules saved, paused and deleted with the live query following; a schedule
  following a Record's dates; a Simulation on a copy, its Stop ending the work (the runtime's tasks back
  to their count); a reading following the data. They wait on events only (tasks beginning and ending on
  the Cell's runtime, receipts, a round trip through the adapter's loop) and assert no duration. Each
  prints what it measured:
  `ENGINE=1 crates/tools-life/scripts/cargo.sh test -p lince-next --bin lince-next adapter::life -- --nocapture --test-threads=1`.

## Next steps (parked by the owner's decision of 28 November; the order is kept)

The owner's order of work was: the interface first, every old tool rebuilt against its parity list. On 28
November the owner narrowed it to the frontend's performance refactor; what follows waits for the owner's word.

**For speed, if the Time Castle's tick is looked at again** (the only item here that is performance work):
a seam's step — 7 ticks of 12 at 420 px and one hour — still draws the seam again and, while a card goes with
the cursor, sends every card's point. Two changes would leave the countdowns alone on most of those ticks:
(a) `CardPoint` naming its own node (Shell's wire type), so the cards that go with the cursor rest in a node of
their own and nothing is sent at a step; (b) the hand, the past points and queued work in one node the Stage
turns with the moving cursor (it stands still with the fixed one), so a step draws only the running bands.
Figures and the split are in `DECISIONS.md`, "Measurements (28 November, round 3)".

1. Both castles in the running program: run lince-next nested in a window with a dev data directory (never
   the owner's data, never `--host drm`; real-GPU runs under `tools/hang-watch.sh`) and check the Time Castle
   (cards, a turned dial, hover cards, the peek) and the Karma Castle by hand through its test and snapshot
   commands. Not done: the round ended first. The adapter-level tests on a real Cell and the null-Stage tests
   are in.
2. The operations the tutorial confirms (the Program's P-81 maps the names tools report with
   `World::report_operation` to `lince_practice::Operation`s): Life reports "simulate unsaved rules"
   (`PreviewRule`, mapped) and "complete a scheduled entry" (no lesson uses it; it only lets the tutorial
   forbid a completion). Not reported yet: the stopwatch's Start and Stop (`StartTimer`, `StopTimer`, WT25 —
   suggested "start the stopwatch", "stop the stopwatch", in `castle/timer.rs` `start_or_pause`) and a rule
   saved or paused (`RunRule`, `PauseRule`, K138 — suggested "save a rule", "pause a rule", when the
   receipt accepts); tell the Program the names.
3. **The hints' remaining lines (K46, K47, K49)**: what a token names — a Record's head and quantity, a
   Frequency's next beat with its countdown (the shared second, LF-3) — and the rule's saved bindings; they
   need the adapter to resolve a token (the rule row's `bindings` and `record`, a Frequency by slug): extend
   `LifeRun::Reading` with the rule's field and the token, and its reply with what the token names. The
   keyboard's way to the hint (a focused cell shows it, X3).
4. Karma beyond the table, the Simulation and the readings (K34–K44, K67–K85, K98–K144): suggestions (a
   completion query), history, scheduled changes, commands, the execution line; the new rule and the open
   edits saved with the castle (K135); per-rule draft signals if rule tables grow (a keystroke runs one memo
   per row that exists today). Live sources still to ask for: Records with numeric extensions, Frequencies,
   Transfers, the execution state. Field ids: 97–99 are left in Life's first range; the second is 100–139
   (07 §2).
5. Frequency (F1–F62), then Trust (TR1–TR143), then instinct's reader, import and habit helper (I1–I62):
   each with its parity lines, tests on the stage double and one on the real Stage's null host, its adapter
   side on `computed.rs` and `runs.rs`, and a measurement under the lock.
6. The Time Castle's remaining lines: the Protein Area's projection preview (TC62: the listener is built,
   LF-27; left are the Program's setting for it and the read-only panel, which needs the entry's preview flag
   as a second event); cards that slide (TC37, TC41: when the Stage honours `AnchoredLayout::slide`); band
   animations (the Stage's); band drag (TC106: the owner's decision).

**Blocked, noted:** sound cues (TC82–TC87: the media core's audio; the settings are kept and saved); a
Simulation's progress (the backend's runner reports each step since `869f9396`, 28 November, and the adapter's run passes it on; written and compiled only, never run — check that the panel's bar shows).
