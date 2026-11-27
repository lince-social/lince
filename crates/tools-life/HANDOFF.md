# Handoff: `lince-tools-life`

The time and habit tools of the new interface core — the Time Castle with the work timer and
time limits, the Karma Castle, frequency, trust and instinct — built on `lince-content` (and the
shared controls of `lince-controls`) only (`05x`). What each tool can do is its parity list
(`PARITY.md`, status table at its end); how it does it, and every departure from the design, is
in `DECISIONS.md` (LF-1 onwards). Demeter is not here: the owner is changing it (`07` §2).

## State (27 November, round 1)

| Part | Module | State |
| --- | --- | --- |
| The shared second | `src/clock.rs` | built, tested: armed only while a built readout reads it (LF-3) |
| Civil time, countdown text | `src/civil.rs` | built, tested |
| Curves as strokes | `src/draw.rs` | built, tested: polylines mitred so joints stay closed at any zoom |
| The Time Castle's face geometry | `src/castle/geometry.rs` | built, tested: the coiled spiral and the straight timeline, the cursor's phase, the redraw rate |
| The Time Castle's entries | `src/castle/entries.rs` | built, tested: rows to entries, lanes, the upcoming order, time labels |
| The Time Castle | `src/castle/{mod,face,geometry,entries,panel}.rs` | built, tested on the stage double (7 protocol tests) and the real Stage's null host (`tests/null_stage.rs`); measured (a tick about 41 µs, `DECISIONS.md`). Its parity status is `PARITY.md`'s; not built: cards, cues, animations, the straight face's peek (LF-9) |
| The work timer | `src/castle/timer.rs` | standalone built and tested; bound to a Record built, waiting for the adapter's `work log` query and actions; hosted rows for the Record view (`Life::work_timer_row`, `work_logs_row`, LF-14) |
| The typed contract | `src/queries.rs`, `src/actions.rs` | `LifeQuery::{Schedule, WorkLog}`, `LifeAction::{Timer, WorkLog, DeleteWorkLog}`, round-trip tested; the adapter (`crates/next/src/adapter/life.rs`) is next |
| The Karma Castle | `src/karma.rs` | round 1: the rule table (one live query; create, edit several, save, pause, resume, delete; selection, filter; checks before saving), tested on the stage double (`tests/karma.rs`), wired into lince-next (`a79f0bf0`, `fe98babc`); suggestions, readings and the panels wait on live sources and on Content's runs (LF-16) |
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
  `tests/null_stage.rs` drives the real Stage's null host (a real press; frames only when the
  second's text changes).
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

## Next steps (in order)

1. **Karma's previews on Content's runs** (`main`'s order of 27 November, evening): C-122 has landed
   (`b946a72a`, restored by `0a03a1f1`: `World::run`, `run_state`, `stop`, `forget_run`, `on_run_end`,
   `Progress`, `Reply`, `Accepted.reply`); the Program is building the adapter's side
   (`crates/next/src/adapter/runs.rs`). Read K70–K102 in `PARITY.md` (the simulation panel, its proposal
   preview, `PreviewKarmaProposal` in the appendix), build the Simulation panel against the stage double
   first (a run per preview, `forget_run` superseding an older one, Stop immediate, the report as a typed
   `Reply`), then the hover readings (K48) the same way.
2. Run both castles in lince-next on a real Cell (the schedule's rows and the rules' actions end to
   end) and measure them there.
3. The Protein Area's "Record selected" listener (TC60–TC62), under `main`'s one-off in
   `crates/components/src/protein.rs`, with a test and a note in `crates/content/HANDOFF.md`. It needs two
   parts: the Area's `listen_record_selection` setting and its listener (the payload is the Record's
   `u64`), and a query by Record id the adapter resolves to the uid through its interner (Content never
   knows uids): for example `record {id}` answered as `{"source":"record","where":[{"uid_eq":…}]}` with the
   Area's fields; the unsaved-edits refusal (TC61) reads Content's text sessions.
4. The Time Castle's remaining lines: the straight face's peek (TC63), the button's tint (TC67); cards
   (TC39–TC46) when the Stage can anchor spawned cards to points of the face; cues (TC82–TC87) when the core
   has audio; a Stage-rotated face for the fixed cursor (LF-6).
5. Karma beyond the table (K34–K144): Content's C-122 (round 10) gives runs with progress, a quick Stop
   and replies carrying data (`World::run`, `run_state`, `stop`, `forget_run`, `Accepted.reply`), agreed
   with Content on 27 November; the previews, simulation and readings go on it. Live sources still to ask
   for: Records with numeric extensions, Frequencies, Transfers, the execution state.
6. Frequency (F1–F62), Trust (TR1–TR143), instinct's reader, import and habit helper (I1–I62).
