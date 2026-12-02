# Decisions taken while building `lince-life`

The time and habit components (the Time Castle with the work timer and time limits, the Karma Castle,
frequency, trust and instinct) on the content core. What each component can do comes from today's
product (its parity list, `PARITY.md`); how it does it comes from the design
(`04-tuned-architecture.md`, `05ab`, `05ag`, `05k`, `05e`, `05f`, `05ah`, `05u`, and
`crates/components/PORTING.md`). Every place where the code departs from the design, fills a gap
the design leaves, or chooses between readings is listed here. **gap**: the design does not cover
it; **deviation**: done differently; **interim**: stands in until another workstream delivers;
**reading**: a choice between possible readings.

## Method

- **LF-1 — Parity first, from the product; behaviour from the design** (the owner's clean-room
  rule). Each component's capabilities were collected from `crates/interface/src/native/<component>*`, its
  tests, its Laboratory rules, its labels in `crates/i18n`, its view models in
  `crates/presentation-models` and the backend calls it makes, into `PARITY.md` as behaviour lines
  (`05ah` step 1). The old modules were read for *what* only; nothing of their structure, state
  handling or update loops is carried over. A line where the design has a better answer is marked
  "changed" with the design's default.
- **LF-2 — Line prefixes**: TC the Time Castle, WT the work timer, TL time limits, K the Karma
  Castle, F the Frequency Castle, TR the Trust Castle, I instinct. Tests name the lines they check.

## Shared parts

- **LF-3 — One shared second, armed only while read** (reading of `05ab` §3 and the owner's rule
  "a timer ticking on screen must cost only its own text, once a second"). `clock::Clock` holds the
  current second in one signal. A computation that shows time reads it through `Clock::second`,
  which arms a Content timer for the next whole second when none is armed; each tick advances the
  signal and arms the next one only while the signal still has readers. A countdown that is not
  built (its item released, hidden or too small) is not a reader, so a scene where no time is
  shown has no timer at all, and a shown countdown re-runs its own label and nothing else. The wall
  clock is a source the Program or a test replaces (`Clock::set_source`), so tests advance a fake
  clock and run Content's timers instead of waiting.
- **LF-4 — Shell, Program and other components' parts are listed but not built here** (reading of `05ac`, `05x`;
  as lince-boards B-07). Store entries, restore messages, the component API, custom Castles, credits, the
  Laboratory and the tutorial's lesson engine appear in the lists for completeness; they belong to the shell
  and the Program (the saved scene). Parts another component builds — the Protein Area that listens to "Record
  selected" (TC60–TC62), the Protein Castle that edits the castle's schedule source (TC88–TC90), the
  customisation panel (TC93), the Record card's "Work timer" field (WT3) — are reached through named events
  or a builder the Program installs with `World::set_ext`, never a dependency.
- **LF-5 — Time limits are the Stage's tooltip timer** (reading, from the inventory). The product's only time
  limit is a tooltip hiding 10 seconds after it appears (anchored tooltips never). On the new core the Stage
  holds that timer (`lince_wire::screen::TOOLTIP_NS`, stage `shell/screen.rs`, lince-workspace TT12–TT13), so
  TL1–TL6 hold without any code here and Content is not woken; TL7 (the Laboratory pausing deadlines) is the
  Laboratory's; nothing in the product sets another duration (TL8–TL9).

## The Time Castle

- **LF-6 — Three layers, three moments** (reading of `05ab` §3 and §6; TC13–TC16 changed). The face is owner
  nodes that change at their own rates: the disc with its two circles (only on a size, mode or aperture
  change); the dial's layer — the ticks and the bands wholly ahead (when the schedule changes, when an entry's
  start or end passes or comes within the aperture, when a major tick passes, and on a turning face when the
  rim has moved half a pixel, `Geometry::face_every_ms`); the seam — the hand and the band ends at it (when the
  hand's tip has moved half a pixel, `Geometry::hand_every_ms`: about 1.4 s at 420 px with a one-hour
  aperture); and text: the digits (a memo, so "HH:MM" re-encodes once a minute) and each visible upcoming
  row's countdown (its own chunk, once a second). The three moments are memos over the shared second (LF-3):
  a tick re-runs them (a few comparisons) and the countdowns, nothing else (asserted: at most 8 computations,
  no stroke re-encoded). "One timer for the next boundary" (`05ab` §3) is realised as a binary search of the
  sorted boundaries on the tick the countdowns need anyway.
- **LF-7 — The coiled face is one turn: a dial, not a helix** (reading, from the inventory: the horizon always
  equals the aperture, TC71). The product drew a 3D helix seen from above; with one turn it is a circle, so
  the face is flat: bands are arcs in lanes outside the rim (TC32–TC33), a band covering the whole aperture
  closes the circle at the hand. Curves are strokes sampled every 3° and mitred (`draw`, joints closed at any
  zoom); range bands have square ends (round caps would be render's shader item); the skull is a stroke
  drawing and "memento mori" a straight label above it (no glyphs on an arc on the core).
- **LF-8 — A band keeps its lane** (TC33 changed). The product moved a band between lanes as overlaps began
  and ended, with a blend; here a range takes the lowest lane free at its start and keeps it to its end, and
  points take lanes after the ranges running at their time. Stable lanes need no per-frame blend and keep a
  band where the eye left it.
- **LF-9 — Not built in round 1, each waiting on another part** (gap). Floating and hover cards (TC39–TC46):
  cards attached to points of the face need a Stage arrangement (Content sends no positions; queued for the
  shell's arrangement work, `main`); the settings are kept and saved. Sound cues (TC82–TC87): the core has no
  audio yet (the media core); the settings are kept and saved, "Test sound" and "Next voice" say so. Band
  animations (fall-in, fade, unwinding in 0.3 s, TC2, TC37): what moves at the frame rate is the Stage's;
  bands appear and leave at once, as the product does with "Card physics: off". "Try another date",
  "Open originating rule", "Theme and tokens" and "Schedule source" are named events
  (`castle::{OPEN_WHAT_IF, OPEN_RULE, CUSTOMISE_ITEM, EDIT_SCHEDULE_SOURCE}`, TC60–TC62, TC68, TC78, TC88
  changed); the Program answers the source editor with `Life::set_castle_source`.
- **LF-10 — "Record selected" carries the Record** (reading of PORTING §6). The product's payload held the
  Record, its Cell, the occurrence and the zone; on the core an event carries plain values that compositions
  read, so it is the selected entry's Record (`u64`). The listening Protein Area (TC60–TC62) is components'
  (main's one-off granted for `components/src/protein.rs` when Life gets there).
- **LF-11 — The window slides by re-issuing the query, and the face keeps its entries meanwhile** (TC29
  changed, interim). Content's store empties a subscription that is issued again until its new snapshot; the
  castle keeps the last entries while the subscription loads, so the face never flashes empty. A store-level
  "re-issue keeping the rows" would make this unnecessary.
- **LF-12 — Completion is a quantity write shown at once** (TC54 changed). Space writes the entry's Record's
  quantity 0 (the adapter maps it to `Mutation::Quantity`); the Record's entries are hidden at once and come
  back with the refusal's reason; once accepted they stay hidden 5 s more, until the answer without them.
- **LF-13 — The castle's status is spoken where it is not shown** (main's accessibility condition). The face is
  drawn, so its bands are described in the dial layer's accessible name ("2 scheduled; Stand-up 09:50 –
  10:05; Review 10:20 – 10:30", at most 20, re-said only when the bands change, never per second); the upcoming
  rows are list items with their texts; the status (refusals, the simulation's state) is a polite live label
  even while the controls are closed.

## The work timer

- **LF-14 — The work timer is hosted, never depended on** (agreed with Records). It shows in the castle's
  "Stopwatch" tab, and as the Record view's "Work timer" row and work-log list: `Life::work_timer_row` and
  `Life::work_logs_row` give the Program closures it puts in the Record components' `Hosted` slot; neither crate
  names the other. Its fields (`estimate_min`, `spent_seconds`, `running_since`, `work_logs`) are Life's, in the
  Program's catalogue range 80–99.
- **LF-15 — Start, Pause and log edits are typed actions** (WT12, WT18 changed). `LifeAction::Timer` and
  `WorkLog`/`DeleteWorkLog` go through `World::action` and the adapter's `life.rs` to `Mutation::Timer` and
  `Mutation::WorkLog`; the button shows the new state at once and returns on a refusal; edits of an interval
  save on Enter or on leaving its field. Standalone intervals follow the backend's rules locally (WT9).

## Measurements (27 November, `05ah` step 6)

`examples/measure` on the stage double, Content's time only: a 420 × 420 clock with 40 entries over its window
(12 within the aperture, several overlapping), the `fast` profile, three runs under the lock
(`scripts/measure.sh`, quiet by `wait-quiet.sh`, but the desktop's load average 10.7–13.9, package 77–82 °C,
GPU 14 % busy; binary built from `2c442687` with other workstreams' uncommitted changes recorded beside it).
Results in `target/next-life/measure/20261127-114756/`. Median of the three runs' medians (their range); the
most computations one event ran.

| Event | Content time | Computations |
| --- | --- | --- |
| A tick, moving cursor: the visible countdowns (the seam's redraw every ~1.7 s in the tail) | 40.9 µs (36.4–47.0); p90 50–59 µs | ≤ 12 |
| A tick, fixed cursor: the face turning every ~1.7 s at this size, so most ticks redraw ticks and bands | 147 µs (146–162); p90 184–293 µs | ≤ 14 |
| One entry's time changing (its band moves) | 161 µs (156–162) | ≤ 7 |
| The schedule's answer arriving whole (40 entries, each moved) | 317 µs (286–320) | ≤ 27 |
| A press near a band: the selection and "Record selected" | 3.4 µs (2.2–3.8) | ≤ 8 |
| Opening the controls (the Clock tab built) | 171 µs (169–233) | ≤ 21 |

Readings: a ticking clock costs its countdowns' text, about 41 µs a second (0.004 % of a core), and nothing
when it is not shown (asserted; on the real Stage a second that does not change composes no frame). A turning
face (fixed cursor) costs about 0.15 ms a second, from redrawing its ticks and bands when the rim has moved half
a pixel; an owner node rotated by the Stage would leave only the countdowns (the later item of LF-6). One
entry's change re-reads all 40 entries and redraws the dial's layer (161 µs): the design asks for one band's
strokes; per-entry memos and a layer per band are the next step if schedules grow.

## The Karma Castle

- **LF-16 — Round 1 builds the rule table, the castle's live part** (`main`'s order: Karma's live parts first).
  One live query, `LifeQuery::KarmaRules` ("karma rules": every readable rule, newest first, with `name`,
  `slug`, `revision`, `rule_state` and the three fields' text), and three typed actions on the rule's Record:
  `SaveRule` (the backend's `SaveKarmaRule` with the fields as text, at the revision the edit started from),
  `PauseRule` (`SetRecurrencePaused`) and `DeleteRule` (`DeleteRecurrence`). Not built, each waiting on the
  backend or on Content: the execution line (K3, K8: the roster's state as a live row, not a 5-second poll),
  field suggestions and live readings (K36–K50: they need the Record, Frequency and Transfer lists as live
  sources and, for readings, receipts that carry data), shared fields (K33, K44), rule history (K68–K69),
  scheduled changes, the simulation, commands and Ailuros (K70–K130: one-shot answers today; `main` arranges
  receipts with data and cancellable jobs when Life reaches them).
- **LF-17 — Changes show at once and overlap** (K52–K54, K64–K66 changed, `05f` §8). "Save" sends every open
  edit at once, each closing when its receipt accepts it, a refused one staying open with the reason; a
  confirmed deletion hides its rule at once and brings it back with the reason on a refusal; pausing several
  rules sends them together. Nothing freezes the table while answers are on their way.
- **LF-18 — Fixed columns; the row's buttons always shown** (K15, K19 changed). A virtual list cannot fit a
  column to its widest cell without reading every row, so the columns have fixed widths (name 150, slug 120,
  condition 270, threshold 90, consequence 210 px) and a cell cuts what does not fit; "Pause rule" or "Resume
  rule" and "Delete {label}" are always shown beside a row, so the keyboard and a screen reader reach them
  (X3), not only on hover.

- **LF-19 — A Simulation is one run; a change of what it captured ends it; nothing restarts by itself** (K90
  changed, open question Q4 settled; `05ag` §A–§B, Content's C-122). "Run unsaved Rules" starts a run owned by
  the castle's item with the typed request `LifeRun::Simulate` (`src/runs.rs`: the new rule and every open edit as
  they would be saved, the form's spans, limits, inputs and checks). The button is "Stop" while the run is under
  way; "Stopping…" shows in the same turn and the Program is asked once; progress costs its own text and its own
  bar (at most 3 computations a report); the report is typed data (`SimReport`, its names resolved by the
  adapter) and the panel writes its lines. Changing a rule or the form the run captured forgets the run — stopped,
  its late answer dropped by its id — and says so; a new run starts only when the user asks, because a run costs
  up to its real running span (a minute by default, 12 hours at most), so the design's "cancels the preview in
  flight and asks for a new one" stops at cancelling. The Cell's own changes (another rule saved, data moving)
  never end a run: on a busy Cell no run would finish.
- **LF-20 — "Earlier draft or data" is computed, not latched** (K94, reading). A finished result is marked while
  the unsaved rules or the form differ from what it ran on, while the saved rules differ from those it ran among,
  or when its report says the Cell's data changed during the run; typing the same text again takes the mark away.
  Changes of other Records after the run are not marked: on the new core the castle holds no list of every Record
  (K6 changed), and the result's first line carries its time.
- **LF-21 — The panel shows its buttons and its result first, then the form; it is built only while open** (K86,
  K87, K144 changed). The panel shares the castle's height with the rules and scrolls on its own; "Run unsaved
  Rules" and what the run says are at its top, so they stay in view; the six fields follow. The form's texts live
  in the castle's kept state and are saved with it (K135): one setting per field, kept only while it differs from
  a new castle's, so a keystroke saves one short text and a 64 KiB "Controlled inputs" is never copied (the
  saved scene shares the text). A saved text over its limit, or copied checks over 1 MiB, come back as a new
  castle's (K136 changed: nothing is skipped).
- **LF-22 — Other components through named events** (K95–K97 changed). "Open Simulation" emits `open-simulation` with
  the castle's item. "Use Simulation checks and limits" emits `simulation-limits-wanted` with a token and applies
  the first `simulation-limits` answer that carries the token (the span as milliseconds, the evaluations, the real
  span; its checks and limits kept as JSON and sent with the run); a second answer with the same token means two
  Simulation Castles, so the form goes back and the message says to open one; with none, the message stays. A
  confirmed run (K97) is reported as the operation "simulate unsaved rules". The Simulation Castle itself is not
  Life's: until it exists nothing answers.
- **LF-23 — A key sees what the key before it made: found here, fixed in Content** (gap; `05d` §7). Content
  handled the input of a turn and then ran its effects once, so a key and a press in one turn captured a draft
  the key had not reached yet, and a key typed right after Enter on a cell found no editor. The real-Stage test,
  which sends its keys at once, found both. Life first ran the pending reactive work in its own handlers; Content
  then made it a rule of the core (C-129, `5744ff9a`: each input event's dependents run before the next event is
  handled), and Life's handlers no longer flush anything. The test still sends its keys at once.
- **LF-24 — A rule's cell is re-made only when its editor opens or closes** (round 1's defect, found by the
  real-Stage test). Round 1's cells each read every draft, so one keystroke rebuilt every visible cell, the open
  editor included: its caret went to the end and it took the keyboard back from wherever it had gone. Now a row
  has one memo of its own draft, a cell one memo of "my editor is open", and its text is a bound label: a
  keystroke runs one memo per row that exists and the edited rule's own labels, and no row is made or disposed
  (asserted). "@name" tokens outside quotes are in the accent colour (K18) as colour spans of the cell's one
  label — no node and no hit region per token; an edited rule's cells are tinted, since the accent now means a
  token (K32). Refusals show their plain reason, without "conflict: ", "forbidden: " or "store: " (K142 changed).

- **LF-25 — A field's hint is the cell's, and each reading is a run that follows the data** (K45, K48, K50
  changed; `05ag` §A "latest-only values"). Pointing at a field's cell for 0.35 s opens a hint below it
  (`lince_controls::popup`, on the tooltip layer, never taking the pointer) that lists the reading of each token:
  the innermost call still open around it (`sum(@balance, 30d)`), else the token alone, whose value is its
  Record's quantity. Each reading is `LifeRun::Reading`, a run that stays under way while the hint shows: the
  adapter evaluates it on the Cell at once and again after the Cell's next data event, at most once a second, and
  an unchanged value sends nothing; a value is the run's partial result (`Progress.partial`, typed, no field id,
  nothing in the Record store). The hint's lines read their run's state: "Loading reading…", "{reading}: {value}",
  "No reading", or the Cell's refusal. The pointer leaving, a press on the cell, a dismissal, the cell's text going
  and the castle closing each forget the runs (stopped). A pointer passing over a cell starts nothing. Not built:
  what a token names (a Frequency's next beat with its countdown, K46; a Record's head, K47), the rule's saved
  bindings (K49: a reading is evaluated as written), and the keyboard's way to the hint. Not per token (K18's
  hints on each token) because a token has no node of its own (LF-24).
- **LF-26 — The adapter's side of Life's runs** (`crates/interface/src/adapter/life/karma_runs.rs`, on the Program's
  P-76). A Simulation is the engine's `PreviewKarmaProposal` awaited inside the run's own task: the Simulation
  service copies the Cell's data, steps the copy and yields after every step, so the adapter's Stop (the task
  aborted) ends the work at its next await and the temporary copy goes with the dropped future. The request is
  built from Life's typed one (each proposed rule's uid through the adapter's interner; the copied checks and
  limits; checked with the backend's own `Request::validate`); the report is converted to Life's `SimReport` with
  its names resolved there (every readable rule's name, the head of each Record it names), so the castle holds
  no list of Records. The backend's runner reports no progress, so the panel's bar shows only when a later
  backend sends some. A test Cell needs the backend's Karma fixture (an Organ, its roster and keys) before it
  may run rules; lince-interface installs `simulation::karma_preview` at the adapter's start (the Program's line).

- **LF-27 — The Protein Area hears "Record selected"** (TC60–TC61; `crates/components/src/protein.rs` under
  `main`'s one-off). An Area with `listen_record_selection` listens in its kept scope and re-issues its own query
  as `record {id}` — the text of Records' `RecordQuery::Record`, which the adapter answers by the Record's id, so
  neither crate names the other and no new adapter arm is needed. While one of its Records has an edit not yet
  saved (`World::save_status` of the card's fields, the body and the quantity) the query stays and the Area's
  status line says "Save the current Record edits before selecting another occurrence." The switched query is
  view state, not saved. TC62 (the projection preview's panel) is not built: the event carries the Record only
  (LF-10).

- **LF-28 — A reading waits for a change first, and follows three at once** (K48, K50 changed; round 2's open
  step). Round 2's reading slept its second and only then looked for a change, so a change that came just after
  an evaluation showed a second late (1,007 ms measured). Now it waits for the Cell's next data event first and
  then for its turn: three changes are followed at once and one more each second, and the evaluation a reading
  starts with — its hint opening — does not count. One allowance was tried first and was not enough: on the real
  Cell the event of the Record's own creation, still on its way when the reading started, used it, and the write
  that mattered waited out the second again (1,003 ms). A stream of changes still costs one evaluation a second;
  a change after a quiet moment shows at once (on the real Cell 139 ms after the write, its acceptance included,
  and a second change 24 ms after its write; a debug build beside other workstreams' builds, load average 10–13).
  The real-Cell tests now wait on events only — a run's tasks beginning and ending on the Cell's runtime, its
  receipts, a round trip through the adapter's loop — never on a fixed time, and assert no duration: under load a
  wait takes as long as it takes. (The practice Simulation's own 5 s real-time limit, which ended a loaded run
  "Reached the running time limit" with no evaluation, went in 2401622f.)

## The Time Castle after Content's C-124 (round 2)

- **LF-11 is superseded**: `World::keep_rows_on_reissue` (C-124, `d6940206`) keeps a subscription's rows while
  it is issued again, so the castle no longer keeps its own copy of the last entries; the face still never
  flashes empty when the window slides (the same test).

## Measurements (27 November, round 2)

**Content's time per event** (`examples/measure` on the stage double, the `fast` profile, three runs under the
lock with `scripts/measure.sh`; quiet by `wait-quiet.sh`, load average 5.5–5.8 falling from 13, package
79–82 °C, GPU 1–2 % busy; binary built in the shared tree at `939d14c4` with other workstreams' uncommitted
files recorded beside it). Results in `target/next-life/measure/20261127-234809/`. Median of the three runs'
medians (their range), the three runs' p90, and the most computations one event ran. The Time Castle's lines are
round 1's scenarios again (a tick 40.9 µs then; Content has become faster since, and the castle no longer
copies its entries).

| Event | Content time | p90 | Computations |
| --- | --- | --- | --- |
| Time Castle: a tick, moving cursor | 24.4 µs (24.3–27.9) | 28–37 µs | ≤ 12 |
| Time Castle: a tick, fixed cursor (the face turning) | 77.2 µs (76.3–77.7) | 90–126 µs | ≤ 14 |
| Time Castle: one entry's time changing | 152.7 µs (152.1–163.8) | 176–248 µs | ≤ 7 |
| Time Castle: the schedule's answer whole (40 entries) | 201.7 µs (198.6–227.4) | 257–397 µs | ≤ 27 |
| Time Castle: a press near a band | 2.2 µs (2.1–2.3) | 2–3 µs | ≤ 8 |
| Time Castle: opening the controls | 110.1 µs (100.6–114.5) | 131–192 µs | ≤ 27 |
| Karma: a keystroke in a rule's editor, 40 rules (LF-24) | 46.8 µs (46.4–47.7) | 52–72 µs | ≤ 39 (one memo per row that exists) |
| Karma: opening the Simulation panel | 193.9 µs (193.8–197.0) | 256–306 µs | ≤ 18 |
| Karma: "Run unsaved Rules" (the request built and sent) | 65.6 µs (65.3–71.3) | 78–122 µs | ≤ 8 |
| Karma: a progress report (its text and its bar) | 20.7 µs (20.5–21.9) | 24–26 µs | ≤ 3 |
| Karma: "Stop" ("Stopping…" in the same turn) | 52.4 µs (51.9–58.6) | 71–96 µs | ≤ 7 |
| Karma: the Program's Stopped answer | 46.1 µs (45.4–52.5) | 64–109 µs | ≤ 6 |
| Karma: a report of 12 lines landing | 89.4 µs (83.7–93.6) | 197–225 µs | ≤ 6 |
| Karma: the draft changing under a shown result | 120.9 µs (119.6–126.5) | 142–175 µs | ≤ 43 |
| Karma: a field's hint shown (three readings asked, the hint built) | 12.1 µs (11.9–13.1) | 22–31 µs | its three labels |
| Karma: a reading's value arriving | 4.5 µs (4.5–4.6) | 6–7 µs | ≤ 1 |
| Karma: the pointer leaving a hint (its readings stopped) | 5.1 µs (5.0–5.3) | 8–10 µs | 0 |

Readings: Stop costs Content about 52 µs and shows in the turn of the press; a run under way costs nothing
between its reports (on the real Stage's null host no frame is composed), and a report costs 21 µs. A keystroke
in a rule's editor runs one memo for each of the about 30 rows that exist, 47 µs: per-rule draft signals would
make it constant if rule tables grow.

**On a real Cell** (`crates/interface/src/adapter/life/live_tests.rs`: Content's requests through the adapter to an
engine with its database, edit journal and the Simulation service in the test's own directory; lince-interface's test
binary built from the shared tree in the debug profile — the backend unoptimised — and kept with its tree record;
three runs under the lock with `scripts/measure.sh` `LIVE=…`; quiet, load average 6.0–6.4 falling from 13,
package 77–79 °C). Results in `target/next-life/measure/20261127-234315/`. Median (range).

| What | Time |
| --- | --- |
| The Karma rules' first answer | 1.1 ms (all three) |
| A rule saved: accepted, then shown by the live query | 11.7 ms (11.7–16.0), then 1.1 ms (1.1–2.2) |
| A rule paused; deleted | 7.5 ms (6.3–8.5); 7.6 ms (6.4–8.5) |
| A Time Castle's schedule: first answer (with the forecast asked) | 77.0 ms (14.9–85.3) |
| A completed entry gone from the schedule, from the write | 22.4 ms (19.0–25.5) |
| The practice Simulation (one rule, one input, a minute simulated), to its report | 1,757 ms (1,691–1,819) |
| **Stop of a hundred-year Simulation: answered** | **1.11 ms (1.09–1.17)** |
| **Stop: the engine's work ended** (the runtime's tasks back to their count) | **3.3 ms after Stop (3.2–6.5)** |
| A reading's first value | 3.3 ms (3.3–11.0) |
| A reading following a write | 1,007 ms (1,003–1,007): the once-a-second bound |

Readings: a Stop ends the engine's work within a few milliseconds, because the Simulation service yields
after every step and the run's task is aborted at that yield; the practice run's 1.8 s is the backend copying
the Cell's data and starting a Cell on the copy (a debug build). The once-a-second bound of a reading delays a
change that arrives just after an evaluation by up to a second; waiting for the data first and holding only the
next evaluation would show the first change at once.

## The Time Castle on the Stage's turn and its anchored cards (round 3)

- **LF-29 — A fixed cursor's dial is one node the Stage turns; only its seam is drawn again** (TC4; TC13–TC14
  changed; `05ab` §3 "its own node … rotated by a periodic animation on the Stage"; stage DS-94). With "Cursor
  stays at top" the dial — its ticks and the bands that rest on it — is drawn once, as at the moment it is drawn
  for, and given a turn (`World::spin`): one turn back per aperture about the face's centre, at angle 0 when the
  wall clock read that moment; the Stage writes the node when its rim would have moved half a device pixel. Its
  twelve labels are nodes beside it with the same turn about the same centre and only their place turned
  (`Spin::upright`, added by Shell for this: labels turned back by a turn of their own would have wobbled within
  their own cadence and been drawn as turned text), so they go round and stay upright. The dial is drawn again only
  for what changes it: the schedule, a start or an end passing or coming within the aperture, a major tick passing
  (its label then names the next turn's time), the size and the settings. What passes the hand — running work,
  work that reaches past the aperture, past points, queued work — is the seam's, as with the moving cursor, drawn
  when the rim has moved half a pixel under the hand (`Geometry::seam_every_ms`). So a tick costs the same with
  either cursor: the countdowns, and at a seam's step the seam. The turn is told in the Stage's monotonic time
  (`Clock::mono_at`): an instant before that clock's zero is given whole turns later, and when the wall clock has
  stepped away from the turn by half a seam's step (a correction, a wake from suspend), the seam's next step has
  the dial drawn and its turn told again. A press is taken into the dial's own space, by the angle of now, before
  it is measured against the dial's bands (TC57). A timeline still slides by being drawn again (the Stage's turn
  is a rotation).
- **A band's layer is judged on its entry, at the dial's moment** (round 1's defect, found here). The seam judged
  "wholly ahead" on a band already clipped at the seam's own, later moment, so a running band left the face about
  1.7 s after each drawing of the dial and stayed away until the next. `face::rests` reads the entry's own times
  at the moment the dial is drawn for, so the two layers agree; queued work is never the dial's — it goes with the
  cursor (TC38). The seam therefore draws more than it did (the running bands it used to lose).
- **LF-30 — Floating cards are the Stage's to place; the clock gives each a point of its dial** (TC39–TC46; TC40,
  TC41 changed; stage DS-93). Each band within the next aperture (at most 64) has a card: an item of its own,
  spawned for the clock, as wide and as tall as its two lines, a button named "{title} {time}" whose press
  selects its entry. The clock arranges them `Anchored` in the dial's node — 18 px clear of the face with its
  bands, 30 px from their points, 8 px apart, strings in each band's colour at 45 % — and sends each card's point
  (`World::card_anchors`). It never knows where a card is, runs nothing for the cards at rest, and a second
  passing encodes nothing of a card. A band that rests on the dial is held at its middle; running work at its end
  and work that reaches past the aperture at its start — the end of each that is not clipped, so the point stays
  put while the band shortens or grows; a past point, queued work and a band over the whole dial go with the
  cursor, and only then are the points sent again, at the seam's steps. With the fixed cursor the points are in
  the node the Stage turns, so the cards go round with no message. No physics of the clock's own (TC41: the
  product's eight seconds of settling are the Stage's arithmetic; cards jump until the Stage honours `slide`); a
  string is the Stage's straight edge (TC40: it was curved); a dragged card rests on the side it was dropped on
  (the Stage's, TC42). Cards are never saved and go with the clock, with "Cards: on hover" and with the straight
  face (TC45, TC46). They follow the schedule only while the clock itself is built. Next for speed: a point that
  names its own node (`CardPoint`), so what goes with the cursor rests in a node of its own — with the hand and
  the past points — and a seam's step sends nothing and draws only the running bands.
- **LF-31 — "Cards: on hover" is regions along the bands** (TC44 changed, TC45; reading). Content hears the
  pointer enter and leave a region, never its motion, so each band is covered by 24 px regions every 16 px along
  it, counted from its end; the dial's are in the dial's node (a turned dial carries them), the seam's on the
  face, and they are made again only when a band has come, gone or moved 4 px. The band under the pointer shows
  its card below that region, on the tooltip layer, never taking the pointer (the product: 16 px right of and below
  the pointer); it goes 250 ms after the pointer has left the band, and at once for another band's. A region is
  the topmost thing where it lies, so it takes the press too and selects its band's entry (it is within 12 px of
  it, TC57). Not while another popup is open (a menu, a Karma hint): a card would close it.
- **LF-32 — The peek and the tint** (TC63 changed, TC67). On a straight face a selection shows a panel over the
  middle (18 % from the left, 40 % from the top, 64 % wide, at most 45 % high): "Selected event", "Close" — which
  hides it and keeps the selection, until the next selection — and the entry as a button that selects it again;
  no pages (one entry can be selected). The controls button — the skull, or the three dots where the face has no
  room for it — is drawn in the present marker's colour until the schedule's status row says the future
  simulation is ready, then in the ink.

## Measurements (28 November, round 3)

**Content's time per event** (`examples/measure` on the stage double, the `fast` profile, three runs under the
lock with `scripts/measure.sh`; quiet by `wait-quiet.sh`, load average 1.6, package 83–89 °C, GPU 8–24 % busy;
binary built in the shared tree at `579d9085` with this round's uncommitted Life files and other workstreams'
uncommitted files recorded beside it). Results in `target/next-life/measure/20261128-101944/`. The clock is
round 2's — 420 × 420, 40 entries, one running, nine ahead, eight past points at the hand — now with its 18
cards floating, as a new clock's do. Every block of ticks covers the same two minutes (10:00:20 to 10:02:20),
so the settings are compared on the same work. Median of the three runs' medians (their range); p10 is a tick
with no seam step (5 ticks of 12 at this size), the median is a tick with one.

| Event | Content time | p10: the countdowns alone | p90 | Computations |
| --- | --- | --- | --- | --- |
| **A tick, fixed cursor** (the Stage turns the dial) | **41.7 µs (41.6–41.9)** | 28.2 µs (28.1–28.2) | 47–49 µs | ≤ 13 |
| A tick, moving cursor, in the same state, measured just before | 41.4 µs (36.8–50.7) | 27.8 µs (24.9–29.0) | 44–83 µs | ≤ 13 |
| A tick, moving cursor, at the start (round 2's place in the run) | 33.6 µs (32.9–35.5) | 20.9 µs (20.4–21.5) | 38–46 µs | ≤ 13 |
| A tick, fixed cursor, "Cards: on hover" (no floating cards) | 39.3 µs (35.8–39.9) | 28.8 µs (26.5–29.0) | 68–76 µs | ≤ 13 |
| A tick, moving cursor, "Cards: on hover" | 39.0 µs (34.8–41.3) | 28.6 µs (25.6–29.8) | 66–80 µs | ≤ 13 |
| The schedule's answer whole (40 entries, each moved; 18 cards) | 322.2 µs (313.4–327.4) | — | 408–483 µs | ≤ 100 |
| One entry's time changing (its band and its card's point) | 185.0 µs (178.2–196.0) | — | 195–275 µs | ≤ 27 |
| A press near a band | 2.0 µs (1.9–2.9) | — | 3–5 µs | ≤ 28 |
| Opening the controls | 139.9 µs (127.5–186.3) | — | 151–313 µs | ≤ 28 |
| A hover card shown (the pointer over a band) | 11.7 µs (11.1–13.1) | — | 16–24 µs | ≤ 3 |
| The pointer leaving the band | 0.4 µs (all three) | — | 0.5–0.6 µs | 0 |

In the fixed cursor's two minutes the Stage was told no turn again, and the cards' points were sent 71 times: at
each of the seam's steps, because the eight past points go with the cursor. Karma's lines, whose code did not
change, ran 1.04 to 1.2 times round 2's figures in the same runs (a keystroke 56.9 µs, a progress report
21.5 µs, Stop 56.3 µs), so the machine was a little slower than in round 2's hold.

Readings:
- **The fixed cursor's tick was 77.2 µs in round 2 and is 41.7 µs: the same as the moving cursor's** (41.4 µs in
  the same state). It no longer draws the dial's ticks, bands and labels again about every 1.7 s; the Stage's own
  cost of the turn is a table write (Shell's figures, stage DS-94: 0.13 µs a write, 8.7 µs with 12 cards beside
  the node's points, 41 ns for a look with nothing due).
- **It is not yet the countdowns alone.** A tick with no seam step is the countdowns: 21–28 µs for this clock's
  rows. At this size 7 ticks of 12 are a seam's step, which adds about 13 µs: the seam's strokes drawn again —
  now with the running band round 1 lost, which is why the moving cursor's tick rose from round 2's 24.4 µs to
  33.6 µs at the same place in the run — and, with floating cards, about 2 µs for the points of the cards that
  go with the cursor. LF-30's last sentence and the hand-off name the two changes that would leave only the
  running bands to a step.
- **Cards cost the schedule's changes, not the seconds**: the whole answer with 18 cards is 322 µs (202 µs in
  round 2, without cards), one entry's change 185 µs (153 µs). Nothing is sent or encoded for a card as seconds
  pass unless it goes with the cursor (asserted).
- "Cards: on hover" has the higher p90 (66–80 µs): the regions over the seam's bands are made again when a band
  has moved 4 px, about every eighth step.

The real-Cell tests were not run again under the lock: the adapter changed only in the reading's pacing, whose
figures are in LF-28 (taken beside other builds).

## The port to completion (round 4, 28 November)

By the owner's order of 28 November (`07` §0): the remaining old modules are ported, compiled with `cargo
check --tests` and clippy, and **nothing of this round was run or measured** — tests are written beside the
code and run later.

- **LF-33 — Three generic shapes carry what the panels ask of the Cell** (gap; `05ag`, `05f` §8). Karma's
  remaining panels and the Frequency Castle need some forty different reads and writes. Each is one of three
  shapes of the typed contract, named by a constant in the component's own module and documented there with what it
  sends and reads: a **question** (`runs::Ask { what, form, follow }` → `runs::Answer`, plain JSON: a run, so it
  can be stopped, a newer one drops an older answer, and with `follow` the answer comes again when the Cell's
  data changes — three changes at once, then one a second, LF-28); a **change** (`actions::LifeAction::Do { what,
  form }`, answered by a receipt, on the Record it is sent on); a **live list** (`queries::LifeQuery::Rows {
  what }`: each row's `life_data` is the JSON text of what the list says of it, its name and revision
  included — one field id, 98, for every list; `slug`, `head` and `quantity` are cells only where the row is
  a Record and they are the Record's own, so a list never writes a Record's cell differently from the
  Record's other queries). `crate::form` holds what the panels share: kept form
  texts (`Texts`), the latest question of a kind (`Latest`), a list's rows. The adapter builds the engine's
  typed requests from a form (`crates/interface/src/adapter/life/{karma,frequency,firmware}.rs`), so the compiler
  checks every field the backend is given; an answer's JSON is shaped by the adapter — ids named, numbers
  written as the Cell writes them, dates written out — never the backend's raw answer.
- **LF-34 — What reads the rule language stays in the view-model crate, used by the adapter** (reading of
  `05x`; open question Q3 settled). The suggestion catalogue, the Transfer elements and their names, the rule's
  bindings, the schedule drafts and the Frequency form's whole logic (`lince-presentation-models`, `models`
  feature: engine-free of the old interface, but built on `nucleus`) are called from the adapter as they are;
  the component keeps a draft as opaque JSON beside the texts it edits and passes back what it did not edit (a
  schedule's time-zone rules, a frequency's original definition). Only text that needs no backend type is
  computed in the component: inserting a suggestion at the caret, the countdowns, the lines.
- **LF-35 — A hint names its tokens with one question; only calls are evaluated** (K46, K47, K49; LF-25
  changed). `karma.names` is asked on the rule and follows the data: each token is a Record (its head and
  quantity) or a Frequency (its next beat, written by the adapter in the device's time; the countdown reads the
  shared second, so only that line ticks), read from the Record the rule's saved bindings give it, a
  consequence's from the rule's target. A token alone is no longer evaluated as a reading (its quantity is in
  its name line); a call around a token still is, as a `Reading` run, whose source the adapter rewrites with the
  rule's bindings when the run is on a rule. A consequence's field gets names only: what follows its tokens is
  no reading. The hint also shows when the keyboard comes to a field's cell (X3), and goes with it.
- **LF-36 — Suggestions are a question per text; a shared field is a link kept beside the text** (K36–K44).
  The list opens under the editor as a popup on the menu layer; a press on an entry hands the keyboard back to
  the field. A draft's field remembers the shared field it was linked to and that field's text; it is saved as a
  reference while it still shows that text, an untouched field as the reference the rule already had
  (`karma_links`, field 97), anything else as text (`links_to_save`) — so "typing in a linked field turns it
  into a copy" needs no state of its own, and a restored draft keeps its links. The adapter reads the four lists
  the catalogue needs at most once a second while suggestions are asked (a word's keystrokes share one read).
- **LF-37 — One area below the rules holds the open panels** (K4; LF-21 changed). Scheduled changes, the
  Simulation, a rule's history, commands and Ailuros with the firmware setup are built only while open, each in
  its own place of one scrolling area, so their order holds; the area has no height while none is open. The
  Simulation panel no longer scrolls on its own.
- **LF-38 — History is a button on each rule's row and follows the data** (K68 changed). `karma.history` (20
  applications) is asked while the panel is open; the adapter writes the applications' lines, since their
  quantities are the Cell's decimals.
- **LF-39 — Live lists where the Cell says when they change, and a Refresh where it may not** (K71, K99, K116
  changed). Scheduled changes follow data events. The execution line, commands and devices are computed again
  on every sync event (one computation at a time, an unchanged result sends nothing); "Refresh results" and
  "Refresh access" stay, because a command run's end and a device's reading are not known to be announced
  (Waits on the backend).
- **LF-40 — The firmware setup's steps run in the adapter, one question each** (K117–K131; open question Q5).
  `karma.firmware` carries the step and the form; local work (`lince-ailuros`: ports, probe, project, compile,
  flash, provisioning) runs on the runtime's blocking threads and is cancelled when the question is stopped
  (the task's drop cancels it); what later steps need of earlier ones (the probed chip, the inspected firmware,
  the compiled artifact) travels back and forth as given. "Enroll device and prepare Signal" and "Provision and
  enable" do their Cell parts in the same step. The Wi-Fi password travels only with "Provision and enable",
  is never saved, and its field empties after a confirmed write. The folder is typed, or chosen through a named
  event ("choose-folder" / "folder-chosen") nobody answers yet; "Edit firmware", "Firmware resources" and "Open
  Video Castle" are named events ("open-file", "open-signal-video").
- **LF-41 — A castle another component asks for is opened by the Program** (K132, K133, I61 changed). "open-rule"
  (the Time Castle's, a rule's uid), "open-rule-draft" (a prepared rule as JSON) and "open-karma" (a filter)
  each add a Karma Castle at the view's centre; what it starts with (the rule to open, the prepared rule) is
  handed to the castle when it is declared and never saved.
- **LF-42 — The Frequency Castle's question sits above the list, and a draft closes when it is saved** (F52,
  F48–F49 changed). Rows of a virtual list have one height, so "Delete this frequency? …" shows above the list
  with the frequency's name; a confirmed deletion hides the row at once and brings it back, with the question,
  on a refusal. "Create"/"Save" sends the draft as it is: the adapter builds the definition with the view
  model's `Draft::definition`, whose refusals are the form's (F33–F39), and decides the restart (F45). The row
  appears by the live list; the draft stays open until its receipt accepts it.

## Commit checks under 07 §4's snapshot rule (27 November, evening)

- After Records found that a snapshot and the shared tree built into one target directory share each
  workspace crate's artifact, `target/next-life` was cleared of the workspace crates' units
  (`tools/forget-workspace-artifacts.sh`), every Life commit was checked again on its own tree in one
  snapshot directory with `target/next-life-snap` (`cargo check` of the packages it touches:
  `lince-life` for 92db653f, 12542a47 and 88857051; `lince-interface` with the wrapper for 4373c9ac and
  a79f0bf0), and the crate's 40 tests were run again in the shared tree with fresh artifacts: all pass.
- Round 2: each commit that touches Rust code is checked on its own tree the same way (`cargo check
  -p lince-life -p lince-interface --tests` with the wrapper, in `target/next-life-snap`, which holds
  checks only): 1cd0e620 (the Simulation panel and `life.rs`) is clean; a567a821 (the adapter's runs, the
  hints) and 9fbcb57f (the Protein Area's listener, with `lince-components`) were checked together on
  9fbcb57f's tree — they touch disjoint files — with `--tests --bins`: clean.
