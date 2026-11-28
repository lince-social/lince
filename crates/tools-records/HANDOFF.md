# Handoff: `lince-tools-records`

The Record tools of the new interface core — the full Record view with its extensions, Record creation,
the relation and Protein castles, the description editor, the source view, information, inspection and
the influence report — built on `lince-content` only (`05x`), by `crates/components/PORTING.md`. Part of
package G (the switch): each old module in `crates/interface/src/native/` is rebuilt natively against its
parity list, then retired. What each tool can do is its parity list (`PARITY.md`, ten tools; the status
tables at its end, one per round); how it does it, and every departure from the design, is in
`DECISIONS.md` (RE-1 onwards).

Workstream `records` (from 27 November); coordinator `main`. Message content is Boards' (RE-3).

## State (27 November, round 3)

| Tool | Prefix | State |
| --- | --- | --- |
| The full Record view | RV | **core built, tested, measured** (`src/view.rs`): one live query, loading / missing / closed / invalid states, the title through its text session, the identity row, filled properties, the toolbar and accordion, title-only per Record, one-line properties that save as they change, the three arrangements, named events, "Delete this Record", the assignee picker (`src/assign.rs`). Parts of other tools through the keys of `lince-tool-hosts` (RE-19): Boards' assertion editor, date picker (beside Start and Due), threads; Life's work timer and work logs. Measured round 1 (`DECISIONS.md` "Measurements"). Not yet: extension columns, the application-window header, the Fiote variant |
| Record extensions | RX | **the Extension Editor's core** (`src/ext.rs`), round 1; round 2: writes carry the schema's revision, presets show their names. Not yet: schema editing, the Record/concept picker, the reference field, the Dropdown Sand, extension columns (RE-18) |
| Record creation and search | RC | **the Record Castle built and tested** (`src/create.rs`, RE-22–RE-25): the form "Find or create a Record", the matches of one windowed query in a popup under Title or Slug (Up, Down, Enter, Escape), assignee and work-log rows, the hosted draft assertion editor, "Create" through `RecordAction::Create` (the Record shown in place), "Cancel". Not yet: the Command variant, Area defaults, "Date / time", conditions on assertions and rows, "100 of N" |
| The relation Castle | RL | parity list (arrows and graph layout already in `components::protein`) |
| The Protein Castle | PC | parity list |
| The description | DE | **core built** (`src/description.rs`), round 1. Not yet: links, pictures' sources and limits, Mermaid, stored assets, transclusion, "Draw…", "Transclude…" |
| The source view | SV | parity list |
| Information, inspection, the influence report | IF, IN, IR | parity lists; edit-panel parts, to be hosted by Elements' panel through an extension (`main`, 27 November) |

**In lince-next**, all committed: the tools installed and saved (`crates/next/src/records.rs`, b0602326:
Records saved by uid, RE-20), the Extension Editor and the Record Castle in the store, "open-record" /
"edit-extensions"; the parts of other tools through the tool-hosts keys (883e0ffb); the adapter
(`crates/next/src/adapter/records.rs`, RE-21, 05997438); the `records.record-castle` kind and its store
line (with the castle's commit).

Tests: `tests/view.rs` (21), `tests/assign.rs` (5), `tests/ext.rs` (8), `tests/create.rs` (10: the castle),
`tests/null_stage.rs` (2 on the real Stage's null host: the view and the castle take the keyboard; idle
composes nothing), unit tests (5); 51 in all, clippy clean. The adapter's unit tests are in
`crates/next/src/adapter/records.rs` (7) and the Program side's in `crates/next/src/records.rs` (2):
`test -p lince-next --bin lince-next -- records` (with the rustc wrapper).

## Build, test, measure

- Build and test only through the guard: `crates/tools-records/scripts/cargo.sh test -p lince-tools-records`
  (dev shell, `target/next-records`, two jobs, the shared measuring-lock guard). Check after every edit:
  `crates/tools-records/scripts/cargo.sh check -p lince-tools-records --tests`. Lint:
  `scripts/cargo.sh clippy -p lince-tools-records --all-targets --no-deps`.
- lince-next (the wiring, the adapter): check with the rustc wrapper
  (`RUSTC_WORKSPACE_WRAPPER=.agents/reports/interface-architecture/tools/lince-rustc-wrapper.sh`, 07 §3).
- **A commit's own tree** is checked from a clean snapshot in its own target directory,
  `target/next-records-snap`, never the shared tree's (07 §4: cargo shares artifacts between the two
  otherwise). The round-2 scripts are in the session's temporary directory
  (`/home/user/.claude/jobs/c9fcd6a7/tmp/records/`): `refresh-snap.sh <rev>` (archive, rsync, touch what
  changed), `commit-onto-head.sh` (a private-index commit whose shared files are HEAD's with exact line
  scripts applied: `apply-wiring.py`, `apply-adapter.py`, `apply-threads.py`, `apply-castle.py`,
  `lock-add.py`).
- The tests use `lince-stage` as a dev-dependency: when the Stage is mid-edit in the shared tree, test
  targets may not build; the library always does.
- Measure: `scripts/cargo.sh build -p lince-tools-records --profile fast --example measure`, then
  `scripts/measure.sh <out-dir>` (takes the lock with `take-lock.sh`, waits for quiet, three runs with
  ambient conditions, releases with `release-lock.sh`). Figures go in `DECISIONS.md`. The castle is not in
  the example yet.

## API

- `Records::install(&mut World)`, then `Records::builder(Kind)` per native item; `Records::settings(w, item)`
  (the `Kind` to save and rebuild with), `Records::close(w, item)`, `Records::forget(w, item)`,
  `Records::views()` (per-Record state: `ViewStore::snapshot` / `restore`, RV82 — not saved by the Program
  yet).
- `Kind::RecordView(view::ViewDef { record, sub, arrangement, delete })`,
  `Kind::Extensions(ext::ExtensionsDef { record, sub, schema })`,
  `Kind::Castle(create::CastleDef { record, sub, find })` (none: the form), plain data.
- Hosted parts: the keys of `lince-tool-hosts` (`host` re-exports them and looks them up).
- Events (root scope by default, payload `RecordId`): `open-record` (`view::OPEN_RECORD`, also emitted by
  Boards), `edit-extensions` (`view::EDIT_EXTENSIONS`).

## Contracts with the Program (typed, one source of truth)

- Queries: `queries::RecordQuery` (`to_query` / `queries::parse`): `record {id}`, `people matching: {text}`,
  `extensions of record {id}` / `extension schemas` (rows per pair: `name`, `schema` with preset names,
  `schema_values`), `find records: {json}` (field and text pairs: `head`, `body`, `slug`, `quantity`,
  `start_date`, `due_date`, `estimate_min`). Each variant documents its rows.
- Actions: `actions::RecordAction` (`json` / `parse`, one object under `"records"`): `Assign`, `Create`
  (with `actions::DraftAssertion`s from Boards' draft editor, `DraftAssertion::from_entry`).
- Field writes: `schema_values` (`{"fields", "remove", "revision", "schema_revision"}`); the others are the
  Program's and Life's mappings (`slug`, `quantity`, `start_date`, `due_date`, `estimate_min`), deletion
  (`Request::Delete`).
- Fields: `lince_tools_records::FIELDS` (`assignees`, `schema`, `schema_values`: 63–65 in
  `crates/next/src/fields.rs`).

## Uncommitted or half-done

Nothing. Round 2's two sets were committed at the start of round 3, each checked from a clean snapshot
of its own tree first: the adapter (05997438) and the Record Castle (the commit after it).

## Next steps, in order

1. **Measure the castle** (`examples/measure.rs`: the form built, a key in Title re-issuing the query, a
   result of 100 matches arriving, "Create" sent, the Record shown in place), under the lock.
2. **The rest of RC**: "Date / time" (ask Boards, through `main`, for a date popup that hands the date to
   a callback instead of writing a Record's field: one more tool-hosts key), conditions on assertions and
   rows (extend `RecordQuery::Find` and the adapter's `found`), the "100 of N" line (a total in the computed
   result), Area defaults (the Program knows the Areas at a castle's position: a hook it fills), the
   Command variant.
3. **RX**: the schema editor, the Record and concept picker, the Dropdown Sand, extension columns (RE-18).
4. **RV**: the application-window header, the Fiote variant, extension columns; save `Records::views()`
   per Record in the Program (RV82).
5. **The relation and Protein castles** (RL, PC) beyond what the Protein Area covers; **DE**'s links,
   pictures, Mermaid, transclusion, "Draw…", "Transclude…"; **SV**; **IF, IN, IR** as components Elements'
   edit panel hosts (its hook in `crates/tools-workspace`: exact lines through `main`).
6. **Delivered by Content, to use** (its round 10): a long list's rows in steps within a budget (C-123:
   the 2,000-block body's open, measure it again); every field's own undo and redo (C-125: RV56 for the
   one-line properties, with `World::hold_field_history` while a change waits); a body cut again only
   around an edit (C-126: `markdown::recut` in `src/description.rs`, inline for small edits, on the
   worker for large ones).
