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
| The Time Castle | `src/castle/{mod,face,geometry,entries,panel}.rs` | built, tested on the stage double (7 protocol tests) and the real Stage's null host (`tests/null_stage.rs`); measured (a tick about 41 µs, `DECISIONS.md`). Its parity status is `PARITY.md`'s; not built: cards, cues, animations, the straight face's peek (LF-9) |
| The work timer | `src/castle/timer.rs` | standalone built and tested; bound to a Record built, waiting for the adapter's `work log` query and actions; hosted rows for the Record view (`Life::work_timer_row`, `work_logs_row`, LF-14) |
| The typed contract | `src/queries.rs`, `src/actions.rs`, `src/runs.rs` | `LifeQuery::{Schedule, WorkLog, KarmaRules}`, `LifeAction::{Timer, WorkLog, DeleteWorkLog, SaveRule, PauseRule, DeleteRule}`, `LifeRun::{Simulate, Reading}` with the reply types `SimReport` and `Reading` (Content's C-122: a run's reply is typed data the adapter makes), round-trip tested; the adapter answers the queries and actions (`crates/next/src/adapter/life.rs`); its run parser comes with the Program's P-76 (below) |
| The Karma Castle | `src/karma.rs` | the rule table (one live query; create, edit several, save, pause, resume, delete; selection, filter; checks before saving; "@name" tokens accented, K18), tested on the stage double (`tests/karma.rs`, 5), wired into lince-next (`a79f0bf0`, `fe98babc`); a cell is re-made only when its editor opens or closes (LF-24) |
| Karma's Simulation panel | `src/karma/sim.rs` | built on Content's runs (LF-19–LF-23): one run per Simulation, Stop in the same turn, progress as its own text and bar, the report as typed data, a changed draft ending the run in flight, "Earlier draft or data" computed, the form kept and saved, other tools by named events; tested on the stage double (`tests/karma_sim.rs`, 6) and on the real Stage's null host (`tests/karma_null_stage.rs`: keys through the Stage; a run under way composes nothing while nothing arrives). The adapter's side (the engine's `PreviewKarmaProposal` as a run) is the next step |
| Frequency, Trust, instinct | — | not started (order in `PARITY.md`'s status) |

Made for this crate under main's one-off: `World::set_strokes` in `crates/content` (`2cd14860`).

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
  releases). Figures in `DECISIONS.md`, "Measurements".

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
- **Agreed with the Program (P-76, its `adapter/runs.rs`, landing in its next commit):** a tool's run
  parser is `fn(spec, record uid, &dyn Fn(u64) -> Option<String>) -> Option<Result<Box<dyn Run>, String>>`
  (the resolver turns Content's Record ids into uids: a Simulation names each proposed rule by id);
  `Run::start(self, engine, ctx) -> Work`, `Run::preview()` (at most four at once), `RunCtx::progress`
  (latest-only, 16 ms), `RunCtx::stopped()`, `RunCtx::changed()` (resolves at the Cell's next data
  event: a reading that follows); Stop aborts the run's task, and the engine's preview yields after
  every step, so the work ends at its next await; lince-next installs `simulation::karma_preview`.
  Life adds `life::run` to `RUNNERS` when that commit is in.

## Next steps (in order)

1. **The adapter's side of Karma's runs** (`crates/next/src/adapter/life.rs`, when the Program's P-76 is
   committed): `pub fn run(spec, record, uid)` reading `LifeRun::parse`; `Simulate` builds
   `engine::karma_preview::Request` (each proposal's rule through `uid`; `copied`'s checks and limits),
   runs `Action::PreviewKarmaProposal` inside the run's task (a preview) and answers a `SimReport` with
   names resolved (Record heads, rule names, else ids); `Reading` evaluates `PreviewKarmaReading`, reports
   it as `Progress.partial`, and again after `ctx.changed()`, at most once a second. Then Life's line in
   `runs::RUNNERS` (a private-index commit). The backend's runner reports no progress yet: the panel shows
   it when it comes.
2. **The hints (K45–K50)** on the `Reading` run: pointing at a field's cell (or focusing it) shows its
   tokens' readings in a live popup (`lince_controls::popup`), after a short dwell; the run is forgotten
   when the hint goes. Decided so far: no node and no hit region per token (LF-24: a press on a token must
   still open the cell's editor, and Content does not pass a press to an ancestor), so the hint is the
   cell's, listing each token; the adapter resolves what a token names (a Record's head and quantity, a
   Frequency's next beat) through the rule's bindings (K49) and evaluates the enclosing reading (K48).
3. Run both castles in lince-next on a real Cell with a dev data directory (the schedule's rows, the
   rules' actions, a Simulation and its Stop end to end) and measure them there.
4. The Protein Area's "Record selected" listener (TC60–TC62), under `main`'s one-off in
   `crates/components/src/protein.rs`, with a test and a note in `crates/content/HANDOFF.md`. It needs two
   parts: the Area's `listen_record_selection` setting and its listener (the payload is the Record's
   `u64`), and a query by Record id the adapter resolves to the uid through its interner (Content never
   knows uids): for example `record {id}` answered as `{"source":"record","where":[{"uid_eq":…}]}` with the
   Area's fields; the unsaved-edits refusal (TC61) reads Content's text sessions.
5. The Time Castle's remaining lines: Content's C-124 (`d6940206`) lets LF-11's workaround go — call
   `w.keep_rows_on_reissue(sub)` once and drop the kept entries; the straight face's peek (TC63), the
   button's tint (TC67); cards (TC39–TC46) on the shell's anchored-cards arrangement (agreed with Shell on
   27 November: `Arrangement::Anchored`, `ShellRequest::CardAnchors` with points in the dial's node, the
   Stage's springs instead of Dynamics bodies, a string per card in its row's colour; Shell tells the
   commit); cues (TC82–TC87) when the core has audio; a Stage-rotated face for the fixed cursor (LF-6).
6. Karma beyond the table and the Simulation (K34–K85, K98–K144): suggestions (a completion query),
   history, scheduled changes, commands, Ailuros, the execution line; the new rule and the open edits saved
   with the castle (K135); per-rule draft signals if rule tables grow (a keystroke runs one memo per row
   that exists today). Live sources still to ask for: Records with numeric extensions, Frequencies,
   Transfers, the execution state. Field ids: 97–99 are left in Life's range; ask `main` for a second
   range before Frequency and Trust.
7. Frequency (F1–F62), Trust (TR1–TR143), instinct's reader, import and habit helper (I1–I62).
