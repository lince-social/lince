# Handoff: `lince-tools-records`

The Record tools of the new interface core — the full Record view with its extensions, Record creation,
the relation and Protein castles, the description editor, the source view, information, inspection and
the influence report — built on `lince-content` only (`05x`), by `crates/components/PORTING.md`. Part of
package G (the switch): each old module in `crates/interface/src/native/` is rebuilt natively against its
parity list, then retired. What each tool can do is its parity list (`PARITY.md`, ten tools; the status
tables at its end, one per round); how it does it, and every departure from the design, is in
`DECISIONS.md` (RE-1 onwards).

Workstream `records` (from 27 November); coordinator `main`. Message content is Boards' (RE-3).

## State (28 November, the end of round 3)

| Tool | Prefix | State |
| --- | --- | --- |
| The full Record view | RV | **core built, tested, measured** (`src/view.rs`): one live query, loading / missing / closed / invalid states, the title through its text session, the identity row, filled properties, the toolbar and accordion, title-only per Record, one-line properties that save as they change, the three arrangements, named events, "Delete this Record", the assignee picker (`src/assign.rs`). Parts of other tools through the keys of `lince-tool-hosts` (RE-19): Boards' assertion editor, date picker (beside Start and Due), threads; Life's work timer and work logs. Round 3: undo and redo in the one-line properties and the assignees (RV56, RE-26), the title-only and accordion choices saved by the Program (RV82, RE-31). Measured in rounds 1 and 3 (`DECISIONS.md` "Measurements"). Not yet: extension columns, the application-window header, the Fiote variant |
| Record extensions | RX | **the Extension Editor's core** (`src/ext.rs`), round 1; round 2: writes carry the schema's revision, presets show their names; round 3: **schema editing** (`src/schema.rs`, RE-33, RE-34: "New schema", "Edit schema", fields, choices, preset assertions, saved whole through `RecordAction::SaveSchema`), **the picker** (`src/pick.rs`, RE-35: "Browse Records", a preset's "Choose …"), the Record opened by a typed reference (RE-36), **the Dropdown Sand** (RE-39: the editor narrowed to one choice field, its own store kind). Not yet: extension columns (RE-18) |
| Record creation and search | RC | **the Record Castle built and tested** (`src/create.rs`, RE-22–RE-25): the form "Find or create a Record", the matches of one windowed query in a popup under Title or Slug (Up, Down, Enter, Escape), assignee and work-log rows, the hosted draft assertion editor, "Create" through `RecordAction::Create` (the Record shown in place), "Cancel"; round 3: the matches kept while their query is issued again, a press on a match with the keyboard handed back (RE-28, RE-29), "100 of N matches shown" (RE-37), "Date / time" through Boards' `DateChoice` (RE-38). Not yet: the Command variant, Area defaults, conditions on assertions and rows |
| The relation Castle | RL | parity list (arrows and graph layout already in `components::protein`) |
| The Protein Castle | PC | parity list |
| The description | DE | **core built** (`src/description.rs`), round 1; round 3: the body cut again only around an edit (RE-27). Not yet: links, pictures' sources and limits, Mermaid, stored assets, transclusion, "Draw…", "Transclude…" |
| The source view | SV | parity list |
| Information, inspection, the influence report | IF, IN, IR | parity lists; edit-panel parts hosted by Elements' panel through keys of `lince-tool-hosts`: Information's hook is approved (next step 6), the other two are not designed |

**In lince-next**, all committed: the tools installed and saved (`crates/next/src/records.rs`, b0602326:
Records saved by uid, RE-20), the Extension Editor, the Dropdown Sand and the Record Castle in the store,
"open-record" / "edit-extensions"; the parts of other tools through the tool-hosts keys (883e0ffb); the adapter
(`crates/next/src/adapter/records.rs`, RE-21, 05997438); the `records.record-castle` kind and its store
line (295892e8); per-Record view state saved (3db2c1e4); the schema request (939d14c4); the picker's and
the reference's queries (bf5cc5ed); the `records.dropdown` kind and its store line (b2004741).
A view or an editor placed by one of these events comes back after a restart (the Program's 86e15dc1:
`store::restorable` restores every kind a tool crate builds; its test opens a Record's view by
"open-record" on the null Stage and finds it again).

Tests: `tests/view.rs` (24), `tests/assign.rs` (6), `tests/ext.rs` (16: the editor, its schema form, the
picker, the Record opened and the Dropdown Sand), `tests/create.rs` (12: the castle), `tests/null_stage.rs`
(3 on the real Stage's null host: the view, the castle and the editor's schema form take the keyboard;
idle composes nothing), unit tests (11); 72 in all, clippy clean. The adapter's unit tests are in
`crates/next/src/adapter/records.rs` (9) and the Program side's in `crates/next/src/records.rs` (2):
`test -p lince-next --bin lince-next -- records` (with the rustc wrapper; it builds in the shared
`target/next-backend`, 07 §3). Last run on 28 November, 00:49, on the tree of b2004741: the 16 tests the filter matches pass (the adapter's 9, the Program side's 2, and 5 of other modules whose names hold "records").

## Build, test, measure

- Build and test only through the guard: `crates/tools-records/scripts/cargo.sh test -p lince-tools-records`
  (dev shell, `target/next-records`, two jobs, the shared measuring-lock guard). Check after every edit:
  `crates/tools-records/scripts/cargo.sh check -p lince-tools-records --tests`. Lint:
  `scripts/cargo.sh clippy -p lince-tools-records --all-targets --no-deps`.
- lince-next (the wiring, the adapter): check with the rustc wrapper
  (`RUSTC_WORKSPACE_WRAPPER=.agents/reports/interface-architecture/tools/lince-rustc-wrapper.sh`, 07 §3).
- **Committing**: `scripts/commit.sh <message file> [--hunks <path>=<regex>]... -- <own paths>` (a
  private index, refused if HEAD moved, 07 §5; from a shared file — `crates/next/src/adapter/mod.rs`,
  `rows.rs`, `store.rs` — only the hunks whose changed lines match the regex, printed to be read).
  `DRY=1` writes the commit's files into a directory instead.
- **A commit's own tree** is checked from a clean snapshot in its own target directory,
  `target/next-records-snap`, with `cargo check` only (07 §4: never a build or a test there, and never
  the shared tree's directory): `scripts/snapshot.sh <rev> [--over <the DRY directory>] [-p … --tests]`
  refreshes the one snapshot in place (the session's temporary directory by default, `SNAP_DIR`) and
  checks it. Before a commit: `--over`; after it: the commit itself.
- The tests use `lince-stage` as a dev-dependency: when the Stage is mid-edit in the shared tree, test
  targets may not build; the library always does.
- Measure: `scripts/cargo.sh build -p lince-tools-records --profile fast --example measure` (in the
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
- Hosted parts: the keys of `lince-tool-hosts` (`host` re-exports them and looks them up): Boards'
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
- Fields: `lince_tools_records::FIELDS` (`assignees`, `schema`, `schema_values`: 63–65 in
  `crates/next/src/fields.rs`).

## Uncommitted or half-done

Nothing in the tree.

**Known, not this crate's to fix:** a key typed in a long description is slow — 1.55 ms in a 6 KB body,
17 ms in a 58 KB one, almost all of it in Content's multi-line field, which handles and encodes its
whole text on every key (`DECISIONS.md`, round 3's measurements; told to `main` for Content's next
round). The rendered body's own part is about 0.5 ms at 58 KB; look at it again once the field is fixed.

**Changing a shared file or a wide part of this crate:** develop it in a private copy and apply it
whole. Lay the changed files in a directory with the repository's paths and run
`scripts/snapshot.sh HEAD --over <that directory> -p lince-tools-records --tests`; when it compiles,
copy the files into the tree, then test there. The schema form, the picker and the Dropdown Sand were
wired this way; the shared tree never held a half-wired state (07 §3). **A change that spans this
crate and `crates/next`** (a new field of a `Def`, a new action): apply it while no lince-next build
of the shared tree is between the two crates — one that compiled this crate before the copy and
lince-next after it fails once (it happened to this workstream's own test run on 28 November; the
next run is consistent).

**Round end (28 November):** `target/next-records/debug`, `fast` and `target/next-records-snap` are
deleted; `target/next-records/measure/` keeps the results. The first build of the next round is a full
one. The scripts of rounds 2 and 3 in the session's temporary directory are no longer needed:
`scripts/commit.sh` and `scripts/snapshot.sh` replace them.

## Next steps, in order

1. **Measured in round 3** (the view, the castle, the editor and its schema form: `DECISIONS.md`).
   Measure again when Content's field no longer handles its whole text per key.
2. **RX**: extension columns (RX70–RX72, RV48: needs a field kind in Content's template card; then the
   panel "Add extension column", RX3, and RX27's list of every field).
3. **The rest of RC**: conditions on assertions and rows (RC27–RC29: extend `RecordQuery::Find` and the
   adapter's `found`), Area defaults (RC53: the Program knows the Areas at a castle's position: a hook
   it fills), the Command variant (RC2, RC3, RC11, RC26, RC68–RC71).
4. **RV**: the application-window header, the Fiote variant, extension columns.
5. **DE**: links (DE30–DE38) and transclusion (DE57–DE68) wait for Content's next round — asked on
   27 November and queued as step 6 of `crates/content/HANDOFF.md` (d4e2c8d8): link targets kept in
   `Block`, a link callback beside `on_task`, one Tab stop per link, the wiki forms, `![[target]]` as a
   block the host builds. With it: a slug or identity is looked up with `RecordQuery::Reference` and
   opened with "open-record"; an address goes to the source view by a named event. Then pictures'
   sources and limits, Mermaid, "Draw…", "Transclude…".
6. **Information** (IF1–IF54), the next tool: a page of the edit panel. Its hook is approved by `main`
   (28 November), to apply with the tool's own commit under main's one-off in `crates/tools-workspace`
   (Elements is paused; that crate's suite green, a note in its HANDOFF):
   - `crates/tool-hosts/src/lib.rs`: a key `pub struct InformationPage(pub Rc<dyn Fn(&mut World, NodeIdx)>);`
     (`(world, page)` builds the page's rows under the panel's page);
   - `crates/tools-workspace/src/edit.rs`, `build_page`: `Tab::Information => { if let Some(p) =
     w.ext::<lince_tool_hosts::InformationPage>().map(|k| (*k).clone()) { (p.0)(w, page); } }` (today
     the arm `Tab::Customization | Tab::Information | Tab::Areas => {}` leaves that page empty), and
     `lince-tool-hosts = { path = "../tool-hosts" }` in its `Cargo.toml`;
   - the Program installs the key where it installs the Record tools (`crates/next/src/records.rs`).
   What the page needs from the adapter (not designed yet): the Cell's information service (version,
   commit, address, folders, dates, the update phase and the last check: `crates/cell/src/information.rs`,
   `crates/utils/src/self_update.rs`) as one computed row, with actions for "Check for updates", the
   automatic toggle, "Download and restart" and "Save and restart"; and sync activity (IF26–IF41:
   `engine::sync_service`, `store::sync_activity`) as pushed rows instead of the product's 3 s polling.
7. **Inspection and the influence report** (IN, IR): read their parity against the edit panel
   (`crates/tools-workspace/src/edit.rs`, `model.rs`) and design their hooks the same way; then the
   **relation and Protein castles** (RL, PC) beyond what the Protein Area covers, and **SV**.
