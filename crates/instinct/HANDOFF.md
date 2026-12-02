# Instinct: hand-off

`lince-instinct` is the handbook reader on the content core, with the handbook import and
the daily habit helper "Daily Cleaning Room". It depends on `lince-content` and `lince-controls`
only. What it does, line by line, is `PARITY.md` (the list I1–I104 is in
`crates/life/PARITY.md`).

## Parity with the old interface (29 November)

The reader was rebuilt to the old looks in parity round 1 (`.agents/parity-plan.md`). Round 2: the import's
controls are the old ones, in the old order under the footer, 12 apart and as wide as the body: "Preview
handbook import", the 14 px message, "Cancel import" / "Close import status", the counts, the Records' list
(no frame, at most 180 high, its parts 10 apart, conflicts in 14 px Ink, "Review text", the text, "Inspect
Record" one under another), then "Import these Records". `instinct.case` photographs the preview (08).

## State (28 November)

- **Written and compiled only** (`cargo check --tests`); nothing has run, by the owner's order.
  The tests beside the code (`book`, `runs`, `import`, `habit`; `interface/src/instinct.rs`,
  `interface/src/adapter/instinct.rs`) have never run.
- **The component** (`src/`): `reader.rs` (the chapter list, a page, moving around, the lesson's start),
  `book.rs` (the book's entries, the filter, links), `import.rs` (the handbook import), `habit.rs`
  (the daily habit helper), `runs.rs` (the typed contract with the adapter).
- **The Program** (`crates/interface/src/instinct.rs`): the kind `instinct.reader`, its store entry, the
  setting `instinct.page`, the book read on the lessons worker (`read_book`), the progress given to
  the readers, the events heard (`instinct-start-lesson`, `instinct-open-record`,
  `instinct-open-reference`, `instinct-open-karma`), and the operation names (`NAMES`,
  `confirmable`).
- **The adapter** (`crates/interface/src/adapter/instinct.rs`): the six runs, listed in
  `runs::RUNNERS`. Field ids 460–499 are Instinct's; none is used (replies are typed, not rows).
- **The lesson engine** (`crates/interface/src/lesson.rs`, five small hunks): the worker reads the
  book, `loaded` and `set_card` give the readers the progress, `performs` and `confirmable` fall
  through to `instinct::performs` and `instinct::confirmable`.

## How to check

```
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-instinct CARGO_BUILD_JOBS=2 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh life check -p lince-instinct --tests
nix develop .#interface -c .agents/reports/interface-architecture/tools/cargo-guarded.sh life check -p lince-interface --bins --tests
```

## For the other components: the operation names

A lesson's step is confirmed when a component reports its operation by name
(`w.report_operation(item, "…")`) while the practice workspace shows. The names are
`instinct::NAMES` in `crates/interface/src/instinct.rs` ("start the stopwatch", "save a rule", "place a
Sand", …). A component that starts reporting one adds its operation to `instinct::confirmable` there;
until then the card says the sample action is not available yet.

## Waits on the backend (or on the adapter)

1. **A second, disposable Cell per lesson** (I63–I71, TU4): the adapter served one Cell when this
   was written. Another workstream is building the sample Cell now (`crates/interface/src/practice.rs`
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

- The source view (`instinct-open-reference`): no source reader yet; a notice.
- Diagrams, WGSL previews and embedded Records in a page: Content's Markdown shows their source.
- The cut-out and Assisted's gating for a step's control (TU13–TU15, TU26–TU28): the Program names
  no target yet; the old `practice/input.rs` table of controls is the reference.
- The Laboratory's tutorial panel (TU38): with the test driver.
- "Recall {title}" on the lesson card (TU8): the card (`lince-workspace`) has no such rows; the
  reader's "Earlier idea" buttons open the same pages.

## The ledger

Ticked in `.agents/port-chunks.md` (not tracked by git): `instinct.rs`, `reader.rs`,
`import_ui.rs`, `habit_ui.rs`, `persistence.rs`. **Not ticked: `practice.rs` and the 13
`practice/*.rs` files.** What they gave the user is a lesson's steps performed and confirmed, component
by component; today 17 of the 97 operations are reported and 14 of them waited for (`PARITY.md` P4, P5). Each file can be ticked
when its operations are reported by their components and, for `practice.rs`, `cleanup.rs` and
`input.rs`, when the sample Cell, its stopping and the cut-out's control table exist.

## The practice files, second round (28 November, night) — written only, never compiled

This round replaces what the sections above say about the practice files, the sample Cell and the
cut-out. No `cargo` was run (the owner's order): everything below waits for the compile pass.

- **Reported and waited for: 74 of the 97 operations** (`lesson::confirmable`, 14;
  `instinct::confirmable`, 60, grouped by old file with where each report is made). Each report is
  one line where the component carries the operation out; the names are `instinct::NAMES`.
  `PARITY.md` P11 lists them by component.
- **The sample Cell** is codex's (`crates/interface/src/practice.rs`): a lesson's elements work on it,
  and a report of an operation that needs it counts only from one of them (`lesson::install`).
  Four operations of the screen's own elements count from any element
  (`instinct::of_the_screen`: a drop's chooser shown and cancelled, a custom Castle saved and
  added).
- **Its stopping** (old `cleanup.rs`, I68): Close asks the sample Cell to stop what it does by
  itself (`practice::quiet`, three hunks of ours in `practice.rs`: the Karma runtime, folder sync,
  recurring rules, active Frequencies; 30 s at most), and the summary says "Stopping sample
  automation…", "Sample automation is stopped." or why it could not be confirmed. The Cell stays
  open for Keep; commands under way, peers and the assistant end when it is closed (Discard).
- **The control table** (old `input.rs`): `instinct::target` names a step's control by role and
  accessible name for 30 operations; `lesson::card` sets it while the step waits, so the card
  finds it, the Stage cuts it out and Assisted gates the rest; the lesson's samples
  (`Card::samples`) are the elements on its sample Cell. Names that are translated come from
  `lince_content::lang::tr` and `edit::Tab::name`; the others are the components' English literals
  and must follow them when those components are translated.
- **Ticked now:** `practice.rs`, `automation.rs`, `cleanup.rs`, `input.rs`,
  `laboratory_practice.rs`, `lessons.rs`, `local.rs`, `tools.rs`, `visual.rs`, `work.rs`.
- **Of the four files below, `disk.rs` and `media_practice.rs` are ticked too; `community.rs`
  and `commitments.rs` are not (28 November, late night; read, never compiled or run).** All 23
  operations are reported and waited for, so nothing is left in the lesson engine. What the two
  unticked files still lack is their **prepared second party**: the old `community.rs` opened a
  second practice Cell beside the sample ("Practice shared Organ": its own engine, identity and
  local services, connected to the sample as a contact, with a shared Record, outgoing mail and
  an announcement prepared), and `commitments.rs` prepared a giver and a receiver with their
  signing keys and a transfer between them. Without them a lesson's sample has nobody to pair
  with, share with, write to, find or agree with, so "pair a contact", "share Records",
  "inspect the mail", "search discovery", "open a discovery request", "check a transfer",
  "agree to a transfer" and "activate a transfer" cannot be confirmed on a sample. The sample
  Cell is opened and seeded in `crates/interface/src/practice.rs` (codex's, `Server::open` by
  subject): the second party belongs there — a second `Sample` for the subjects "contacts",
  "organ-sync", "devices", "mail", "discovery", closed with the first — or in a file that
  `open` calls. Asked of codex in `port-chunks.md` (its line of 28 November names this as
  chunk 4's; the file is its own).
  Codex's components report all 23 names and `instinct::confirmable` waits for them (83 of
  `instinct::NAMES` now, plus `lesson::confirmable`'s 14: all 97), with a control for each in
  `instinct::target`. Where each is reported: the Organ Castle (`crates/sync/src/organ.rs`:
  "pair a contact", "share Records", and after a confirmed answer "inspect the devices",
  "inspect the mail", "search discovery", "prepare an announcement", "open a discovery
  request"; `organ/identity.rs`: "inspect an Organ", "switch the Organ"), `access.rs` ("inspect
  access"), `backup.rs` ("inspect the backup"), `transfer.rs` ("check a transfer", "agree to a
  transfer", "activate a transfer"), `transfer_policy.rs` ("pause a transfer rule"),
  `directory.rs` ("export Records to files", "apply a file edit", "stop a folder sync"), and in
  `crates/media-components` the recorder ("play a recording", "stop a recording") and the Area's
  sounds (`area.rs`: "enable an Area sound", "assign an Area sound", "preview an Area sound";
  each through `practice::Ticket`, which counts only for the Cell that asked).
- **As it stood before that: not ticked, 4 files — their components are codex's and report nothing yet** (the names are in
  `port-chunks.md`, "Messages between agents"): `community.rs` (the Organ Castle, contacts,
  access, devices, mail, discovery, the backup: 11 operations; its calls, messages and file copies
  are reported), `commitments.rs` (transfers: 4), `disk.rs` (folder sync: 3; the handbook import
  and file copies are reported), `media_practice.rs` (recordings and Area sound: 5). Each is
  ticked when its component reports the names and they are added to `instinct::confirmable`.
- **Changed on purpose:** a step is confirmed by the user doing the operation on any element of
  the practice workspace, not by a prepared sample reaching an exact value (zoom 0.8, the text
  "My practice note"). Grouping, "Recenter" and "Bring Sands here" are reported when asked for:
  the Stage says only when it refuses. "enter an Area" and "leave an Area" are the crossing
  itself (an Area's Record changes on entry are not built). "inspect a Sand's credits"
  is the panel's "Licenses and credits" page (a Sand has no credits of its own here).
- **Known to be stale:** `lesson::tests` still expects `OpenEdit` not to be waited for (two
  assertions and the null-Stage test's second step); fix them at the first test run.

## The sample's second party (28 November, 17:00) — written only, never compiled

- **`crates/interface/src/practice_fixture.rs`** is the fixture of the old `community.rs` and
  `commitments.rs`, with the engine as it is: `prepare(sample, directory, subject)` gives a new
  sample Cell its Organ identity and, by subject, a second Cell ("Practice shared Organ", in
  `peer/` inside the sample's directory, both served on loopback, paired, with the shared note,
  the saved mail, the published announcement, the conversation, the blob files), the access
  lesson's Role and user, the transfer lessons' giver, receiver, keys and agreed proposal (and
  Rule), the import lesson's conflicting Record, the folder-sync lesson's note and selection. It
  answers the prepared Records' uids. Both files are ticked; chunk 4 is done.
- **Not called yet:** the sample Cell is opened in codex's `Server::open`
  (`crates/interface/src/practice.rs`); the one line to add there is in `port-chunks.md`, "Messages
  between agents", 28 Nov 17:00:
  `manifest.records.extend(crate::practice_fixture::prepare(&cell, &directory.path, subject).await?);`
  inside `if create`, after the loop of the two sample Records. Until then `prepare` carries an
  `#[allow(dead_code)]`.
- **Its lifetime needs no owner:** the peer and the loopback services stop when the sample's
  database is closed (a task waits for the pool's close event); `peer/` goes with the sample's
  directory. Discard removes the directory while the peer may still be closing (its files are
  only unlinked). A kept sample opened again has no running peer.
- **Changed on purpose:** the peer is opened only for subjects that reach it, and for
  "learn-organ" it is served and paired (another Organ is reached through its endpoint, never
  shown as a second local Cell). What the lesson asks the user to type into the Organ Castle's
  fields is a Record of the sample, "Practice shared Organ: what to enter"
  (slug `practice-values`): the peer's Organ UID, its pairing code, the shared Record, the
  discovery service.
- **Open:** the Organ Castle reads another Organ through a signed session, and the peer gives
  the sample no login, so "switch the Organ" and "share Records" stay locked on a sample until
  `second_party` prepares a user or a granted login with a role and visibility on the peer
  (asked of codex, whose Castle it is). `engine::social::Network` is implemented by hand (the
  method as `async_trait` writes it), so `lince-interface` gains no dependency.

## Next steps, in order

1. The compile pass over this round (`lince-interface`, the components crates and `lince-components`).
2. Run the tests and the reader on a development Cell when the owner allows runs: the virtual list
   of the import preview and the page's key scrolling are the parts most worth a look.
3. When codex's components report their names (Organ, transfers, folder sync, recordings, Area sound),
   add the operations to `instinct::confirmable` and tick the four files left.
4. "Next" performing a step on prepared samples (I72–I103's preparation): today Next waits for the
   user to do it.
