# Instinct: hand-off

`lince-tools-instinct` is the handbook reader on the content core, with the handbook import and
the daily habit helper "Daily Cleaning Room". It depends on `lince-content` and `lince-controls`
only. What it does, line by line, is `PARITY.md` (the list I1–I104 is in
`crates/tools-life/PARITY.md`).

## State (28 November)

- **Written and compiled only** (`cargo check --tests`); nothing has run, by the owner's order.
  The tests beside the code (`book`, `runs`, `import`, `habit`; `next/src/instinct.rs`,
  `next/src/adapter/instinct.rs`) have never run.
- **The tool** (`src/`): `reader.rs` (the chapter list, a page, moving around, the lesson's start),
  `book.rs` (the book's entries, the filter, links), `import.rs` (the handbook import), `habit.rs`
  (the daily habit helper), `runs.rs` (the typed contract with the adapter).
- **The Program** (`crates/next/src/instinct.rs`): the kind `instinct.reader`, its store entry, the
  setting `instinct.page`, the book read on the lessons worker (`read_book`), the progress given to
  the readers, the events heard (`instinct-start-lesson`, `instinct-open-record`,
  `instinct-open-reference`, `instinct-open-karma`), and the operation names (`NAMES`,
  `confirmable`).
- **The adapter** (`crates/next/src/adapter/instinct.rs`): the six runs, listed in
  `runs::RUNNERS`. Field ids 460–499 are Instinct's; none is used (replies are typed, not rows).
- **The lesson engine** (`crates/next/src/lesson.rs`, five small hunks): the worker reads the
  book, `loaded` and `set_card` give the readers the progress, `performs` and `confirmable` fall
  through to `instinct::performs` and `instinct::confirmable`.

## How to check

```
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-instinct CARGO_BUILD_JOBS=2 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh life check -p lince-tools-instinct --tests
nix develop .#interface -c .agents/reports/interface-architecture/tools/cargo-guarded.sh life check -p lince-next --bins --tests
```

## For the other tools: the operation names

A lesson's step is confirmed when a tool reports its operation by name
(`w.report_operation(item, "…")`) while the practice workspace shows. The names are
`instinct::NAMES` in `crates/next/src/instinct.rs` ("start the stopwatch", "save a rule", "place a
Sand", …). A tool that starts reporting one adds its operation to `instinct::confirmable` there;
until then the card says the sample action is not on the new core yet.

## Waits on the backend (or on the adapter)

1. **A second, disposable Cell per lesson** (I63–I71, TU4): the adapter served one Cell when this
   was written. Another workstream is building the sample Cell now (`crates/next/src/practice.rs`
   and `practice/`, with its own hunks in `lesson.rs`, uncommitted on 28 November); nothing here
   uses it yet. Until a reader inside a lesson is pointed at the sample Cell, it works on the
   user's own Cell (I43, I62), which is why no lesson waits for the reader's writes
   (`instinct::confirmable`). Once it is, add `ImportHabit`, `CompleteHabit` and
   `ImportPreparedRecords` there.
2. **A Record opened by its slug** (I18): `open-record` and the Record view take a uid. A link to a
   Record named by its slug says it is not available yet.
3. **Progress of an import** ("{n} of {N} Records checked"): the engine's `PreviewInstinct` and
   `ImportInstinct` report none; the status says "Waiting for the Cell…".

## Not built, and why

- The source view (`instinct-open-reference`): no source reader on the new core yet; a notice.
- Diagrams, WGSL previews and embedded Records in a page: Content's Markdown shows their source.
- The cut-out and Assisted's gating for a step's control (TU13–TU15, TU26–TU28): the Program names
  no target yet; the old `practice/input.rs` table of controls is the reference.
- The Laboratory's tutorial panel (TU38): with the test driver.
- "Recall {title}" on the lesson card (TU8): the card (`tools-workspace`) has no such rows; the
  reader's "Earlier idea" buttons open the same pages.

## The ledger

Ticked in `.agents/port-chunks.md` (not tracked by git): `instinct.rs`, `reader.rs`,
`import_ui.rs`, `habit_ui.rs`, `persistence.rs`. **Not ticked: `practice.rs` and the 13
`practice/*.rs` files.** What they gave the user is a lesson's steps performed and confirmed, tool
by tool; today 17 of the 97 operations are reported and 14 of them waited for (`PARITY.md` P4, P5). Each file can be ticked
when its operations are reported by their tools and, for `practice.rs`, `cleanup.rs` and
`input.rs`, when the sample Cell, its stopping and the cut-out's control table exist.

## Next steps, in order

1. Run the tests and the reader on a development Cell when the owner allows runs: the virtual list
   of the import preview and the page's key scrolling are the parts most worth a look.
2. As each tool lands, report its names and extend `instinct::confirmable`.
3. Sample Cells in the adapter, then "Next" performing on samples.
4. The operation-to-control table for the cut-out.
