# Handoff: `lince-tools-boards`

The boards of the new interface core: notifications, the assertion view and editor, the calendar,
threads and the ontology, built on `lince-content` only (`05x`). What each tool can do is its parity list
(`PARITY.md`, 526 lines; status table at its end); how it does it, and every departure from the design, is
in `DECISIONS.md` (B-01 onwards, needs sent to `main`, measurements).

## Round 3 (27 November, running): what changed so far

- **Threads without media are built** (`src/threads/`, DECISIONS B-33–B-42): mentions (a search query, links
  that follow edits, sent as byte ranges the adapter writes as `[text](record:uid)`), private conversations,
  per-thread drafts, Enter sends and Shift+Enter breaks the line, the message tools (references, step list,
  question authoring, attached items, files through the interface's picker, commands, literal text), and a
  message's display: Markdown bodies keyed by block, Record links, the agent plan, content parts (text,
  references, step lists, questions through `lince_controls::question`, attachment cards with picture or text
  preview and saving), tool calls with their transcripts. Tests: `tests/threads.rs` (12).
- **Message content is the boards'** (`main`, B-33): Records does not build it.
- **Drafts for the Program to save:** `Boards::drafts()` → `Drafts::saved()` (plain `SavedDraft`s by thread)
  when `Drafts::revision` moves; `Drafts::restore(w, saved)` at start returns the refusals for notices.
- **New fields** (in the tests' catalogue; `main` passes the lines to the Program, then they join `FIELDS`):
  `privacy`, `parts`, `plan`, `tool`, `transcript` and `mentions` (Record ids), `delivery`, `delivery_error`.
- **New contract items:** `BoardQuery::Mentions { text }` (rows `slug`, `head`), `Action::PostMessage`
  (mentions, parts as `MessagePart` JSON, literal), writes of a message's `parts`, the fetch source
  `message-attachment:{record}:{index}`. The adapter does not answer them yet (next: `adapter/boards.rs`).
- Dependencies added: `lince-controls` (popups, the question form), `serde_json` (content parts).
- **The assertion editor's draft mode, undo and hosts** (B-43–B-45): `assertions::editor::{draft, Draft,
  hosted}`; Ctrl+Z / Ctrl+Shift+Z on a chip. **The hosts' extension** (the Program installs it with
  `World::set_ext`; the host's crate defines the newtype it calls, so neither components nor tools-records
  depends on this crate):
  - saved mode, the Record card and the full Record view: a newtype around
    `Rc<dyn Fn(&mut World, NodeIdx /*parent*/, RecordId, bool /*editable*/)>`, installed as
    `move |w, parent, record, editable| lince_tools_boards::assertions::editor::hosted(w, parent, record,
    editable, boards.outbox())`;
  - draft mode, "Find or create a Record" and an Area's creation defaults: a newtype around
    `Rc<dyn Fn(&mut World, NodeIdx) -> Handle>` where the Program builds the host's `Handle` from
    `editor::draft(w, parent)`: `take_json(w) -> Result<Vec<String>, Arc<str>>` (each entry
    `{"concept","pinned","target","address","amount","unit"}`), `set_disabled(w, bool)`, `clear(w)`, and
    `entries(w)` (tracked) to narrow a search.
- **Tutorial operations** (B-46): the named strings each tool reports, for the Program's lesson engine.
- **The ontology's remaining forms** (B-47–B-50, `src/ontology/{more,knowledge}.rs`): publishing and packages,
  terminology contexts and wording, a distinct meaning, a meaning's uses, the display language, feature
  meanings, and a reduced Knowledge sources tab (six tabs). New contract items: `BoardQuery::{Publications,
  Inspect(..), HeadSearch, KnowledgeSources, KnowledgeSearch}` and fifteen `Action`s (see `outbox.rs`); the
  adapter answers none yet.
- **Communication without media** (B-51, `src/communication.rs`): the call bar on each thread page and
  `Kind::CallWindow(CallDef)`, one element the Program declares pinned top-right (500 px wide); queries
  `Calls { thread }` and `CallMembership { thread }`, action `InviteGroup`, membership writes of `personal`
  (admission) and `visibility` ("removed"). The media parts wait for the media core.
- **The date picker** (B-52, `src/date_picker.rs`): `date_button(w, parent, record, DateEnd)`, a popup of the
  shared controls; hosts reach it through the Program like the assertion editor (a newtype around
  `Rc<dyn Fn(&mut World, NodeIdx, RecordId, bool /*due*/)>` installed with `set_ext`). The adapter must keep a
  timestamp's local time when a date is written to it.

## Made by Content under main's one-off (26 November, round 8; Boards paused)

- **The notifications panel keeps `Tab` within itself** (N9): since stage DS-58 (round 5), `Tab`
  past an element's last control reports `tab_out` and the Stage moves the keyboard to the next
  element, unless the element is modal — so `Tab` left the open panel, and
  `notifications::the_panel_takes_the_keyboard_and_escape_gives_it_back_to_the_bell` failed. The
  panel now calls `World::keep_tab(item, open)` (Content's C-115: `Tab` wraps inside an item
  without making it modal) from the effect that follows `panel_open`. One line in
  `src/notifications.rs`; the test passes unchanged.

## State (24 November)

| Tool | Module | State |
| --- | --- | --- |
| Notifications | `src/notifications.rs` | built, tested (incl. the real Stage), measured |
| Assertion view ("Assertion Castle") | `src/assertions/view.rs` | built, tested, measured |
| Assertion editor | `src/assertions/{editor,syntax}.rs` | saved mode built, tested, measured; draft mode, undo, hosting in cards and forms not built |
| Calendar | `src/calendar.rs` | built, tested, measured (per-Record day map); the date picker of date fields not built |
| Threads | `src/threads.rs` | core built and tested (tabs, messages, send, edit, delete, Stop, older pages); mentions, tools panel, private conversations, drafts, transcripts, Fiote parts not built; not measured |
| Ontology | `src/ontology.rs` | five tabs built and tested; publishing, translation packages, terminology contexts, feature meanings, knowledge sources not built |
| Calls (M) | — | not built (needs media surfaces and audio) |

Nothing is uncommitted after the commit that adds this file.

## Build, test, measure

- Build and test only through the guard: `crates/tools-boards/scripts/cargo.sh test -p lince-tools-boards`
  (dev shell, `target/next-boards`, one job, the shared measuring-lock guard). Lint:
  `scripts/cargo.sh clippy -p lince-tools-boards --all-targets --no-deps` (`--no-deps`: other workstreams'
  uncommitted lints must not block yours).
- The tests use `lince-stage` as a dev-dependency: when the Stage is mid-edit in the shared tree, test targets
  do not build; the library always does.
- Tests: `tests/{notifications,assertions,calendar,threads,ontology}.rs` on the stage double
  (`tests/common/mod.rs`: setup, the field catalogue, snapshot and patch helpers); `tests/null_stage.rs` on the
  real Stage (a bell click, a notice arriving, an idle scene composing nothing).
- Measure: `scripts/cargo.sh build -p lince-tools-boards --profile fast --example measure`, then
  `scripts/measure.sh` (takes the lock, waits for quiet with `tools/wait-quiet.sh`, three runs with ambient
  conditions; `MEASURE_QUIET_MAX` and `MEASURE_LABEL` to measure under load, labelled). Results in
  `target/next-boards/measure/<time>/`; figures recorded in `DECISIONS.md`.

## API

- `Boards::install(&mut World)`, then `Boards::builder(Kind)` per native item. `Kind`: `NotificationBell`,
  `NotificationPanel`, `NotificationToasts` (`NoticesDef`), `AssertionView` (`ViewDef`), `AssertionEditor`
  (`EditorDef`), `Calendar` (`CalendarDef`), `Threads` (`ThreadsDef`), `Ontology` (`OntologyDef`). Each `Def` is
  plain data with its subscription ids.
- The Program also calls `Boards::set_today` (the local date, at start and local midnight) and
  `Boards::set_areas` (the Protein Areas a calendar can link). View state to save: `Boards::calendar(..).saved`,
  `Boards::assertion_view(..)`.
- The Program's field catalogue must name `lince_tools_boards::FIELDS` (fields beyond the Record fields).

## Contracts with the Program (typed, one source of truth)

- Queries: `queries::BoardQuery` (`to_query` writes a subscription's text; `queries::parse` reads it back):
  notices, a Record's assertions, completions, a calendar range, a Record's threads, a thread's messages, Linguas,
  concepts, all assertions, a concept's terms and definitions, a Record's history. Each variant documents its row
  fields.
- Actions: `outbox::Action` (`json` writes a `Request::Action`'s action, `Action::parse` reads it): assert,
  retract, number, create thread, create message, stop, create Lingua, create concept, set identity, add term,
  revise definition. Receipts come from `World::receipt`.
- Field writes the adapter must map (ontology, B-29): `name` (rename a Lingua or concept), `linguas`, `parents`,
  a term's `name`, `language`, `preferred`, `personal`. Deletions are `Request::Delete` of the row's Record id
  (notices, Linguas, concepts, terms, messages, threads).
- Events (root scope): `open-record` (payload `RecordId`), `edit-query` (`ItemId`), `Date selected`
  (`Arc<str>`, "YYYY-MM-DD"), `open-information`, `notifications-opened`, `edit-mode-opened`.

## Next steps (`main`'s round 2, in order, behind the core's speed priority)

1. Threads without media: @mentions on `World::field_value` (as the editor's completion), private
   conversations and drafts, the tools panel, transcripts; plain bodies until Content's text tools; measure.
2. The assertion editor's draft mode and undo; hosting it in cards and forms.
3. The tutorial operations for these tools (`World::report_operation`).
4. The ontology's remaining tabs and forms (B-31).
Waiting on others: calls (media surfaces and audio), the calendar's date picker (where shared controls live),
the assertion view's parse and sort (assertion rows and ordering from the backend).
