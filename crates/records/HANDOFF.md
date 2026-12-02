# Handoff: `lince-records`

The Record components of the interface core — the full Record view with its extensions, Record creation,
the relation and Protein castles, the description editor, the source view, information, inspection and
the influence report — built on `lince-content` only (`05x`), by `crates/components/PORTING.md`. Part of
package G (the switch): each old module in `crates/interface/src/native/` is rebuilt natively against its
parity list, then retired. What each component can do is its parity list (`PARITY.md`, ten components; the status
tables at its end, one per round); how it does it, and every departure from the design, is in
`DECISIONS.md` (RE-1 onwards).

Workstream `records` (from 27 November); coordinator `main`. Message content is Boards' (RE-3).

## Final sweep (30 November)

- **The card scrolls in its box** (`view.rs`): a Record view of a placement of its own (the Record
  Castle, an opened Record) fills the placement and its card scrolls inside it (up to 1,000 px),
  so Record actions and the Threads are reached; a card a view places (an owner's card) still
  reports its natural height. Test `view::a_placed_card_taller_than_its_box_scrolls_within_it`;
  pictures `new/record-castle/19-card-scrolled`, `20-thread-deletion`.
- **The form stays within the castle** (`create.rs`): as tall as its content up to 1,000 px and
  never past the placement (the item's size, tracked); its fields scroll, the status and Create /
  Cancel in view. Test `create::the_form_stays_within_the_placed_castle_and_its_fields_scroll`;
  picture `new/record-castle/05-layout-panel`.

## Parity, round 2 (29 November: the old looks and behaviour; `.agents/parity-plan.md`)

- **The Record card's presentation** (RV59, RV69; `src/present.rs`): "Change presentation…" and
  "Undo presentation" in "Record actions" (not on a Command), before "Edit Record data…". The old
  panel (its 20 px heading, "Present as", Matching / Missing / Extra, "Extra fields: …", the
  local edits, "Preview", the note, "Cancel" / "Apply presentation") opens inside the card under
  the actions (the old opened it in the edit panel's Customization page: up for review). A
  presentation shows only its fields in its order (captions on a Castle, none on a Sand), then
  the actions; undo goes back 20 steps. The Program saves it with the view
  (`record.presentation`, `Presented::to_text`). What the card shows is the Record's own fields,
  so "Missing from this presentation" is always "None" and the old local fills are not offered;
  other Areas' presentations are not offered as templates; a Sand presentation keeps the Record
  Sand type (the old fell back to the Square's).
- **The Extension Editor**: the old full-width "Search" under "Find schema" (it changes nothing:
  the list narrows as the name is typed, as the old); the status line and the empty-list
  sentence take no room while empty (Content's hit regions follow a collapsing line since
  `3722003d`), so "No saved schemas match…" shows again.
- Tests: `test -p lince-records` passes on lavapipe (29 November, with `present::tests`).
  Photographed by `crates/interface/cases/parity/record-castle.case` (states 12–18: the
  description's modes, the presentation) and `relation-castle.case` (08–09: the colour rules).
- `theme::style_kind` (the Program): only the views of a Record take the Record Sand type; the
  Protein Castle, the Extension Editor and Dropdown Sand, the relation rules and the Source view
  have none (the old `token_style`).

## Round 7 (28 November, code only — **never compiled**: no cargo at all this round)

The Records files of chunk 5e (`DECISIONS.md` RE-69 onwards; `PARITY.md`, "Status after round 7").
This round also owned `crates/components/src/protein.rs` (the Protein Area).

- **The Protein Area's definition is live** (`components::protein::Areas`): a signal per Area; a
  change binds again. `Areas::bind` / `unbind` on any item: a drawn Area becomes a Protein Area in
  place. Its controls are `components::protein::panel::section`, hosted through
  `lince_component_hosts::ProteinControls` in the Area's settings window (`rules::window`, opened by
  "Area settings…" or "Configure color rules") and, by the Program's `RelationRules` closure, on
  the edit panel's Areas tab.
- **A card's actions** (`protein::card_actions`): "Open Record"; on Record cards "Simulate",
  "WGSL effect…", "Extensions…"; date pickers; "Delete this Record".
- **The Program** (`crates/interface/src/records.rs`): `area_section` (the key), `follow_area` (saves
  `area.protein` and `area.presentation` as the definition changes), `declare_drawn_protein`
  (called first in `store::declare_in`'s Area arm), `keep_area_today` (local midnight),
  `save_owner_query` (a drawn Area's filter takes the query its editor ran). `components::protein_def_of`
  reads `area.presentation`.

- **The creation form** (`src/create.rs`, RE-75 to RE-77): the Command form (`Mode::Command`,
  `RecordAction::CreateCommand`, the event `command-chosen` → `records::command_chosen` places the
  files components' Command Castle), "Find another Record" over a castle's Record, and the matches
  narrowed by the draft editor's chips and the assignee and work-log rows (`queries::Narrow`; the
  adapter's `narrowed`, `related`, `labels`). `CastleDef` has a `mode`; `RecordQuery::Find` a
  `narrow`.

**First things to look at when it is compiled** (written against the code read, never checked):
`components/src/protein.rs` (`Areas`, `bind`, `run`), `components/src/protein/panel.rs`, the new
functions of `interface/src/records.rs`. Tests written, never run: `components::protein::tests` (3).
Existing tests that may now differ: a match-only Area shows its controls too; a card is 24 px
taller (its actions' row); a template card's delete is a button of that row.

**Left of these files, and why:** the data source "Organ" (backend: reading another Organ with
its login); spawn placement, destination Areas, grouping's controls and the starting accordion
layout (not asked for by the list's lines); the fields' comparison in "Present as". A drawn Area
made a Protein Area is not listed for calendars (`boards::note_area`).

**The two Boards lines of the chunk** (line breaks in the assertion input; the knowledge tab's
archives, imports, storage, previews and saving) are in `crates/boards` and its adapter:
see `crates/boards/HANDOFF.md`, "Chunk 5e's Records lines", and its DECISIONS B-63, B-64.

**Commits of the round:** ab897c34 (the Protein Area), 6b31a570 (the creation form), 7b504318
(takes back another workstream's `window_properties` lines that 6b31a570 carried: it took
`crates/interface/src/records.rs` whole), 3a8110aa (the Boards lines). **Other workstreams now edit
`crates/interface/src/records.rs`, `src/protein.rs`, `src/view.rs`, `src/body.rs` and
`src/description.rs`:** read `git diff -U0` of every path before committing it whole, or use
`--hunks`. Every chunk 5e line of Records is ticked.

## Round 6 (28 November, code only — nothing of rounds 4 to 6 was run)

Built and wired into lince-interface (`DECISIONS.md` RE-64 to RE-68):

- **Extension columns** (`src/columns.rs`; RX3, RX4, RX70–RX72): "Add extension column…" on a
  Protein Area (the third of `rules::area_controls`) opens a panel of every schema's fields; a
  choice adds a column under every card of the Area — the editor's form narrowed to that field
  (`ext::form` with `ExtState::column`), through `lince_component_hosts::ExtensionColumn`. Bindings
  live in Content's `columns::Columns`; the Program saves them as the Area's setting
  `area.extension-columns` ("extension-columns") and gives them back in `records::area_declared`.
- **A program window's Record** (`src/window.rs`, the kind `records.window-record`; RV73, RV74,
  RV77): the command "Window properties" on a selected program window places a view that
  creates the window's Record and shows it under the read-only header. The header follows
  `window::Windows`, fed from the workspace model's window list.
- **The Fiote Castle** (RV70, RV72): `view::Arrangement::Fiote`, its content the key
  **`lince_component_hosts::FioteCastle`** (`(world, parent, record)`; none installed: "The Fiote's
  conversations are not available here yet."); "open-fiote-castle" places one (the setting
  `record.fiote`).
- **"Simulate"** ("open-simulation" with the Record) and **"Inspect permitted Transfer
  experience"** ("record-trust-subject"; the Program emits the Trust Castle's "trust-open") under
  "Record actions".
- **A link opens in the text itself**: Content's `TextSys::byte_at` / `World::label_byte_at`
  and `markdown`'s press on a block's text; the controls under the text stay for the keyboard.

Tests written, never run: `columns::tests` (2), `window::tests` (1), Content's
`columns::tests` (1) and `text::tests::a_point_finds_the_byte_drawn_there`, one more block of
`crates/interface/src/records.rs`'s second test.

Committed as c88a16a3 (one commit: the Program-side hunks of the parts interleave). How it was
checked: `cargo check --tests` of `lince-content`, `lince-components`, `lince-component-hosts` and
`lince-records` (and its example) on the shared tree; `lince-interface --tests` from a clean
snapshot of HEAD with the commit's files laid over (`scripts/snapshot.sh HEAD --over <DRY dir>`),
which passed, and again from a clean snapshot of c88a16a3 itself after the commit (passes).
At the first check HEAD's own `lince-stage` did not compile that hour (two constants of
`crates/wire/src/screen.rs` uncommitted by another workstream, told to `main`): the working
tree's `screen.rs` was laid over the snapshot for the check only. `crates/interface/src/records.rs`
and `src/view.rs` hold no other workstream's hunks any more (theirs were committed); still look
at `git diff -U0` before committing either whole. Ticked in `.agents/port-chunks.md`:
`record_extensions.rs`, `record_extensions/ui.rs`, `full_record.rs`, `full_record/window.rs`,
`full_record/window/creation.rs`.

**Left, and what each waits on:**
- **`relation_castle.rs`**: the arrows' labels (RE-57) are written (render, 28 November; code
  only): `rules::tints` gives every member link's name (`AreaTints::names`, from the links'
  `kind`), the Protein's arrows effect sends them as `OverlayShape::EdgeLabel`
  (`World::set_overlay`) and the Stage draws each at its arrow's middle
  (`crates/stage/src/stage/overlay.rs`, DR-101). A relation view with no rules restores empty
  ones (`records::area_declared`, `area_rules`), so the run that asks for the links starts for
  it too (`rules::colour`). Shown only with `LINCE_UNVALIDATED_GPU=1` until the overlay has
  passed its lavapipe run. RL23's 180 × 32 box and clipping are dropped: one line at the UI
  label size, centred.
- **`description/assets.rs`**: done, ticked (28 November night; read end to end, never run). The
  Drawing Castle is codex's (`crates/spaces/src/drawing/`), reached through two keys of
  `lince-component-hosts`: an editable description gives its column, its mode row and its Record to
  `DrawingDescription` (`description.rs`), which adds "Draw…" there and registers the
  description as a place a drawing can be inserted ("Choose description…" in the Drawing Castle;
  "Insert native / PNG / WebP" writes `![Drawing](asset:…)` at the caret as one text
  operation); a stored `asset:` picture goes to `DrawingAsset` (`body.rs`, `picture`), which
  shows it and, for a native drawing in a registered description, "Edit drawing…". Without the
  keys a stored picture shows through `World::image_source` as before. **Changed** from the old
  view: the drawing surface is a canvas item of its own, not a panel under the description.
- **`description/shader*`**: a render agent's (`main`, 28 November).
- **The window Record, beyond what is built** (RE-65):
  - the app id: the glue's `Window.app_id` is uncommitted Compositor work; when it is in, the
    glue's window list should carry it and the Program call `window::Windows::set_app`;
  - the same Record for a window in a later run, and a restored view finding its window again:
    both need the window's saved Program placement as its identity (the glue knows it);
  - the command acts on a *selected* window (edit mode); the focused one needs the glue to say
    which window has the keyboard;
  - RV75 (the desktop components' panels under "Record actions") and RV76 (capture exclusion).
- **The Fiote Castle's content and its store entry** (RV70–RV71): `crates/fiote-castle` installs
  `FioteCastle`; the store's entry needs the backend's request for the local Organ's Fiotes.
- **Columns:** a card that is built keeps its schema query after its Area's last column is
  removed, until it is next released (RE-64).

## Waits on the backend

- **Remote collaborators' cursors in a Record's text** (chunk 5b, `record_binding/cursors.rs`).
  **The feed is built** (28 November night; compiled with `cargo check`, never run; ticked):
  - **The one backend method:** `transport::text_replica::TextReplica::cursor_byte(field,
    cursor_base64) -> Option<usize>` — a published Loro cursor's byte in the field's text of
    now (`get_cursor_pos`, then Loro's own
    conversion to bytes). It reads only. A test beside it, written and never run. Nothing
    else of the backend changed.
  - **The adapter** (`crates/interface/src/adapter/mod.rs`, `text.rs`): its event source now
    hears presence events (`SyncEvents::with_presence`; without it the session never listed
    a cursor), `ServerMessage::CollabCursors` is kept per joined document
    (`text::Doc::cursors`), measured against the replica (`text::marks`) and sent as
    `Body::RemoteCursors { record, field, cursors }` for the title and the body
    (`Adapter::remark`), which Content applies with `World::set_remote_cursors`. The list is
    measured again after every change of the replica (a remote change, this side's
    operations, a rejoin) and sent after that change's remote operations, since a Loro cursor
    keeps its character and not its byte; only a list that differs is sent. A document left
    or no longer readable clears its marks (`drop_doc`). The name is `person`, else `organ`,
    else none ("Local editor").
  - **The limits stay in the backend:** `engine::presence` keeps 256 cursors a
    Record and lets one go 20 s after it was last published; Content cuts a longer list. The
    Cell forgets a cursor only when asked, so the adapter asks again 20.25 s after the newest
    list that had any (`CURSOR_RECHECK`, `recheck_cursors`), and again while some remain.
  - **Still waiting** (each needs more of the backend or of Content than this line had):
    **this side's own cursor is not announced** (`ClientMessage::CollabPresence` takes Loro
    cursors; `TextReplica` has no method that makes one from a byte, and Content does not
    tell the adapter its selection), so two interfaces do not see each other — only
    editors that announce (any client that sends `CollabPresence`) are
    shown. **A document is joined
    when this side first edits it** (as before; at most 32 stay joined), so marks appear in
    the texts edited here in this run, not in one that is only shown. For a few milliseconds
    after typing here a mark may stand where it was before the keys the adapter has not
    taken yet; the next list corrects it.
- A Protein Area reading another Organ's data ("Data source: Organ", with its login and
  sessions): the Area's controls say it is not available yet.
- The local Organ's Fiotes (RV71), for the store's "Fiote Castle".
- A connection state for Content ("No Cell connection", PC39, PC48).

## Round 5 (28 November, code only — nothing of rounds 4 and 5 was run)

Built and wired into lince-interface (`DECISIONS.md` RE-53 to RE-63; `PARITY.md`, "Status after round 5"):

- **Relation colour rules at work** (`src/rules.rs`): the editor (`rules::section`) in a window of
  its own (`Kind::Rules`, the kind `records.relation-rules`, opened by an Area's "Configure color
  rules") and behind `lince_component_hosts::RelationRules` for the edit panel's Areas page; the
  colours' run (`RecordsRun::Relation`, the adapter's `ProteinRun { relation: true }`); the colours
  on cards and arrows through Content's `tint::Tints`; the rules saved as the Area's setting
  `area.relation-rules` and given back by `records::area_declared`. The Area's own buttons
  ("Configure Protein", "Configure color rules": `rules::area_controls`) are hosted by
  `components::protein` through `lince_component_hosts::AreaControls`.
- **The body beyond text** (`src/body.rs`, `src/diagram.rs`): links that open, transclusions,
  pictures by their kind of source, Mermaid diagrams, "Transclude…". Content's hooks
  (`markdown::OpenLink`, `markdown::BlockHook`, `Block::links`, `BlockKind::Embed`) are installed
  by `Records::install`, so every rendered body in the program gets them.
- **In the core, for these** (each additive; two lines in `crates/content/HANDOFF.md`): Content's
  `template::InstanceTint` and `World::tint_instance`, `World::set_edges_coloured`, `tint.rs`,
  the Markdown hooks; `components::protein` reads the tints and hosts the Area's controls;
  `crates/component-hosts`: `AreaControls`, `RelationRules`.

Tests written, never run: `rules::tests` (3), `body::tests` (3), `diagram::tests` (2), Content's
`markdown::tests` (2 more).

Committed as 36df4875. How it was checked: `cargo check --tests` of `lince-content`,
`lince-components` and `lince-records` on the shared tree; `lince-interface` from a clean
snapshot of the commit's tree (`scripts/snapshot.sh HEAD --over <dir>`), because the shared tree's
`lince-interface` did not build all afternoon (other workstreams mid-edit). It type-checks there; the
one error left is HEAD's own (`workspace::keep_settings` unused). **`crates/interface/src/records.rs`
holds another workstream's two uncommitted hunks** (the sample Cell: `practice::KEY`,
`cell_source`): never commit that file whole — build it as HEAD plus your edits and commit with
`SRC=<dir> scripts/commit.sh` (as this round did), or use `--hunks`, which now places a kept
hunk correctly.

**Left after round 5:** see round 6 above, which built the extension columns and the window Record.

## State (28 November, round 4: the port to completion — code only, nothing of round 4 was run)

| Component | Prefix | State |
| --- | --- | --- |
| The full Record view | RV | **core built, tested, measured** (`src/view.rs`): one live query, loading / missing / closed / invalid states, the title through its text session, the identity row, filled properties, the toolbar and accordion, title-only per Record, one-line properties that save as they change, the three arrangements, named events, "Delete this Record", the assignee picker (`src/assign.rs`). Parts of other components through the keys of `lince-component-hosts` (RE-19): Boards' assertion editor, date picker (beside Start and Due), threads; Life's work timer and work logs. Round 3: undo and redo in the one-line properties and the assignees (RV56, RE-26), the title-only and accordion choices saved by the Program (RV82, RE-31). Measured in rounds 1 and 3 (`DECISIONS.md` "Measurements"). Not yet: extension columns, the application-window header, the Fiote variant |
| Record extensions | RX | **the Extension Editor's core** (`src/ext.rs`), round 1; round 2: writes carry the schema's revision, presets show their names; round 3: **schema editing** (`src/schema.rs`, RE-33, RE-34: "New schema", "Edit schema", fields, choices, preset assertions, saved whole through `RecordAction::SaveSchema`), **the picker** (`src/pick.rs`, RE-35: "Browse Records", a preset's "Choose …"), the Record opened by a typed reference (RE-36), **the Dropdown Sand** (RE-39: the editor narrowed to one choice field, its own store kind). Not yet: extension columns (RE-18) |
| Record creation and search | RC | **the Record Castle built and tested** (`src/create.rs`, RE-22–RE-25): the form "Find or create a Record", the matches of one windowed query in a popup under Title or Slug (Up, Down, Enter, Escape), assignee and work-log rows, the hosted draft assertion editor, "Create" through `RecordAction::Create` (the Record shown in place), "Cancel"; round 3: the matches kept while their query is issued again, a press on a match with the keyboard handed back (RE-28, RE-29), "100 of N matches shown" (RE-37), "Date / time" through Boards' `DateChoice` (RE-38). Not yet: the Command variant, Area defaults, conditions on assertions and rows |
| The relation Castle | RL | **the store entry** (round 4): "Relation Castle" places a round Area whose Protein asks for every Record's links and shows as a relation view (the Program's `records::relation_area`; arrows and the graph layout are `components::protein`'s). Its colour rules exist as a model with its checks and evaluation (`src/relation.rs`, RE-51; tests written, never run). Not yet: the labels on arrows (the Stage's edges carry none), the rules' editor and the colours shown (next step 2) |
| The Protein Castle | PC | **built** (round 4, `src/protein.rs`, `src/query.rs`, `src/runs.rs`; RE-40–RE-49): the form (source, filters, sorting, aggregate, fields, included data, limit) under the product's control names, the checks before running or saving, Run and Stop through a run, the results as one continuous list, saved Proteins, Save, "Change presentation…", and the editor of another item's query ("edit-query"). Tests written, never run: `query::tests` (8), `protein::tests` (3), `runs::tests` (1), `tests/protein.rs` (4: the mandatory case's steps on the stage double) |
| The description | DE | **core built** (`src/description.rs`), round 1; round 3: the body cut again only around an edit (RE-27). Not yet: links, pictures' sources and limits, Mermaid, stored assets, transclusion, "Draw…", "Transclude…"; the wgsl fence's live preview (`description/shader*`) is a render agent's (`main`, 28 November) |
| The source view, information, inspection, the influence report | SV, IF, IN, IR | **not this crate's any more** (`main`, 28 November): a new agent builds them in `crates/insight`. Their parity lists stay in `PARITY.md` |

**In lince-interface** (round 4: the kind `records.protein-castle` with its store entry and settings — name, slug and query as typed —, the events "edit-query" (one editor per owner), "query-run" (a Protein Area's query saved) and "present-protein" (a Protein Area of the castle's query), the store entry "Relation Castle"; the adapter's Protein run and `SaveProtein`), and from the rounds before, all committed: the components installed and saved (`crates/interface/src/records.rs`, b0602326:
Records saved by uid, RE-20), the Extension Editor, the Dropdown Sand and the Record Castle in the store,
"open-record" / "edit-extensions"; the parts of other components through the lince-component-hosts keys (883e0ffb); the adapter
(`crates/interface/src/adapter/records.rs`, RE-21, 05997438); the `records.record-castle` kind and its store
line (295892e8); per-Record view state saved (3db2c1e4); the schema request (939d14c4); the picker's and
the reference's queries (bf5cc5ed); the `records.dropdown` kind and its store line (b2004741).
A view or an editor placed by one of these events comes back after a restart (the Program's 86e15dc1:
`store::restorable` restores every kind a component crate builds; its test opens a Record's view by
"open-record" on the null Stage and finds it again).

Tests: `tests/view.rs` (24), `tests/assign.rs` (6), `tests/ext.rs` (16: the editor, its schema form, the
picker, the Record opened and the Dropdown Sand), `tests/create.rs` (12: the castle), `tests/null_stage.rs`
(3 on the real Stage's null host: the view, the castle and the editor's schema form take the keyboard;
idle composes nothing), unit tests (11); 72 in all, clippy clean. The adapter's unit tests are in
`crates/interface/src/adapter/records.rs` (9) and the Program side's in `crates/interface/src/records.rs` (2):
`test -p lince-interface --bin lince-interface -- records` (with the rustc wrapper; it builds in the shared
`target/next-backend`, 07 §3). Last run on 28 November, 00:49, on the tree of b2004741: the 16 tests the filter matches pass (the adapter's 9, the Program side's 2, and 5 of other modules whose names hold "records").

## Build, test, measure

- Build and test only through the guard: `crates/records/scripts/cargo.sh test -p lince-records`
  (dev shell, `target/next-records`, two jobs, the shared measuring-lock guard). Check after every edit:
  `crates/records/scripts/cargo.sh check -p lince-records --tests`. Lint:
  `scripts/cargo.sh clippy -p lince-records --all-targets --no-deps`.
- lince-interface (the wiring, the adapter): check with the rustc wrapper
  (`RUSTC_WORKSPACE_WRAPPER=.agents/reports/interface-architecture/tools/lince-rustc-wrapper.sh`, 07 §3).
- **Committing**: `scripts/commit.sh <message file> [--hunks <path>=<regex>]... -- <own paths>` (a
  private index, refused if HEAD moved, 07 §5; from a shared file — `crates/interface/src/adapter/mod.rs`,
  `rows.rs`, `store.rs` — only the hunks whose changed lines match the regex, printed to be read).
  `DRY=1` writes the commit's files into a directory instead.
- **A commit's own tree** is checked from a clean snapshot in its own target directory,
  `target/next-records-snap`, with `cargo check` only (07 §4: never a build or a test there, and never
  the shared tree's directory): `scripts/snapshot.sh <rev> [--over <the DRY directory>] [-p … --tests]`
  refreshes the one snapshot in place (the session's temporary directory by default, `SNAP_DIR`) and
  checks it. Before a commit: `--over`; after it: the commit itself.
- The tests use `lince-stage` as a dev-dependency: when the Stage is mid-edit in the shared tree, test
  targets may not build; the library always does.
- Measure: `scripts/cargo.sh build -p lince-records --profile fast --example measure` (in the
  shared tree's directory, with this crate's work committed; `measure.sh` records the tree), then
  `scripts/measure.sh <out-dir>` (takes the lock with `take-lock.sh`, waits for quiet, three runs with
  ambient conditions, releases with `release-lock.sh`). Figures go in `DECISIONS.md`. The example covers
  the Record view, the castle and the Extension Editor with its schema form; it asserts that the keys
  it types into a long body were taken. Delete `target/next-records/fast` afterwards (disk, 07 §3).

## API

- `Records::install(&mut World)`, then `Records::builder(Kind)` per native item; `Records::settings(w, item)`
  (the `Kind` to save and rebuild with), `Records::close(w, item)`, `Records::forget(w, item)`,
  `Records::views()` (per-Record state: `ViewStore::saved` / `restore`, which the Program saves with
  every item showing the Record, RE-31).
- `Kind::RecordView(view::ViewDef { record, sub, arrangement, delete })`,
  `Kind::Extensions(ext::ExtensionsDef { record, sub, schema, scope })` (`Scope::Editor`, or
  `Scope::Dropdown { field }`; `ExtensionsDef::editor(record, sub, schema)`),
  `Kind::Castle(create::CastleDef { record, sub, find })` (none: the form), plain data.
- Hosted parts: the keys of `lince-component-hosts` (`host` re-exports them and looks them up): Boards'
  `AssertionEditor`, `AssertionDraft`, `DatePicker`, `DateChoice`, `Threads`; Life's `WorkTimer`,
  `WorkLogs`.
- Events (root scope by default, payload `RecordId`): `open-record` (`view::OPEN_RECORD`, also emitted by
  Boards), `edit-extensions` (`view::EDIT_EXTENSIONS`).

## Contracts with the Program (typed, one source of truth)

- Queries: `queries::RecordQuery` (`to_query` / `queries::parse`): `record {id}`, `people matching: {text}`,
  `extensions of record {id}` / `extension schemas` (rows per pair: `name`, `schema` with preset names,
  `schema_values`), `find records: {json}` (field and text pairs: `head`, `body`, `slug`, `quantity`,
  `start_date`, `due_date`, `estimate_min`; every match's key, the window's rows in full),
  `pick records: {text}` / `pick concepts: {text}` (a picker's results), `record reference: {text}` (the
  Record an identity or a slug names). Each variant documents its rows.
- Actions: `actions::RecordAction` (`json` / `parse`, one object under `"records"`): `Assign`, `Create`
  (with `actions::DraftAssertion`s from Boards' draft editor, `DraftAssertion::from_entry`), `SaveSchema`
  (a schema's whole definition; its receipt names a new schema's Record).
- Field writes: `schema_values` (`{"fields", "remove", "revision", "schema_revision"}`); the others are the
  Program's and Life's mappings (`slug`, `quantity`, `start_date`, `due_date`, `estimate_min`), deletion
  (`Request::Delete`).
- Fields: `lince_records::FIELDS` (`assignees`, `schema`, `schema_values`: 63–65 in
  `crates/interface/src/fields.rs`).

## Uncommitted or half-done

Nothing in the tree.

**Known, not this crate's to fix:** a key typed in a long description is slow — 1.55 ms in a 6 KB body,
17 ms in a 58 KB one, almost all of it in Content's multi-line field, which handles and encodes its
whole text on every key (`DECISIONS.md`, round 3's measurements; told to `main` for Content's next
round). The rendered body's own part is about 0.5 ms at 58 KB; look at it again once the field is fixed.

**Changing a shared file or a wide part of this crate:** develop it in a private copy and apply it
whole. Lay the changed files in a directory with the repository's paths and run
`scripts/snapshot.sh HEAD --over <that directory> -p lince-records --tests`; when it compiles,
copy the files into the tree, then test there. The schema form, the picker and the Dropdown Sand were
wired this way; the shared tree never held a half-wired state (07 §3). **A change that spans this
crate and `crates/interface`** (a new field of a `Def`, a new action): apply it while no lince-interface build
of the shared tree is between the two crates — one that compiled this crate before the copy and
lince-interface after it fails once (it happened to this workstream's own test run on 28 November; the
next run is consistent).

**Round end (28 November):** `target/next-records/debug`, `fast` and `target/next-records-snap` are
deleted; `target/next-records/measure/` keeps the results. The first build of the next round is a full
one. The scripts of rounds 2 and 3 in the session's temporary directory are no longer needed:
`scripts/commit.sh` and `scripts/snapshot.sh` replace them.

## Tracking (from 28 November)

The owner counts old files, not ledger lines: `.agents/port-chunks.md` (git-ignored; its nine
rules). This workstream's modules are `protein_castle`, `relation_castle`, `full_record`,
`record_extensions` (chunk 1) and `description` (chunk 2). A file is ticked when what it gives the
user is in the new code, wired into lince-interface and compiling. Ticked so far: `protein_castle.rs`,
`protein_castle/ui.rs`, `record_extensions/feeds.rs`, `record_extensions/persistence.rs`,
`description/markup/retention.rs`; round 5: `relation_castle/styles.rs`, `relation_castle/styles/ui.rs`,
`description.rs`, `description/diagram.rs`, `description/live.rs`, `description/markup.rs`,
`description/pictures.rs`, `description/raster.rs`, `description/transclusion.rs`. `description/shader*` stays unticked and untouched.
`relation_castle*` stays unticked: its store entry is built, its colour rules are a model only.

## Waits on others

- **The backend** (deferred): nothing the Protein Castle needs is missing. A connection state for
  Content ("No Cell connection", "Connection closed · results may be stale": PC39, PC48) does not
  exist; a refused run or save shows the adapter's reason.
- **Elements** (`crates/workspace`): "Configure Protein" on a selected Protein Area (EM28) is
  what emits "edit-query" for an Area; until then only Boards' Assertion Castle emits it, and the
  castle from the store stands alone. The Areas page of the edit panel is where the relation colour
  rules' editor belongs (RL55); it does not exist yet.
- **Boards**: its assertion view's query is its own typed text, not a Protein of its subscription,
  so an editor opened on it starts from a new Protein and its "Run" only emits "query-run"
  (`protein::QueryRun`): Boards must hear it to take the query.
- **Content** (no active agent): link targets and a link callback in `content::markdown`, one Tab
  stop per link, the wiki forms and `![[target]]` (step 6 of `crates/content/HANDOFF.md`): not small,
  so not added here; DE30–DE38 and DE57–DE68 wait for it. Extension columns need a field kind in
  the template card (RX70–RX72). Rule colours on a relation view's cards need a colour per card
  instance in `components::card`, and per-edge colours and labels in `World::set_edges`.
- **The Program's drive file** for the owner's mandatory Protein case can now be written: place a
  Protein Area, emit "edit-query" with its item, then drive the names of `05am` §3
  (`tests/protein.rs` does the same on the stage double).

## Next steps, in order

1. **Run what round 4 wrote** when testing is allowed again: `scripts/cargo.sh test -p
   lince-records`, and `test -p lince-interface --bin lince-interface -- records`.
2. **RL**: the colour rules' model, checks and evaluation are in `src/relation.rs` (RE-51). Left:
   (a) their editor (RL55–RL69; `relation::Rule::card`/`link` and `Condition::new` are what its
   "Add" buttons start from, `relation::valid` its status line) as a hosted part of the edit
   panel's Areas page (a key in `crates/component-hosts`, through `main`; the page does not exist
   yet), the rules saved in the Area's settings (`relation::to_json`) by a named event, as
   "query-run" saves a query; (b) the inputs: a run of the Area's query with
   `include.relation_context` and the families `relation::families` names (`RecordsRun::Protein`
   reports rows as JSON, which is what `relation::evaluate` reads); (c) the colours shown: a
   colour per card instance in `components::card` and per-edge colours in `World::set_edges`
   (Content's and the Stage's).
3. **RX**: extension columns (RX70–RX72, RX3, RX4) once the template card has a field kind for
   them.
4. **RV / `full_record`**: the application-window header (RV73–RV77: the window's metadata is the
   Stage's), the Fiote variant (RV70–RV72), the Command variant of the creation form (RC2, RC3,
   RC11, RC26, RC68–RC71), conditions on assertions and rows (RC27–RC29), Area defaults (RC53).
5. **DE**: links and transclusion once Content has the hook; then pictures' sources and limits,
   stored assets, Mermaid, "Draw…", "Transclude…".
6. **PC, later**: the presentation panel's preview and undo history when the Protein Area has one
   (RE-45); a window demand for very large results if the backend's rows ever come as changes
   (RE-41).
