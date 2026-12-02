# Instinct: parity

What the component does is the list **I1–I104** in `crates/life/PARITY.md` ("I. Instinct"), taken
from the old module (`crates/interface/src/native/instinct*`). This file says, line by line, what
is **built**, **changed** on purpose (the reasons are that list's table of changed lines) or
**dropped**, and where. Nothing has been run: the code compiles, and its tests wait for the run
the owner allows.

## The reader (I1–I30) — `src/reader.rs`, `src/book.rs`, `crates/interface/src/instinct.rs`

| # | State |
| --- | --- |
| I1 | built: the store entry "Instinct", "Read Lince's guide and tutorials.", 720 × 520, Castles (`store::KINDS`). Dropped: the miniature (the store draws none for any component) and the `instinct` build feature (the reader says when there is no handbook, I7) |
| I2 | built |
| I3 | built; changed with I14: a one-line field of at most 256 characters, named "Search Instinct" |
| I4 | built: the list 28 % wide, named "Instinct Records"; the page named by its title; 16 px apart |
| I5 | built: "‹", "{n} / {N}", "›", disabled at the ends; the import controls under them |
| I6, I7 | built. New: "Reading the handbook…" until the Program's worker has read it |
| I8 | changed: the Program reads the handbook on the lessons worker (`instinct::read_book`) and gives the readers the book; `LINCE_CONTENT` must be set (P-51) |
| I9, I10 | built: `engine::instinct::records()` and the practice declaration's pages, as before; then "Reference" in the records' order |
| I11, I12 | built. The open entry is brought into view when the mark moves and after the list is first laid out |
| I13 | built |
| I14 | changed: Enter runs "Find" |
| I15 | built; changed: the progress is shown from the first frame and follows the lesson engine; "Free" and "Assisted" emit `instinct-start-lesson`, the Program starts the lesson |
| I16 | built with Content's Markdown blocks. Dropped until the text renderer has them: diagrams, WGSL previews and embedded Records inside a page (shown as their source text) |
| I17 | built |
| I18 | changed: Content's Markdown keeps no link destinations, so each link of the text is a control under it ("→ {words}"). An entry opens here; a Record with a uid opens its full view (`instinct-open-record`). Not available yet, said in a notice: a Record named by its slug, and the source view (`instinct-open-reference`) |
| I19 | built: the Program marks the page whose Record is `engine::karma_habits::GUIDE` |
| I20, I21, I22 | built |
| I23 | changed: the page takes Tab focus; the arrows show the next or previous part of the page, Page Up and Page Down six parts, Home and End its ends (the offset is the Stage's, so a key asks for a part to be shown, not for 28 px). The wheel is the scroll container's. The list's entries are in the Tab order |
| I24 | changed: only what changed is built again |
| I25 | built: the open entry saved as the setting "instinct.page"; the rest is the scene's |
| I26 | built: a name of 0 or over 256 bytes, or with control characters, opens the first entry. Dropped: the restore report's "Instincts: {n} skipped" (the new scene has no such report; a bad setting is ignored) |
| I27 | dropped: no reader is seeded on the first run (the new Program seeds only default elements, and a reader is not one) |
| I28 | built as far as the scene goes: kind "instinct.reader", setting "instinct.page". The canvas host's offer and custom Castles are the Program's |
| I29 | dropped: the credits panel is the Program's (`licences.rs`); the reader no longer links mermaid or resvg |
| I30 | dropped: the Laboratory does not suspend workspaces on the new core |

## The handbook import (I31–I43) — `src/import.rs`, `crates/interface/src/adapter/instinct.rs`

| # | State |
| --- | --- |
| I31, I32 | built as a run (`InstinctRun::PreviewImport`): "Waiting for the Cell…", "Cancel import". Dropped: "The Cell is disconnected." (the adapter owns the connection; a refusal is the run's error) |
| I33, I35 | the backend's, unchanged (`Action::PreviewInstinct`, as the local owner session) |
| I34 | built; changed: the Records are a virtual list |
| I36, I37 | built (`InstinctRun::Import`): exactly the previewed fingerprint; "Inspect Record" on every Record after the import |
| I38 | built; changed: "Cancel import" stops a preview at once. An import that was sent runs on a task of its own and is never cut half-way; closing its status says so in a notice |
| I39 | dropped: no time-out guess; a run can be stopped at any time |
| I40 | changed: the plain reason (`import::plain`) |
| I41 | built: the status is view state, kept while the reader is not built |
| I42 | changed: a polite live status |
| I43 | dropped until the sample Cell (see "Practice") |

## The daily habit helper (I44–I62) — `src/habit.rs`, `crates/interface/src/adapter/instinct.rs`

| # | State |
| --- | --- |
| I44–I48 | built |
| I49 | built: the zone's form is checked before sending. Dropped: the connection and Laboratory refusals (as I32) |
| I50, I52, I55, I56 | the backend's, unchanged (`PreviewKarmaHabit`, `ImportKarmaHabit`) |
| I51, I53, I54, I57 | built |
| I58 | changed: the quantity is a followed run (`InstinctRun::HabitTask`), under way only while the helper is shown |
| I59 | changed: "☑" at once, back with the reason if refused (`InstinctRun::CompleteHabit`, the backend's `SetQuantityExact`) |
| I60 | changed: no lock; a newer preview drops an older answer |
| I61 | built: `instinct-open-karma`; the Program adds a Karma Castle with the Rule's slug as its filter |
| I62 | dropped until the sample Cell |

## Practice (I63–I104, TU1–TU40) — `crates/interface/src/lesson.rs`, `crates/interface/src/instinct.rs`

The old `instinct/practice.rs` and `practice/*.rs` reached into every component to prepare samples,
perform a step and watch for its result, every frame. On the new core a component reports what the user
did by name (`World::report_operation`) and the lesson engine confirms the step from the report
(P-81). So each old file becomes rows of one table: `instinct::NAMES` and `lesson::performs`, every
one of the 97 operations with the name that confirms it.

| # | State |
| --- | --- |
| P1 | built before this port (P-50, P-81): the runner, the card, Free and Assisted, Next, Skip, Retry, Close, Keep, Discard, the practice workspace, the progress file (old `practice.rs`, TU1–TU12, TU16–TU25, TU29–TU37) |
| P2 | built: lessons start from the reader's "Free" and "Assisted" (TU1), and the reader shows the progress |
| P3 | built: every operation has a name (`instinct::NAMES`, 88; `lesson::performs`, 15 names for the other 9). A step whose operation something reports today waits for the user to do it; any other says "This sample action is not on the new core yet." and Skip records it Unavailable |
| P4 | reported today: the 9 of P-81; Edit mode opened (the Program); the reader's habit preview, import preview with and without conflicts, and its cancelling. The reader also reports the habit imported and completed and the handbook imported, but no lesson waits for a write to personal Records |
| P5 | not reported yet, by old file — each component reports its name when it is ported, and adds its operation to `instinct::confirmable`: `practice.rs`, `lessons.rs` (Sands, Castles, Areas, Protein, appearance, Record views: 26); `work.rs` (move a task, the stopwatch, an operation: 4); `automation.rs` (a Frequency, a rule saved and paused, a Command saved and run: 5); `tools.rs`, `local.rs` (the simulation, a Fiote, files, documents, the terminal, the file chooser: 10); `community.rs` (Organs, contacts, access, devices, mail, discovery, calls, backup: 12); `commitments.rs` (transfers: 4); `disk.rs` (folder sync and file copies: 5); `media_practice.rs` (recordings and Area sound: 5); `visual.rs`, `laboratory_practice.rs` (shaders, 3D, custom Castles, inspection, the Laboratory: 9) |
| P6 | dropped until the Program can run a second Cell (I63–I71, TU4, TU5, I43, I62): the sample Cells, their files and peers, "Next" performing a step on prepared samples (I72–I103's preparation), Keep's "retained.json" and its reopening. Without them a lesson never changes personal Records by itself |
| P7 | dropped until the operation-to-control table (old `input.rs`; TU13–TU15, TU26–TU28): the cut-out over a step's control and Assisted's gating. The card and the Stage have both; the Program names no target yet |
| P8 | dropped with the old runtime (old `cleanup.rs`, I68): the 30 s wait for sample automation to stop. There is no sample automation to stop |
| P9 | dropped until the test driver is ported (old `laboratory_practice.rs`, TU38): the Laboratory's tutorial panel |
| P10 | dropped: checking every frame and the 250 ms polls (I88, I98 changed) |

### Second round (28 November, night): P4–P8 as they stand now — written only, never compiled

| # | State |
| --- | --- |
| P11 | built, replacing P4 and P5: 74 of the 97 operations are reported where their component carries them out and waited for. By component — the Program: Edit mode, a Sand or an Area placed (`store::add_at`), a workspace made and the view turned to 3D or flat (`workspace`), a Sand's own look set or reset (`theme`), a custom Castle saved or added (`castles`), an Area entered or left (`areas::install`). `lince-workspace`: Group and Ungroup (the edit panel, the item bar), "Recenter" and "Bring Sands here" (the corner controls), an Area's force, size multiplier, switching off and Record filter (`Areas::edit`), an Area's settings shown, the Shortcuts, Information and Licenses pages. `components`: a Protein Area made, its cards' properties and its arrangement changed, a Kanban card moved to another column, a terminal shown, tasks completed and undone. `lince-records`: a Record read with its Facts, a Protein's results shown, a Protein presented as an Area. `lince-boards`: the notices, a dated Record, a message sent, assertions, the vocabulary, a Record's assertion view, a thread's call bar. `lince-life`: the stopwatch, a Frequency saved, a rule saved, paused and simulated, a command saved and run. `lince-instinct`: the habit previewed, imported and completed, the handbook import previewed, cancelled and made. `lince-files`: an Operation confirmed by the Cell, a document's page turned, a drop's chooser shown and cancelled. `lince-ide`: a file opened and saved, the language tools shown. `lince-sands`: text typed into a text Sand. `lince-insight`: an element inspected, the Laboratory opened. Codex's: a Fiote inspected, a shader example added, a simulation stepped and stopped, a file copy sent and accepted |
| P12 | not reported yet (23, all in codex's components): the Organ Castle, contacts, access, sharing, devices, mail, discovery and the backup (11); transfers (4); folder sync's export, edit and stop (3); recordings and Area sound (5). Their steps say the sample action is not on the new core yet |
| P13 | built, replacing P6's first half: a lesson's elements work on its sample Cell (codex's `interface/src/practice.rs`), so steps that change Records are waited for; a report that needs the sample Cell counts only from one of its elements. Still dropped: "Next" performing a step on prepared samples — Next waits for the user to do it |
| P14 | built, replacing P7 (old `input.rs`): `instinct::target` names the control of 30 operations by role and accessible name; the card finds it, the Stage cuts it out, Assisted gates the rest, and the lesson's samples stay usable. An operation done on the canvas, or whose control is named after a Record, has no target: its step shows the Program's line and nothing is gated |
| P15 | built, replacing P8 (old `cleanup.rs`, I68): Close asks the sample Cell to stop its Karma runtime, folder sync, recurring rules and active Frequencies (30 s at most); the summary says how that stands. Changed: the Cell stays open for Keep, so commands under way, peers and the assistant end when it is closed, not at Close |
| P16 | changed (old `laboratory_practice.rs`): "inspect the Laboratory" is the Information page's "Laboratory" button pressed; the Laboratory itself is the test driver's (`driver::laboratory`) |
