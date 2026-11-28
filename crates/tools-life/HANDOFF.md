# Handoff: `lince-tools-life`

The time and habit tools of the new interface core — the Time Castle with the work timer and
time limits, the Karma Castle, frequency, trust and instinct — built on `lince-content` (and the
shared controls of `lince-controls`) only (`05x`). What each tool can do is its parity list
(`PARITY.md`, status table at its end); how it does it, and every departure from the design, is
in `DECISIONS.md` (LF-1 onwards). Demeter is not here: the owner is changing it (`07` §2).

## State (27 November, round 2)

| Part | Module | State |
| --- | --- | --- |
| The shared second | `src/clock.rs` | built, tested: armed only while a built readout reads it (LF-3) |
| Civil time, countdown text | `src/civil.rs` | built, tested |
| Curves as strokes | `src/draw.rs` | built, tested: polylines mitred so joints stay closed at any zoom |
| The Time Castle's face geometry | `src/castle/geometry.rs` | built, tested: the coiled spiral and the straight timeline, the cursor's phase, the redraw rate |
| The Time Castle's entries | `src/castle/entries.rs` | built, tested: rows to entries, lanes, the upcoming order, time labels |
| The Time Castle | `src/castle/{mod,face,geometry,entries,panel}.rs` | built, tested on the stage double (7 protocol tests) and the real Stage's null host (`tests/null_stage.rs`); measured (a tick about 41 µs, `DECISIONS.md`). Its parity status is `PARITY.md`'s; not built: cards, cues, animations, the straight face's peek (LF-9). Round 2: the schedule's rows stay while a slid window loads through `World::keep_rows_on_reissue` (Content's C-124), so the castle keeps no copy of its entries |
| The work timer | `src/castle/timer.rs` | standalone built and tested; bound to a Record built, waiting for the adapter's `work log` query and actions; hosted rows for the Record view (`Life::work_timer_row`, `work_logs_row`, LF-14) |
| The typed contract | `src/queries.rs`, `src/actions.rs`, `src/runs.rs` | `LifeQuery::{Schedule, WorkLog, KarmaRules}`, `LifeAction::{Timer, WorkLog, DeleteWorkLog, SaveRule, PauseRule, DeleteRule}`, `LifeRun::{Simulate, Reading}` with the reply types `SimReport` and `Reading` (Content's C-122: a run's reply is typed data the adapter makes), round-trip tested; the adapter answers the queries and actions (`crates/next/src/adapter/life.rs`); its run parser comes with the Program's P-76 (below) |
| The Karma Castle | `src/karma.rs` | the rule table (one live query; create, edit several, save, pause, resume, delete; selection, filter; checks before saving; "@name" tokens accented, K18), tested on the stage double (`tests/karma.rs`, 5), wired into lince-next (`a79f0bf0`, `fe98babc`); a cell is re-made only when its editor opens or closes (LF-24) |
| Karma's Simulation panel | `src/karma/sim.rs` | built on Content's runs (LF-19–LF-23): one run per Simulation, Stop in the same turn, progress as its own text and bar, the report as typed data, a changed draft ending the run in flight, "Earlier draft or data" computed, the form kept and saved, other tools by named events; tested on the stage double (`tests/karma_sim.rs`, 6) and on the real Stage's null host (`tests/karma_null_stage.rs`: keys through the Stage; a run under way composes nothing while nothing arrives), and end to end on a real Cell through the adapter (`crates/next/src/adapter/life/live_tests.rs`) |
| Karma's readings (hints) | `src/karma/hint.rs` | first cut (LF-25): pointing at a field's cell for 0.35 s shows each token's reading below it, each a `LifeRun::Reading` run that follows the Cell's data and is forgotten when the pointer leaves; tested on the stage double (`tests/karma.rs`) and on a real Cell. Not built: what a token names (K46, K47), the rule's bindings (K49), the keyboard's way to the hint |
| Frequency, Trust, instinct | — | not started (order in `PARITY.md`'s status) |

Made for this crate under main's one-off: `World::set_strokes` in `crates/content` (`2cd14860`).

## Round 2 in one paragraph

Committed: `1cd0e620` (Karma's Simulation panel on Content's runs, the rule table's cells fixed, `life.rs`
saving the form), `a567a821` (the adapter's side of Life's runs, the readings' hint, the real-Cell tests, the
Time Castle on C-124) and `9fbcb57f` (the Protein Area's "Record selected" listener, under `main`'s one-off),
then the figures. Nothing is uncommitted. Tests: 57 in this crate (34 unit, 7 + 6 + 6 + 2 protocol tests on the
stage double, 2 on the real Stage's null host), 10 of Life's in lince-next's adapter (4 against a real Cell),
1 in `lince-components`; clippy clean on this crate and on `lince-components`. Measured under the lock
(`DECISIONS.md`, "Measurements (27 November, round 2)"): Stop costs Content 52 µs and shows in the turn of the
press; on a real Cell a Stop is answered in 1.1 ms and the engine's work ends 3.3 ms after it; a tick of the
Time Castle costs 24 µs. Each commit's own tree was checked from a snapshot (`cargo check`, `--tests`,
lince-next with the wrapper). At round end the target directory's profiles and the snapshot directory were
deleted: the next agent's first build is a full one, and lince-next's builds go to the shared
`target/next-backend` through the guard (07 §3).

## Build, test, measure

- Build and test only through the guard: `crates/tools-life/scripts/cargo.sh test -p lince-tools-life`
  (dev shell, `target/next-life`, two jobs, the shared measuring-lock guard; `ENGINE=1` adds the
  engine's compiler wrapper for `lince-next`).
- A commit's own tree is checked in one snapshot directory with `target/next-life-snap` only (07 §4: a
  snapshot never shares a target directory with the shared tree), `cargo check` of the packages the
  commit touches; delete `target/next-life-snap` when a round ends.
- Tests on the stage double use `tests/common/mod.rs`: the field catalogue, a fake wall clock
  (`FakeClock`, `pass` moves it and runs Content's timers), snapshot and patch helpers;
  `tests/null_stage.rs` (the Time Castle) and `tests/karma_null_stage.rs` (the Simulation) drive the
  real Stage's null host: a real press or real keys; frames only when something changed. A run's
  answers are fed as `Body::Progress` and `Receipt::{Done, Stopped}` (`tests/karma_sim.rs`).
- Measure: `crates/tools-life/scripts/cargo.sh build -p lince-tools-life --profile fast --example
  measure`, record the tree beside the binary (`git rev-parse HEAD; git status --porcelain; git diff |
  sha256sum` into `target/next-life/fast/examples/measure.tree`), then `crates/tools-life/scripts/measure.sh`
  (takes the lock with `take-lock.sh`, waits for quiet, three runs with the ambient conditions,
  releases; `LIVE=<lince-next's test binary>` also runs the real-Cell tests three times in the same
  hold). Figures in `DECISIONS.md`, "Measurements".

## API

- `Life::install(&mut World)`; `Life::clock()` (the shared second; `Clock::set_source` replaces
  the wall clock); `Life::set_zones(Rc<dyn lince_controls::schedule::Zones>)` (the Program's zone
  database, as for the schedule editor).
- `Life::builder(Kind::TimeCastle(CastleDef::new(sub, timer_sub, device_zone)))`; settings to save:
  `Life::castle_settings(w, item)`; `Life::close(w, item)` when it is closed;
  `Life::set_castle_source(w, item, filters, name)` after the `edit-schedule-source` event.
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
  `RunCtx::changed()` (the Cell's next data event), at most once a second. Stop aborts the run's task; the
  engine's preview yields after every step, so the work ends at its next await. lince-next installs
  `simulation::karma_preview` at the adapter's start (the Program's line).
- `adapter/life/live_tests.rs` (Life's): the castles against a Cell in the test's own directory, with
  the backend's Karma fixture (`crates/engine/tests/support/karma.rs`, included as the Simulation
  service's tests do): the rules saved, paused and deleted with the live query following; a schedule
  following a Record's dates; a Simulation on a copy, its Stop ending the work (the runtime's tasks back
  to their count); a reading following the data. Each prints what it measured:
  `ENGINE=1 crates/tools-life/scripts/cargo.sh test -p lince-next --bin lince-next adapter::life -- --nocapture --test-threads=1`.

## Next steps (in order)

0. A small one first: a reading waits its second before it looks for a change, so a change that arrives
   just after an evaluation shows up to a second late (measured: 1,007 ms). In `adapter/life/karma_runs.rs`
   `Read::start`, wait for `ctx.changed()` first and sleep only what is left of the second since the last
   evaluation; the real-Cell test then shows the write's value at once.
0b. The operations the tutorial confirms (the Program's P-81 maps the names tools report with
   `World::report_operation` to `lince_practice::Operation`s): Life reports "simulate unsaved rules"
   (`PreviewRule`, mapped) and "complete a scheduled entry" (no lesson uses it; it only lets the tutorial
   forbid a completion). Not reported yet: the stopwatch's Start and Stop (`StartTimer`, `StopTimer`, WT25 —
   suggested "start the stopwatch", "stop the stopwatch", in `castle/timer.rs` `start_or_pause`) and a rule
   saved or paused (`RunRule`, `PauseRule`, K138 — suggested "save a rule", "pause a rule", when the
   receipt accepts); tell the Program the names.
1. **The hints' remaining lines (K46, K47, K49)**: what a token names — a Record's head and quantity, a
   Frequency's next beat with its countdown (the shared second, LF-3) — and the rule's saved bindings; they
   need the adapter to resolve a token (the rule row's `bindings` and `record`, a Frequency by slug): extend
   `LifeRun::Reading` with the rule's field and the token, and its reply with what the token names. The
   keyboard's way to the hint (a focused cell shows it, X3).
2. Run lince-next itself with a dev data directory (nested in a window, the hang watcher armed) and check
   both castles there by hand; the adapter-level tests on a real Cell are in.
3. The Protein Area's projection preview (TC62): the "Record selected" listener is built (LF-27,
   `crates/components/src/protein.rs` under `main`'s one-off, noted in `crates/content/HANDOFF.md`): an
   Area with `listen_record_selection` re-issues its query as `record {id}` (Records' query, answered by
   the adapter) unless one of its Records has unsaved edits. Left: the Program's setting for it ("Record
   selected listener: on" in the Area's settings, and saving it), and TC62's read-only panel for a
   projection preview, which needs the entry's preview flag (a second event, with `open-what-if`).
4. The Time Castle's remaining lines: the straight face's peek (TC63), the button's tint (TC67); cards
   (TC39–TC46) on the shell's anchored-cards arrangement, agreed with Shell on 27 November (its final
   shapes, landing later in its round 12; Shell tells Life and Content the commit, Content adds
   `w.card_anchors(owner, points)`): `Arrangement::Anchored(AnchoredLayout { node /* the dial's inner slot;
   0: the owner's space */, centre, radius, clearance /* 18 */, reach /* 30 */, gap /* "Clock event
   spacing", 8 */, slide /* "Card physics" */, string: Option<StyleId> })` and `ShellRequest::CardAnchors {
   owner, points: Vec<CardPoint { key, at /* in the node's space */, colour /* the string's: the band's
   colour at 45 %, premultiplied */ }> }`, which replaces the points whole (a card with no point is hidden).
   Life's side: spawn one card per band within the next aperture (at most 64; `ShellRequest::Spawn` as a
   Protein Area's cards, each an item of Life's with its own hit map and accessible name "{title} {time}"),
   send the points in the `dial` node's space when the bands change — and, for bands that follow a moving
   cursor (queued work, past points), when the seam redraws, never more often; despawn a leaving band's
   card; no floating cards in straight mode (TC45); hover cards (TC44) through `ShellRequest::Popup` at
   the pointer. TC41 changes to the Stage's row springs (no Dynamics bodies); the first cut may jump where
   a slide is asked. Cues (TC82–TC87) when the core has audio; a Stage-rotated face for the fixed cursor
   (LF-6).
5. Karma beyond the table, the Simulation and the readings (K34–K44, K67–K85, K98–K144): suggestions (a
   completion query), history, scheduled changes, commands, Ailuros, the execution line; the new rule and
   the open edits saved with the castle (K135); per-rule draft signals if rule tables grow (a keystroke
   runs one memo per row that exists today). Live sources still to ask for: Records with numeric
   extensions, Frequencies, Transfers, the execution state. Progress of a Simulation needs the backend's
   runner to report it (it reports none). Field ids: 97–99 are left in Life's first range; the second is
   100–139 (`main`, 27 November; 07 §2).
6. Frequency (F1–F62), Trust (TR1–TR143), instinct's reader, import and habit helper (I1–I62).
