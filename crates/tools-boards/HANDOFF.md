# Handoff: `lince-tools-boards`

The boards of the new interface core: notifications, the assertion view and editor, the calendar and
its date picker, threads with message content, communication, and the ontology, built on
`lince-content` (and the shared controls of `lince-controls`) only (`05x`). What each tool can do is its
parity list (`PARITY.md`; status tables at its end, rounds 1 and 3); how it does it, and every departure
from the design, is in `DECISIONS.md` (B-01 onwards, needs sent to `main`, measurements).

## State (27 November, end of round 3)

| Tool | Module | State |
| --- | --- | --- |
| Notifications | `src/notifications.rs` | built, tested (incl. the real Stage), measured; tutorial operations (B-46) |
| Assertion view ("Assertion Castle") | `src/assertions/view.rs` | built, tested, measured |
| Assertion editor | `src/assertions/{editor,syntax}.rs` | saved mode, draft mode (`draft`), undo and redo, `hosted` for the Record card and the full Record view (B-43–B-45); tested, measured (saved mode) |
| Calendar | `src/calendar.rs` | built, tested, measured; "open a dated Record" operation |
| Date picker | `src/date_picker.rs` | built, tested (B-52); its hosts reach it through the Program |
| Threads | `src/threads/` | built without media (B-33–B-42): tabs, messages as Markdown, mentions, private conversations, drafts, the message tools, content parts, plans, tool transcripts; tested; measured (round 3: a keystroke 32 µs, a streamed reply's update 131 µs, a send 318 µs) |
| Communication | `src/communication.rs` | the call bar and the call window without media (B-51); tested |
| Ontology | `src/ontology/` | six tabs; publishing and packages, wording, meanings, feature meanings, reduced knowledge sources (B-47–B-50); tested |
| Calls (M) with media | — | blocked: media surfaces and audio are not on the core (queued by `main` as a core item) |

Nothing of this crate is uncommitted after the commit that adds this file.

## Round 3 in short (27 November)

- **Message content is the boards'** (`main`, B-33): parts, attachments, composer drafts.
- **Threads** (B-34–B-42): mentions as a search query whose taken links follow edits and go as byte ranges
  (the adapter writes `[text](record:uid)` with `threads::mentions::encode`); private conversations; per-thread
  drafts in `Boards` (`Boards::drafts()`: `saved()` when `revision` moves, `restore(w, saved)` at start);
  Enter sends, Shift+Enter breaks the line; the tools panel; Markdown bodies keyed by block, so a streamed reply
  rebuilds its last block; step status and question answers as writes of the message's `parts`; attachments
  through the interface's picker and fetch; tool transcripts as a query of 256 entries.
- **The assertion editor** (B-43–B-45): draft mode, undo/redo, `hosted`.
- **Tutorial operations** (B-46): named strings each tool checks and reports.
- **The ontology** (B-47–B-50): inspections as queries (`BoardQuery::Inspect`), fifteen new actions.
- **Communication** (B-51) and **the date picker** (B-52).
- **Content, under `main`'s one-off** (`504a05a1`): the test protocol's name index forgets a row whose slot
  was used again in the same turn (`crates/content/src/access.rs`, regression test in its suite).

## Build, test, measure

- Build and test only through the guard: `crates/tools-boards/scripts/cargo.sh test -p lince-tools-boards`
  (dev shell, `target/next-boards`, two jobs, the shared measuring-lock guard). Lint:
  `scripts/cargo.sh clippy -p lince-tools-boards --all-targets --no-deps`.
- The tests use `lince-stage` and `lince-wire` as dev-dependencies: when the Stage is mid-edit in the shared
  tree, test targets do not build; the library always does.
- Tests: `tests/{notifications,assertions,calendar,threads,ontology,communication,date_picker}.rs` on the stage
  double (`tests/common/mod.rs`: setup, the field catalogue — it names this round's eight new fields —,
  snapshot, patch and receipt helpers); `tests/null_stage.rs` on the real Stage. 74 tests.
- Measure: `scripts/cargo.sh build -p lince-tools-boards --profile fast --example measure`, then
  `scripts/measure.sh` (takes the lock with `tools/take-lock.sh`, waits for quiet, three runs with ambient
  conditions, releases with `tools/release-lock.sh`; `MEASURE_QUIET_MAX`, `MEASURE_LABEL`). Results in
  `target/next-boards/measure/<time>/`; figures in `DECISIONS.md`.
- **Disk:** the round's lince-next check filled `target/next-boards` to 13 GB; it was deleted. Delete it again
  after any check of lince-next.

## API

- `Boards::install(&mut World)`, then `Boards::builder(Kind)` per native item. `Kind`: `NotificationBell`,
  `NotificationPanel`, `NotificationToasts` (`NoticesDef`), `AssertionView` (`ViewDef`), `AssertionEditor`
  (`EditorDef`), `Calendar` (`CalendarDef`), `Threads` (`ThreadsDef`), `Ontology` (`OntologyDef`),
  `CallWindow` (`CallDef`: one element, pinned top-right, 500 px wide).
- The Program also calls `Boards::set_today`, `Boards::set_areas`, saves `Boards::calendar(..).saved`,
  `Boards::assertion_view(..)` and `Boards::drafts().saved()`, and restores the drafts.
- **Hosts through the Program** (B-45, B-52): the Record card (`lince-components`) and the full Record view and
  creation forms (`lince-tools-records`) never depend on this crate; each defines the hook it calls and the
  Program installs it with `World::set_ext`:
  - saved assertions: a newtype around `Rc<dyn Fn(&mut World, NodeIdx, RecordId, bool /*editable*/)>`
    wrapping `assertions::editor::hosted(w, parent, record, editable, boards.outbox())`;
  - draft assertions: a newtype around `Rc<dyn Fn(&mut World, NodeIdx) -> Handle>` where the Program builds the
    host's `Handle` from `assertions::editor::draft(w, parent)`: `take_json(w)` (each entry
    `{"concept","pinned","target","address","amount","unit"}`), `set_disabled(w, bool)`, `clear(w)`,
    `entries(w)` (tracked);
  - date fields: a newtype around `Rc<dyn Fn(&mut World, NodeIdx, RecordId, bool /*due*/)>` wrapping
    `date_picker::date_button`.
- The Program's field catalogue must name `lince_tools_boards::FIELDS` and, once committed there, this round's
  `privacy`, `parts`, `plan`, `tool`, `transcript`, `mentions`, `delivery`, `delivery_error` (`main` passed the
  lines; `transcript` and `mentions` are uid lists in `adapter/rows.rs`'s `ID_LISTS`). Add them to `FIELDS`
  when the Program has them.

## Contracts with the Program (typed, one source of truth)

- Queries: `queries::BoardQuery` (`to_query` writes a subscription's text; `queries::parse` reads it back):
  notices, a Record's assertions, completions, a calendar range, threads, messages, mentions, Linguas,
  concepts, all assertions, terms, definitions, history, publications, inspections (`Inspect`: publication,
  package, export, translations, meaning, terminology, feature, feature preview, knowledge item), head search,
  knowledge sources and search, calls, call membership. Each variant documents its row fields.
- Actions: `outbox::Action` (`json` / `Action::parse`), thirty variants (threads and messages with mentions and
  parts, assertions, the ontology's changes, the group invitation). Receipts come from `World::receipt`.
- Field writes the adapter must map: the ontology's (`name`, `linguas`, `parents`, a term's `name`, `language`,
  `preferred`, `personal`, B-29); a message's `parts` (B-37: the content extension); membership rows'
  `personal` (admission) and `visibility` ("removed") (B-51); a date written to a timestamp keeps its local time
  (B-52). Deletions are `Request::Delete`.
- Fetch sources: `message-attachment:{record}:{index}` (the engine's `ReadMessageAttachment`, B-39).
- Events (root scope): `open-record` (`RecordId`), `edit-query` (`ItemId`), `Date selected` (`Arc<str>`),
  `open-information`, `notifications-opened`, `edit-mode-opened`, `open-call` (`communication::CallRequest`).
- Tutorial operations (B-46): the strings in `notifications::OP_*`, `calendar::OP_OPEN_DATED`,
  `threads::OP_SEND`, `assertions::editor::OP_ASSERT`, `ontology::OP_*`.

## The adapter (`crates/next/src/adapter/boards.rs`)

`main` let Boards edit it while the Backend boundary waits. **Nothing of round 3 is answered there yet**: the
Program was factoring the computed-subscription machinery into `adapter/computed.rs` (boards.rs keeps the
queries and answers, as a plug-in) and asked Boards to hold the file until that commit. Every new query falls
back to "not answered yet" (the boards show it: a closed search says "Record search is disconnected.") and every
new action to a refusal; nothing breaks. Next, in boards.rs: the mention search, `PostMessage` (with
`mentions::encode`), message rows' new fields, `parts` writes, the attachment fetch, the ontology's
inspections and actions, calls and membership, the timestamp rule.

## Made by Content under main's one-off (26 November, round 8; Boards paused)

- **The notifications panel keeps `Tab` within itself** (N9): `World::keep_tab(item, open)` (C-115) from the
  effect that follows `panel_open`; one line in `src/notifications.rs`.

## Next steps, in order

1. The adapter in `adapter/boards.rs` after the Program's refactor (above), with the eight fields joining `FIELDS`.
2. The streamed reply's cost (DECISIONS, round 3 measurements): update a growing block's text in place instead
   of rebuilding its row, toward `05aa`'s 20–50 µs.
3. The ontology's knowledge archives and imports, previews and saving (B-49); the pasted-package inspections'
   tests.
4. With the media core: calls (M21–M45), attachment audio and video, dictation; with clipboard images in
   Content: "Paste image"; with the Fiote's catalogue as a query: an agent's commands.
5. Waiting on others: the assertion view's parse and sort (assertion rows and ordering from the backend, B-15);
   the Program's wiring of the boards (`main` queued it for the Program).
