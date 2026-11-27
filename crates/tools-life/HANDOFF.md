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
| Karma, Frequency, Trust, instinct | — | not started (order in `PARITY.md`'s status) |

Made for this crate under main's one-off: `World::set_strokes` in `crates/content` (`2cd14860`).

## Build, test, measure

- Build and test only through the guard: `crates/tools-life/scripts/cargo.sh test -p lince-tools-life`
  (dev shell, `target/next-life`, two jobs, the shared measuring-lock guard; `ENGINE=1` adds the
  engine's compiler wrapper for `lince-next`).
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

## Next steps

See `PARITY.md` and the queue in `07-workstreams.md` §2 (Life).
