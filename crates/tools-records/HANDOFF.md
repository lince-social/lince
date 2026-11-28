# Handoff: `lince-tools-records`

The Record tools of the new interface core — the full Record view with its extensions, Record creation,
the relation and Protein castles, the description editor, the source view, information, inspection and
the influence report — built on `lince-content` only (`05x`), by `crates/components/PORTING.md`. Part of
package G (the switch): each old module in `crates/interface/src/native/` is rebuilt natively against its
parity list, then retired. What each tool can do is its parity list (`PARITY.md`, ten tools; the status
tables at its end, rounds 1 and 2); how it does it, and every departure from the design, is in
`DECISIONS.md` (RE-1 onwards).

Workstream `records` (from 27 November); coordinator `main`. Message content is Boards' (RE-3).

## State (27 November, round 2)

| Tool | Prefix | State |
| --- | --- | --- |
| The full Record view | RV | **core built, tested, measured** (`src/view.rs`): one live query, loading / missing / closed / invalid states, the title through its text session, the identity row, filled properties, the toolbar and accordion, title-only per Record, one-line properties that save as they change, the three arrangements, named events, "Delete this Record", the assignee picker (`src/assign.rs`). Parts of other tools through the keys of `lince-tool-hosts` (RE-19): Boards' assertion editor, date picker (beside Start and Due), threads; Life's work timer and work logs. Measured round 1 (`DECISIONS.md` "Measurements"). Not yet: extension columns, the application-window header, the Fiote variant |
| Record extensions | RX | **the Extension Editor's core** (`src/ext.rs`), round 1; round 2: writes carry the schema's revision, presets show their names. Not yet: schema editing, the Record/concept picker, the reference field, the Dropdown Sand, extension columns (RE-18) |
| Record creation and search | RC | **the Record Castle built and tested** (`src/create.rs`, RE-22–RE-25): the form "Find or create a Record", the matches of one windowed query in a popup under Title or Slug (Up, Down, Enter, Escape), assignee and work-log rows, the hosted draft assertion editor, "Create" through `RecordAction::Create` (the Record shown in place), "Cancel". Not yet: the Command variant, Area defaults, "Date / time", conditions on assertions and rows, "100 of N"; not measured yet |
| The relation Castle | RL | parity list (arrows and graph layout already in `components::protein`) |
| The Protein Castle | PC | parity list |
| The description | DE | **core built** (`src/description.rs`), round 1. Not yet: links, pictures' sources and limits, Mermaid, stored assets, transclusion, "Draw…", "Transclude…" |
| The source view | SV | parity list |
| Information, inspection, the influence report | IF, IN, IR | parity lists; edit-panel parts, to be hosted by Elements' panel through an extension (`main`, 27 November) |

**In lince-next**: committed — the tools installed and saved (`crates/next/src/records.rs`, b0602326:
Records saved by uid, RE-20), the Extension Editor in the store, "open-record" / "edit-extensions"; the
parts of other tools through the tool-hosts keys (883e0ffb). **Uncommitted at the end of round 2** (see
"Uncommitted or half-done"): the adapter (`crates/next/src/adapter/records.rs`, RE-21) and the Record
Castle (`src/create.rs`, RE-22–RE-25).

Tests: `tests/view.rs` (21), `tests/assign.rs` (5), `tests/ext.rs` (8), `tests/create.rs` (10: the castle),
`tests/null_stage.rs` (2 on the real Stage's null host: the view and the castle take the keyboard; idle
composes nothing), unit tests (5); 51 in all, clippy clean. The adapter's unit tests are in
`crates/next/src/adapter/records.rs` (8) and the Program side's in `crates/next/src/records.rs` (2).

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

## Uncommitted or half-done (end of round 2, 27 November ~21:15)

Both sets below are in the shared working tree, **checked clean from a clean snapshot** of HEAD
(0a03a1f1) plus their files in `target/next-records-snap` (`check -p lince-tools-records -p lince-next
--tests --examples`); the crate's 51 tests pass in the shared tree. Not committed only because
lince-next's records unit tests could not be built: the shared tree's lince-next had other workstreams'
mid-edits (adapter/mod.rs `simulation::karma_preview`, adapter/boards/flow_tests.rs).

1. **B, the adapter** (commit first): `crates/next/src/adapter/records.rs` (new), its four edits in
   `adapter/mod.rs` and one line in `adapter/rows.rs` (both already applied in the working tree;
   `apply-adapter.py` re-applies them to HEAD's files), and in this crate `src/actions.rs`
   (`DraftAssertion`), `src/ext.rs` (schema revision, preset names), `src/queries.rs` (doc). Run
   `test -p lince-next --bin lince-next -- records` (the adapter's 8 and the Program side's 2 tests) once
   the shared tree compiles, then commit with
   `commit-onto-head.sh msg-b.txt adapter -- crates/next/src/adapter/records.rs crates/tools-records/src/ext.rs crates/tools-records/src/queries.rs crates/tools-records/src/actions.rs`
   (scripts and messages in `/home/user/.claude/jobs/c9fcd6a7/tmp/records/`; `main` approved the rows.rs
   line and the mod.rs edits).
2. **C, the Record Castle** (after B): `src/create.rs`, `src/lib.rs`, `tests/create.rs`,
   `tests/null_stage.rs`, `examples/measure.rs`, `crates/next/src/records.rs` (the `records.record-castle`
   kind), and the store line (`apply-castle.py`: not yet applied to the working tree's store.rs), with
   DECISIONS (RE-19–RE-25), PARITY (round 2) and this file:
   `commit-onto-head.sh msg-c.txt castle -- <those files> crates/tools-records/{DECISIONS,PARITY,HANDOFF}.md`;
   re-check its snapshot first (create.rs changed slightly after the last check).
3. Then measure the castle (`examples/measure.rs`, a fast build from a snapshot of C).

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
6. **Waiting on Content** (queued by `main`): the long body's open in steps of at most 0.5 ms, an undo
   stack for local fields (RV56), an incremental re-cut of an edited block (`PARITY.md`'s round-1 note).
