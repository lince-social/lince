# Handoff: `lince-tools-life`

The time and habit tools of the interface core — the Time Castle with the work timer and
time limits, the Karma Castle, frequency, trust and instinct — built on `lince-content` (and the
shared controls of `lince-controls`) only (`05x`). What each tool can do is its parity list
(`PARITY.md`, status table at its end); how it does it, and every departure from the design, is
in `DECISIONS.md` (LF-1 onwards). Demeter is not here: it is `crates/interface/src/demeter/`, with its panel in `crates/tools-spaces`.

## Parity with the old interface (29 November, rounds 1–2)

The Castles were rebuilt to the old looks (`.agents/parity-plan.md`, "Status per component"; old source
`51684cbe`). Round 2:
- **Data in the captures:** the case grammar has `rule "slug" "Name" "Condition" "Threshold" "Consequence"`,
  `frequency "slug" "Name" "Cadence"` and `record KIND "Title" [slug "s"] [quantity N]` in the head
  (`crates/interface/src/driver/case.rs`, made in `suite.rs::prepare`). `karma-castle.case` photographs the
  rules, a line's hover actions, a selection, the new rule's line and the four panels (08–15);
  `frequency-castle.case` the list, the new and edit forms and the delete question (08–11).
- **The old editors' height:** an old editor's minimum height held its inside and its line came on top
  (36 drew 38, 30 drew 32). `form::editor_height` gives a field `inside + 2 × Control border thickness`,
  following the theme.
- **Karma:** each table line is as wide as its cells (the old grid rows), "Delete" at the right margin's end; the
  Scheduled changes heading 18 px with "Refresh outcomes" back; Commands and Ailuros headings on their own line;
  the Simulation panel framed in the table grid (14 in, 12 apart) with its form above its buttons and 22 px
  editors on a 22 px line; the firmware setup's parts 8 apart and its buttons in wrapping rows, as the old.
- **Frequency:** the icon buttons' line lies outside their 17 / 22 px square, as the old outline did.
- **Cleanup B (29 November evening):** the motto is done — the cause was the Stage's: its node tree
  never derived ROTATED / SCALED from a node's transform, so a turned node's text stayed on the exact
  path (upright rasters at turned pens); fixed in `crates/stage/src/scene/nodes.rs`, test
  `crates/content/tests/turned_text_gpu.rs` (lavapipe). `motto_arc` places each letter as below and
  rests it turned with an ease from and to the same turn. The skull is the old SVG's (106 strokes).
  The Record card's work log (`timer::logs`) is the old pager (Previous, "i / N" / "New work log",
  Next; Start and End; the Delete icon), as tall as its parts (it was a 240 px list); the stopwatch
  button is the old square 112 × 32 with a 16 px word.
- **Time Castle, round 2 notes (superseded above):** the motto's letters turned along the arc. The old wrote "memento mori" on the
  lower half of a circle centred on the skull, exactly as long as the text (11 px, letter spacing 2, radius =
  width / π, about 30 px). Tried: each letter an owner node at the old geometry, turned about its baseline's
  middle by an ease whose start and end are the same turn, then by a spin at a rate that never shows (epoch in
  the future on the Stage's monotonic clock). In the captures the letters stay upright in both, so a node's turn
  inside the controls does not reach its glyphs there; left as round 1 had it (upright, on a flatter arc).
  Next: find why (the Stage's spin and ease of an owner node under the controls' chunk), then place the
  letters as above.
- Tests that press the panels' buttons wheel inside the scrolling area (its middle): the status line under
  the scroll, while it says something, takes the bottom 22 px.

## State (28 November, round 4: the port to completion)

By the owner's order of 28 November (`07` §0) the old modules are ported and **compiled only**: `cargo check
--tests` and clippy on this crate, `cargo check --tests` of lince-interface on a clean snapshot of each commit.
**Nothing of round 4 was run** — no test, no nested program, no measurement. The round's tests are written
(`tests/frequency.rs`, `tests/karma_panels.rs`, the rewritten hint test in `tests/karma.rs`, unit tests in
every new module and in the adapter's files) and have never run: run them first.

Round 4's commits: `a0ba0e69` (the Karma Castle's remaining lines, the Frequency Castle, the adapter and the
Program side), `cee0d754` (a list's own name and revision out of Records' cells; the stopwatch's operations),
`ef1dc3da` (the older Karma tests brought in line: Tab counts 5, 9 and 6 in `tests/karma_null_stage.rs`, a
keystroke's bound 12 in `tests/karma.rs`, Simulations' Stops only in `tests/karma_sim.rs` — all from the code,
none run). Each was checked on a clean snapshot of itself (`cargo check --tests`, lince-interface with the engine's
wrapper). The old files of `karma_castle` (20) and `frequency_castle` (5) are ticked in
`.agents/port-chunks.md`.

**Simplified against the parity lists, on purpose** (each in `DECISIONS.md`): a device's Enable/Disable and a
frequency's save show when the Cell confirms, not at once (K115, F48–F49 changed ask for an overlay); the
Frequency Castle's delete question sits above the list (LF-42); a resolved local date is refused as changed by
comparing the section's texts, not its parsed date (K77); "Refresh results" and "Refresh access" stay (LF-39).

Trust and instinct are no longer here: `crates/tools-trust` and `crates/tools-instinct` (other agents). Life is
the Time Castle, Karma and Frequency.

| Part | Module | State |
| --- | --- | --- |
| The shared second, civil time, strokes | `src/{clock,civil,draw}.rs` | as round 3 |
| The Time Castle, the work timer | `src/castle/**` | as round 3 (built, tested, measured) |
| What panels share (round 4) | `src/form.rs` | kept form texts, a choice that cycles, the latest question of a kind, a live list's rows, plain refusals (LF-33) |
| The typed contract | `src/{queries,actions,runs}.rs` | round 3's, plus the three generic shapes: `LifeQuery::Rows`, `LifeAction::Do`, `LifeRun::Ask` → `Answer` (LF-33); `SaveRule` carries the fields' links |
| The Karma Castle | `src/karma.rs` | the rule table (round 1–2), now with shared fields (links), the execution line, info marks, "History" on each row, the panel buttons, the unsaved rules saved, a rule opened for another tool (K132) |
| Karma's hint | `src/karma/hint.rs` | what tokens name (one question, following the data), readings of calls, the keyboard's way (LF-35) |
| Karma's suggestions | `src/karma/suggest.rs` | a popup under the editor; Up, Down, Enter, Escape; links and elements (LF-36) |
| Karma's panels | `src/karma/{schedules,sim,history,commands,ailuros,firmware}.rs` | each built only while open, in one scrolling area (LF-37); the Simulation as round 2–3 |
| The Frequency Castle | `src/frequency.rs` | the live list, the countdowns, the form, save and delete (LF-42) |

## Round 3 in one paragraph

Committed: `f6ee643f` (a reading waits for a change first and follows three at once, LF-28; with `2401622f`,
the real-Cell tests waiting on events only) and the commit that carries this hand-off (the Time Castle on the
Stage's turn and anchored cards, hover cards, the peek, the tint, the running-band fix; LF-29–LF-32). Tests,
last run on the committed code on 28 November at 10:27: 73 in this crate pass (38 unit; 17 + 6 + 6 + 2 on the
stage double; 1 + 1 + 2 on the real Stage's null host); clippy clean on this crate (`--no-deps`). Life's 11
adapter tests in lince-interface (4 against a real Cell) last passed on 28 November at 01:24, with the cards already
in the crate. Measured under the lock: a fixed cursor's tick is 41.7 µs, the same as a moving cursor's — the
countdowns, and at the seam's steps the seam — where it was 77.2 µs, drawing the dial again about every 1.7 s
(`DECISIONS.md`, "Measurements (28 November, round 3)"). The commit's own tree was checked from a snapshot for
this crate (`cargo check -p lince-tools-life --tests --examples`); lince-interface was not checked on it — it names
nothing that changed here (`face::nearest`, `face::rests`, `Geometry::{face_every_ms, seam_every_ms}` are used
inside this crate only). At the round's end the target directory's profiles and the snapshot directory were
deleted: the next agent's first build is a full one.

**Not tested, so look here first if something is wrong:**
- Nothing of round 3 was seen in the running program (no nested lince-interface run, no GPU): the cards beside the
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
  engine's compiler wrapper for `lince-interface`).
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
  releases; `LIVE=<lince-interface's test binary>` also runs the real-Cell tests three times in the same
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
- The Program's field catalogue must name `lince_tools_life::FIELDS` (Life's range 80–139; 97
  `karma_links`, 98 `life_data`).
- Round 4: `Life::builder(Kind::Frequency(FrequencyDef { sub, filter, draft }))`, settings to save:
  `Life::frequency_settings`. `KarmaDef` also holds `drafts` (the new rule and open edits), `schedule`
  (the open schedule editor's draft, JSON) and `focus_rule` (a rule to open, not saved).
- Round 4's events: Karma hears nothing new; it emits `open-file` (`Arc<str>` path), `open-signal-video`
  (`u64` Signal), `choose-folder` (`u64` item; answered by `folder-chosen`, JSON text). The Program opens a
  Karma Castle for `open-rule` (the Time Castle's, a rule's uid), `karma::OPEN_RULE_DRAFT` and
  `karma::OPEN_KARMA`. The Frequency Castle emits `frequency-saved` (`Arc<str>` slug).
- Operations reported: `karma::OP_SAVE_RULE`, `karma::OP_PAUSE_RULE`, `frequency::OP_SAVE`,
  `castle::timer::{OP_START, OP_STOP}` (the Program's lesson engine does not map them yet).
- Every question, change and live list is named by a constant in the tool's module, with what it sends
  and reads: `karma::{EXECUTION, suggest::SUGGEST, hint::NAMES, history::HISTORY, schedules::*,
  commands::*, ailuros::*, firmware::FIRMWARE}`, `frequency::{FREQUENCIES, SAVE, DELETE}`.

## The Program side (`crates/interface`), committed

- `4373c9ac` (P-69's seam): `crates/interface/src/life.rs` — `TIME_CASTLE` ("life.time-castle"), `install`
  (Life with `ZonesDb`, a chrono-tz database the schedule editor could share), `declare` (settings read
  with defaults for anything unreadable, watched through `saving::watch`), `forget`, `seed_ops` (no
  default elements), `starting_settings` (the device's zone from `TZ` or `/etc/localtime`); store `KINDS`
  ("Time Castle", 420 × 420, Sands) and `TOOLS`; `window.rs` installs Life after the boards; fields
  80–96 and Life's `TOOL_FIELDS` line.
- `a79f0bf0` (P-73's plug-ins): `crates/interface/src/adapter/life.rs` — `Computed(LifeQuery)` for the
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
  engine's preview yields after every step, so the work ends at its next await. lince-interface installs
  `simulation::karma_preview` at the adapter's start (the Program's line).
- `adapter/life/live_tests.rs` (Life's): the castles against a Cell in the test's own directory, with
  the backend's Karma fixture (`crates/engine/tests/support/karma.rs`, included as the Simulation
  service's tests do): the rules saved, paused and deleted with the live query following; a schedule
  following a Record's dates; a Simulation on a copy, its Stop ending the work (the runtime's tasks back
  to their count); a reading following the data. They wait on events only (tasks beginning and ending on
  the Cell's runtime, receipts, a round trip through the adapter's loop) and assert no duration. Each
  prints what it measured:
  `ENGINE=1 crates/tools-life/scripts/cargo.sh test -p lince-interface --bin lince-interface adapter::life -- --nocapture --test-threads=1`.

## Round 4's Program side (`crates/interface`)

- `adapter/life.rs`: `LifeQuery::Rows` computed by `adapter/life/{karma,frequency}.rs` (`concerns`, `rows`),
  `LifeAction::Do` built into the engine's typed action by their `change`, `SaveRule` with references to
  shared fields, the rule rows' `karma_links`.
- `adapter/life/asks.rs`: the generic question run (one-shot, or following the data with LF-28's pacing);
  `adapter/life/karma.rs`: the execution line, schedules, commands, devices, suggestions, names, history,
  date resolutions, a device's token; `adapter/life/firmware.rs`: the firmware setup's steps on
  `lince-ailuros`; `adapter/life/frequency.rs`: the list and the two changes; `karma_runs.rs`: a reading on a
  rule is read as the rule bound it (K49).
- `life.rs`: the kinds `life.karma` (its drafts and schedule editor saved; the three opening events) and
  `life.frequency` (filter and draft saved); `store.rs`: the "Frequency Castle" entry; `fields.rs`: 97, 98;
  `Cargo.toml`: `lince-presentation-models` (models) and `lince-ailuros`.

## Chunk 5e's life and media lines (28 November evening; written only, never compiled or run)

- **Sound cues (TC82–TC87)**, `src/castle/cues.rs`: one service for every clock (`castle::cues::Cues`, made by
  `Life::install`, reached through `castle::Store::cues`). A clock whose sound is on hands it the cues of its
  entries from an effect in `castle::castle`; the service keeps them by clock (`Queue`: each occurrence once,
  at most 5 s late, simultaneous blips merged, the spoken one over the blip), waits with one `World::after`
  timer (at most a minute) and sounds what is due: a blip through `lince_tool_hosts::SoundCue` (this crate now
  depends on `lince-tool-hosts`; `Cargo.lock` gets the line at the first build), a title through the Program's
  `Speech` (`Life::set_speech`), one run after another. The Sound tab's "Next voice", "Test sound" and error
  line are the service's. Program side: `crates/interface/src/life/cues.rs` (the `fiote.input` `Read` run); the
  audio service is `crates/interface/src/media/devices.rs`'s, never a second one.
- **The projection preview (TC62)**, `src/castle/preview.rs`: a selected preview entry emits "Projection
  selected" (JSON text) instead of "Record selected"; a Protein Area with the listener on hosts
  `Life::projection_preview()` under `lince_tool_hosts::ProjectionPreview` (the hook is the last lines of the
  Area's builder in `crates/components/src/protein.rs`) and opens the panel as a popup against its status
  line, with "Close preview" and "Open originating rule". TC62 changed: the Area's cards are not hidden.
- **The schedule source editor (TC88–TC90)**, `crates/interface/src/life/source.rs`: `edit-schedule-source` opens
  the Protein Castle as the clock's query editor (Records' "edit-query", `Scope::Clock`, starting from the
  clock's filters and order: two hunks in `crates/interface/src/records.rs`); each run of the editor
  ("query-run") reaches `Life::set_castle_schedule` (filters, work order, name), or `Life::castle_say` with
  why not. TC90 changed: the editor stays open, as every query editor does.
- Tests are written beside the code (`cues`, `preview`, `source`); none has run.

## Waits on the backend

- A signal when a command's run ends and when a device's reading arrives (until then the lists are computed
  on every sync event and "Refresh results" / "Refresh access" stay, LF-39); the same for the execution state.
- A question's Stop ends it at its next await: the engine's own work of one reading, one history or one date
  resolution is not interrupted (they are short); the firmware steps are cancelled at their next check.
- Windowed completion: suggestions read every Record of the Cell at most once a second while asked (LF-36).
- A choice of voices and a volume for spoken titles (TC82, TC86): the Cell has one voice, read at its own
  level; "Next voice" finds an empty list and the volume applies to blips only.
- A schedule source in another Cell (TC89, "Cell organ UID"): the adapter's Schedule runs on the local Cell.

## Next steps

1. **Run what round 4 wrote** (nothing was run): `crates/tools-life/scripts/cargo.sh test -p lince-tools-life`,
   then `ENGINE=1 crates/tools-life/scripts/cargo.sh test -p lince-interface --bin lince-interface adapter::life`. Expect
   failures where a test's expectation was written without running it; the code's intent is in PARITY's
   status table and LF-33–LF-42.
2. Both castles and the Frequency Castle in the running program (round 3's step 1, never done).
3. The Program's lesson engine: map `karma::OP_SAVE_RULE`, `karma::OP_PAUSE_RULE`, `frequency::OP_SAVE` and
   the stopwatch's `castle::timer::{OP_START, OP_STOP}` (WT25) to its operations.
4. The Time Castle's remaining lines: TC62 (the projection preview's panel), TC106 (band drag: the owner's
   decision). TC41 (cards slide) is the Stage's `slide` (stage DS-122). **TC37 (bands fall in, fall out and
   blend) was written on 28 November night by the Stage's port agent, never compiled or run:**
   `src/castle/bands.rs` keeps a node per band under the dial or the seam and gives the Stage each move with
   `World::ease` (stage DS-131). The tests in `tests/castle.rs` and `examples/measure.rs` that count the dial's
   and the seam's strokes or chunks predate it: the bands are in nodes of their own now.
5. For speed, if the Time Castle's tick is looked at again: see `DECISIONS.md`, "Measurements (28 November,
   round 3)" and LF-30's last sentence.

**Blocked, noted:** sound cues (TC82–TC87: the media core's audio; the settings are kept and saved); a
Simulation's progress (the backend's runner reports each step since `869f9396`, 28 November, and the adapter's run passes it on; written and compiled only, never run — check that the panel's bar shows).
