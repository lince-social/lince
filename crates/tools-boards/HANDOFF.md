# Handoff: `lince-tools-boards`

The boards of the interface core: notifications, the assertion view and editor, the calendar and
its date picker, threads with message content, communication, and the ontology, built on
`lince-content` (and the shared controls of `lince-controls`) only (`05x`). What each tool can do is its
parity list (`PARITY.md`; status tables at its end, rounds 1, 3 and 4); how it does it, and every departure
from the design, is in `DECISIONS.md` (B-01 onwards, needs sent to `main`, measurements).

## Final sweep (30 November): the Knowledge sources tab as the old editor

`src/ontology/knowledge.rs`: the form's rows in the old order (`ontology/ui.rs` at `51684cbe`, tab
5), the package the old one-line editor, the old labels ("Import Wikidata JSON selection",
"Replace selected offline archive", …), and the old three dropdown choosers, shared with the other
tabs' as the old slots were: "Local Concept for an explicit source meaning mapping"
(`st.concept`, with "External meaning identifier" and "Map as a predicate" / "Map as a unit": a new
`KnowledgeChange::MapMeaning`, the engine's `knowledge::Command::MapMeaning`), "Organ for kept
references and saved knowledge" (`st.organ`: `KeepReference`, `Import` and `PreviewSave` take it,
else this Cell's Organ) and "Saved knowledge or reference Record" (`st.history`: `KnowledgeRead`'s
Saved / Export / Review name it by id; the adapter names it by uid, `KnowledgeRead::record`). The
lists and answers sit under the form, as the old list under its editor. Test:
`tests/ontology.rs::the_knowledge_tab_is_the_old_form_with_its_choosers`; pictures
`new/ontology/08-knowledge-sources`, `09-knowledge-choosers` (no old picture of the tab).

"Open local knowledge file" (1 December), as the old `KnowledgeLoadFile`: the interface's picker
(one file, read only; `World::pick_file`, the Stage mints the grant), the granted file fetched whole
through its token (`file:<token>`, at most the package's 4 MiB; no path is named), the package field
showing "Loaded <name> (N bytes)" and the status "Knowledge file ready to inspect or import"; the
package buttons send the file's text while the field still shows that line (the old
`knowledge_package`), "Clear my temporary content" forgets it. One pick at a time; a closed picker
changes nothing; a file that is not UTF-8 says the old reason. Differences: the line names the
file, not its path (a grant says nothing of where the file is); the picker has no "Knowledge
archives" filter (json, jsonl, xml): the Stage's picker filters nothing. Test:
`tests/ontology.rs::open_local_knowledge_file_reads_the_picked_file_into_the_package`.

## State (28 November, end of round 4)

| Tool | Module | State |
| --- | --- | --- |
| Notifications | `src/notifications.rs` | built, tested (incl. the real Stage), measured; tutorial operations (B-46) |
| Assertion view ("Assertion Castle") | `src/assertions/view.rs` | built, tested, measured |
| Assertion editor | `src/assertions/{editor,syntax}.rs` | saved mode, draft mode (`draft`), undo and redo, `hosted` for the Record card and the full Record view (B-43–B-45); tested, measured (saved mode) |
| Calendar | `src/calendar.rs` | built, tested, measured; "open a dated Record" operation |
| Date picker | `src/date_picker.rs` | built, tested (B-52); its hosts reach it through the Program |
| Threads | `src/threads/` | built without media (B-33–B-42): tabs, messages as Markdown, mentions, private conversations, drafts, the message tools, content parts, plans, tool transcripts; a streamed reply's growing block updated in place (B-62); tested; measured (round 4: a streamed reply's update 31.0 µs, a keystroke 19.9 µs, a send 189.2 µs) |
| Communication | `src/communication.rs` | the call bar and the call window without media (B-51); tested |
| Ontology | `src/ontology/` | six tabs; publishing and packages, wording, meanings, feature meanings, reduced knowledge sources (B-47–B-50); tested |
| Calls (M) with media | — | blocked: media surfaces and audio are not on the core (queued by `main` as a core item) |
| The adapter's answers | `crates/interface/src/adapter/boards.rs`, `adapter/boards/` | round 4: every query, action, write, deletion and fetch of the boards answered in lince-interface (below) |
| A day for its host | `src/date_picker.rs` (`date_choice`) | round 4 (B-61): Records' creation form's date, through `lince_tool_hosts::DateChoice` |

## Parity round 2 (29 November): the old looks and behaviour

- **The ontology's choosers are the old dropdowns**, thirty a page ("Previous choices", "a–b of N", "Next
  choices" past thirty): Vocabulary, Concept, Organ (create or adopt into; this Cell's Organ chosen at first),
  Parent concept, Subject Record, Predicate concept, Object Record ("No object — tag" first), Source Vocabulary,
  Stable Concept, Record. Records and Organs come from one new query, `BoardQuery::RecordCatalog` ("record
  catalog", the ontology's sixth subscription; the seventh is unused): every Record by title with `head`,
  `slug`, `kind`, `permanent` (this Cell's Organ). `CreateLingua`, `Adopt` and `AdoptPackage` carry the chosen
  Organ (`None`: this Cell's; adapter `organ_or_local`). Each tab's rows in the old order; the lists lost the
  rebuild's filter; "Inspect content history" asks for the versions; the package fields are the old captioned
  editors (the knowledge package keeps 120 px of multi-line text, scrolling in its own border).
- **The calendar**: a row that is not there (the error line, the footer without an Area) takes no gap (a
  following row keeps its 4 px as top padding, `below`). **The assertion editor**: its suggestions and notice
  exist only while they show something.
- **Captures**: `.agents/parity/new/{notifications,ontology,calendar}` match the old; the old notifications were
  taken with the old harness (`tmp/parity/boards/scripts/old-notifications.sh`). Threads, the call window and
  the date picker have no old capture (a thread is out of reach in a Record Castle: see the plan's review).
- **Threads**: the deletion question is the old full-screen modal: `kit::dialog` declares an element covering
  the output (`World::fill`, modal, the old 50 % scrim, a 400 px card), on the first output's workspace
  (`kit::follow_shown`, installed by `Boards::install`).
- **Notifications**: the panel element covers the output and lays its card out 12 px below the top, 16 px from
  the right, `PanelWidth` wide, ending 8 px above the bell's button (`PANEL_BOTTOM`; the Program's test ties
  `BELL_BOTTOM` to the bell's pin); only the card takes input, so the card follows the output's height.

## Round 4 in short (27–28 November)

- **The adapter answers the boards** (B-53–B-60, `crates/interface/src/adapter/boards*`, 1a836e61): every query,
  action, field write, deletion and fetch of round 3, on the Program's `computed.rs`; 30 adapter tests, among
  them end-to-end flows through the adapter's loop and a Cell; deleting a notice works in lince-interface now.
- **The streamed reply** (B-62, 94d1b520): Content's `recut`, `md_block_update` and `md_block_owned`; 31.0 µs
  per update (was 130.8).
- **The panel's 1.5×** of round 3 was the test protocol's screen-reader text runs (Content's C-130 fixed the
  protocol); measured beside 24 November's build, the same cost for the same work.
- **A day for its host** (B-61): Records' creation form's date through `lince_tool_hosts::DateChoice`.
- **End to end, measured** (debug build, under the lock): DECISIONS, session 6.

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
- **Disk:** the round's lince-interface check filled `target/next-boards` to 13 GB; it was deleted. Delete it again
  after any check of lince-interface.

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
- The Program's field catalogue must name `lince_tools_boards::FIELDS`, this round's `privacy`, `parts`,
  `plan`, `tool`, `transcript`, `mentions`, `delivery`, `delivery_error` included (the Program's 55–62,
  `795163f9`; `transcript` and `mentions` are uid lists in `adapter/rows.rs`'s `ID_LISTS`).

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

## The adapter (`crates/interface/src/adapter/boards.rs` and `adapter/boards/`)

`main` let Boards edit it while the Backend boundary waits. **Round 4 answers every query, action, field
write, deletion and fetch of round 3** (B-53–B-60), on the Program's `computed.rs` plug-in:

| File | Contents |
| --- | --- |
| `boards.rs` | the plug-in (`Board`: a `BoardQuery` with the uid of the Record it names), the dispatch methods mod.rs calls (`boards_subscribe`, `boards_action`, `boards_write`, `boards_delete`, `boards_fetch`; `writes`, `deletes`, `attachment` say which), notices, assertions, completions, the calendar, Linguas and concepts |
| `boards/threads.rs` | a Record's threads (`privacy`), a thread's messages (`parts`, `plan`, `tool`, `transcript`, `mentions`, `delivery`, `delivery_error`, private authors), the mention search, a posted message's body and parts, a `parts` write, an attachment's bytes, the date rule |
| `boards/calls.rs` | a thread's calls (live participants asked of the coordinator, finished calls) and membership (Persons and admission, group members, contacts), membership row uids |
| `boards/ontology.rs` | every active assertion, terms, definitions, history, publications, head search, knowledge sources, search and items, the nine inspections, the list writes, the deletions of notices, Linguas, concepts and terms |
| `boards/live_tests.rs` | the computations and the engine's actions against a Cell in a temporary directory |
| `boards/flow_tests.rs` | the adapter's own loop end to end: a message sent arriving with its mention linked and its attachment fetched, a calendar entry moving when its date is written (and a timestamp keeping its time), a notice deleted |

**mod.rs** (not Boards' file) holds one line per arm, applied by `main` (round 4): Subscribe, Mutate (after
Records' branch), Delete, Action and Fetch call the methods above; its old `board_action` and
`board_subscribe` are gone. `rows.rs` keeps repeats in a message's `mentions` (main's one-off).

Tests: `crates/tools-boards/scripts/cargo.sh` cannot run them (they are lince-interface's); use the wrapper:
`RUSTC_WORKSPACE_WRAPPER=…/lince-rustc-wrapper.sh CARGO_INCREMENTAL=0 crates/tools-boards/scripts/cargo.sh test -p lince-interface --bin lince-interface -- adapter::boards`
(target `target/next-boards`; a commit's check from a clean snapshot goes to `target/next-boards-snap`
only, 07 §4).

Known limits: live call presence follows general changes only (no backend signal, B-56); a thread's
messages and the ontology's lists are computed again on every fact batch while shown (a finer rule, as
`effects.rs` has, is a next step).

## Made by Content under main's one-off (26 November, round 8; Boards paused)

- **The notifications panel keeps `Tab` within itself** (N9): `World::keep_tab(item, open)` (C-115) from the
  effect that follows `panel_open`; one line in `src/notifications.rs`.

## Next steps, in order

1. (Done in round 4: the streamed reply, 31.0 µs per update, B-62; the panel's open and delete, a test
   protocol artifact fixed by Content's C-130, measured within 10 % of 24 November's. Figures in DECISIONS,
   session 5.) If long replies matter: Content's next step is a layout that resumes at the last line (its
   C-128 notes: a 1,000-character paragraph costs about 61–67 µs per update in place on the double).
2. (Done.)
3. End to end, measured (round 4, debug build): a send to its row 53.8 ms p50, a date write to the calendar's
   patch 27.0 ms p50 (DECISIONS, session 6). Measure the release build of the backend
   (`adapter::boards::flow_tests::measure_a_send_and_a_date_move_end_to_end`, ignored, under the lock; the
   test binary needs the dev shell's libraries: `nix develop .#interface -c <binary> … --ignored`).
4. The adapter's finer rules: a thread's messages and the ontology's lists recompute on every fact batch
   while shown; a rule on the result's members (as `effects.rs`) would skip unrelated batches.
5. The ontology's knowledge archives and imports, previews and saving (B-49); the pasted-package
   inspections' tests.
6. With the media core: calls (M21–M45), attachment audio and video, dictation; with clipboard images in
   Content: "Paste image"; with the Fiote's catalogue as a query: an agent's commands; with a presence
   signal from the call coordinator: live participants as they change (B-56).
7. Waiting on others: the assertion view's parse and sort (assertion rows and ordering from the backend,
   B-15).

## Chunk 5e's media lines in the threads (28 November evening; written only, never compiled or run)

- **"Paste image" (T49)** is in the message tools (`src/threads/tools.rs`, `paste_image`): the button asks the
  Stage for the clipboard as `image/png` (`World::paste_as`), checks the PNG's header ("Clipboard
  unavailable.", "Clipboard image has no pixels.", "The clipboard image exceeds 16 million pixels."; a
  clipboard that offers no PNG reads "Clipboard unavailable.") and attaches it as "pasted-image.png" through
  the same limits as a chosen file. Ctrl+V of a picture in the composer field (`World::on_paste`) is not
  wired.
- **A WAV attachment's playing (T72) and dictation into the draft (T55)** are codex's, through
  `lince_tool_hosts::MediaPreview` and `lince_tool_hosts::Dictation` (the hooks in `threads/message.rs` and
  `threads/tools.rs`, the providers in `crates/interface/src/media.rs` over the one audio service of
  `crates/interface/src/media/devices.rs`): nothing of them was built twice here. **T72 is whole now (read end
  to end, 28 November night, never run):** "Preview / play" calls `MediaPreview` with
  `message-attachment:{record}:{index}`; `lince_tools_media::video::Panel::attachment` asks for a
  `Request::Video`; `crates/interface/src/adapter/media.rs` turns the source into the message's uid and part
  (`boards::attachment`) and `adapter/media/video.rs` reads the bytes with `threads::attachment_bytes`
  (the engine's `ReadMessageAttachment`) and plays them on the one audio service; "Close preview / stop"
  ends the preview's scope, which stops the run. Changed from the old view: no two-minute limit (the
  limit is 64 MiB of bytes), and MP3, Ogg, FLAC, MP4, WebM and GIF play too. "Save attachment" closes a
  playing preview first, since the player listens to the same item's file grants.

## Chunk 5e's Records lines (28 November; written by the Records agent, never compiled or run)

- **Line breaks in the assertion input (E6, B-63)**: `assertions/editor.rs`, the input is multi-line;
  Enter adds, Shift+Enter breaks the line.
- **The knowledge tab (O66, O68, O71; B-64)**: `ontology/knowledge.rs` (`KnowledgeChange`, `KnowledgeRead`,
  `archives`, `saved`, the storage list), `outbox::Action::Knowledge`, `queries::Inspect::Knowledge`; the
  adapter's `A::Knowledge` arm (`adapter/boards.rs`) and `knowledge_read`, `item_rows` and the storage rows of
  `knowledge_sources` (`adapter/boards/ontology.rs`). The answers' shapes were read from the previous interface's
  use of them (`cached_items`, `cache_bytes`, `preview.estimated_bytes`, `preview.missing`, `preview.can_save`,
  `review.saved_revision`, `review.source_revision`, `package`): check them against the backend when this is
  first run. Next step 5 above is done but for "Open local knowledge file" and meaning mapping.
