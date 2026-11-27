# Handoff: `lince-tools-records`

The Record tools of the new interface core — the full Record view with its extensions, Record creation,
the relation and Protein castles, the description editor, the source view, information, inspection and
the influence report — built on `lince-content` only (`05x`), by `crates/components/PORTING.md`. Part of
package G (the switch): each old module in `crates/interface/src/native/` is rebuilt natively against its
parity list, then retired. What each tool can do is its parity list (`PARITY.md`, 719 lines over ten
tools; what the content core already covers and the status table at its end); how it does it, and every
departure from the design, is in `DECISIONS.md` (RE-1 onwards).

Workstream `records` (from 27 November); coordinator `main`. Message content is Boards' (RE-3).

## State (27 November)

| Tool | Prefix | State |
| --- | --- | --- |
| The full Record view | RV | **core built and tested** (`src/view.rs`): its one live query, loading / missing / closed / invalid states with "Refresh Record", the title through its text session, the identity row, filled properties, the toolbar and the accordion in the product's four groups, title-only per Record (saved), one-line properties that save as they change (refusals in place), the three arrangements, the Record's actions as named events, "Delete this Record", hosted parts of Boards and Life (`src/host.rs`), the assignee picker (`src/assign.rs`, a popup of `lince-controls`). **Measured** (`DECISIONS.md` "Measurements"): card 417 µs, a title key 25.6 µs, a remote change 12.1 µs, a one-line edit 6.8 µs, a 2,000-block body about 1.15 ms of Content's time warm (over `05ai`'s 0.5 ms steps: open item). Not yet: extension columns, the application-window header, the Fiote variant |
| Record extensions | RX | **the Extension Editor's core built and tested** (`src/ext.rs`): the schemas a Record may use (one live query, rows per pair of Record and schema), a filter as you type, a control per field type (text, number, checkbox, single and multiple choices with popup menus), the preset assertion preview, a draft applied at once (a write of the pair's `schema_values`), refusals keeping the draft, "Undo last change", "Discard draft", hiding, read-only schemas, the chosen schema saved (RE-17). Not yet: schema editing, the Record/concept picker, the reference field, the Dropdown Sand, extension columns (RE-18) |
| Record creation and search | RC | parity list; **contracts committed** (`RecordQuery::Find`, `RecordAction::Create`, 16915213); the form's interface is the next item |
| The relation Castle | RL | parity list (arrows and graph layout already in `components::protein`) |
| The Protein Castle | PC | parity list |
| The description | DE | **core built** (`src/description.rs`): Raw / Pretty / Side by side as one tab list, the body edited through its text session, blocks keyed by id (a long body as a virtual list), task items that tick (RE-7). Not yet: links, pictures' sources and limits, Mermaid, stored assets, transclusion, "Draw…", "Transclude…" |
| The source view | SV | parity list |
| Information, inspection, the influence report | IF, IN, IR | parity lists; edit-panel parts, to be hosted by Elements' panel through an extension (`main`, 27 November) |

Tests: `tests/view.rs` (21 on the stage double, each naming its parity lines), `tests/assign.rs` (5: the
picker), `tests/ext.rs` (8: the Extension Editor; popups placed as the Stage places them, `common::pump_popups`),
`tests/null_stage.rs` (the
Record view on the real Stage's null host: the keyboard through the Stage's focus and Tab into the title,
an idle view composing nothing), unit tests (`queries`, `date`). Status per line: `PARITY.md`'s table.

## Build, test, measure

- Build and test only through the guard: `crates/tools-records/scripts/cargo.sh test -p lince-tools-records`
  (dev shell, `target/next-records`, two jobs, the shared measuring-lock guard). Check after every edit:
  `crates/tools-records/scripts/cargo.sh check -p lince-tools-records --tests`. Lint:
  `scripts/cargo.sh clippy -p lince-tools-records --all-targets --no-deps`.
- The tests use `lince-stage` as a dev-dependency: when the Stage is mid-edit in the shared tree, test
  targets may not build; the library always does.
- Measure: `scripts/cargo.sh build -p lince-tools-records --profile fast --example measure`, then
  `scripts/measure.sh <out-dir>` (takes the lock with `take-lock.sh`, waits for quiet, three runs with
  ambient conditions, releases with `release-lock.sh`). Figures go in `DECISIONS.md`.

## API

- `Records::install(&mut World)`, then `Records::builder(Kind)` per native item; `Records::settings(item)`
  (the `Kind` to save and rebuild with), `Records::close(w, item)`, `Records::views()` (per-Record state to
  save: `ViewStore::snapshot` / `restore`, RV82).
- `Kind::RecordView(view::ViewDef { record, sub, arrangement, delete })` and
  `Kind::Extensions(ext::ExtensionsDef { record, sub, schema })`, plain data; `Records::settings(w, item)`.
- `host::Hosted { assertions, threads, work_timer, work_logs }`: builders the Program installs with
  `World::set_ext(Rc::new(..))` (Boards' and Life's parts; RE-6).
- Events (root scope by default, payload `RecordId`): `open-record` (`view::OPEN_RECORD`, also emitted by
  Boards), `edit-extensions` (`view::EDIT_EXTENSIONS`).

## Contracts with the Program (typed, one source of truth)

- Queries: `queries::RecordQuery` (`to_query` writes a subscription's text; `queries::parse` reads it
  back for the adapter, `crates/next/src/adapter/records.rs`, not written yet): `record {id}` (one
  Record, the fields of `view::QUERY_FIELDS`), `people matching: {text}` (Records of kind person, by
  title, windowed: `head`, `slug`), `extensions of record {id}` / `extension schemas` (one row per pair
  of Record and schema: `name`, `schema`, `schema_values`; a write of `schema_values` applies or hides,
  RE-17).
- Actions: `actions::RecordAction` (`json` / `parse`, one JSON object under `"records"`):
  `Assign { record, person, on }` (the assignment meaning's assertion, added or retracted).
- The `assignees` field: the adapter adds each person's Record id to its rows (`[{"id", "head", ..}]`).
- Field writes the adapter must map: `slug`, `quantity`, `start_date`, `due_date` (already mapped),
  `estimate_min` (Life proposes it with its timer mappings), deletion (`Request::Delete`).
- Fields beyond the Program's: `lince_tools_records::FIELDS` (`assignees`, `schema`, `schema_values`), numbered 63–79 in
  `crates/next/src/fields.rs` (the Program applies the lines `main` relays). Life's work fields
  (`estimate_min`, `spent_seconds`, `running_since`, `work_logs`) are 80–99, read here by name.
- Installing in lince-next: mirror the Program's Boards wiring (store kinds, `tool_kind` arms, view
  state) once it is committed; `main` says when.

## Agreed with `main` (27 November)

- Hosted through `World::set_ext`, never a dependency: Boards' assertion editor, threads view and date
  picker; Life's work timer. The shared controls (`lince-controls`: dropdown, schedule editor) are a
  direct dependency.
- IF, IN and IR are components Elements' edit panel hosts through an extension; the panel's hook is in
  `crates/tools-workspace` (exact lines through `main`, a one-off).

## Uncommitted or half-done (27 November, end of round 1)

- `crates/next/src/records.rs` (committed **undeclared**, see "The Program wiring" below): the Record tools' wiring into lince-next on the Program's tool seam (P-69):
  `is_kind`, `declare` (a Record view from `record.id`, an Extension Editor from `record.id` and
  `extensions.schema`, settings watched through `saving::watch`), `forget`, `install` (with root listeners
  that place a view or an editor through `store::add` when a tool emits `open-record` or
  `edit-extensions`). Committed undeclared and never compiled: its five shared lines wait for Life's
  commit, since Life's uncommitted wiring touches the same lines (array lengths); `main`'s order (27
  November): the next Records agent applies them.
- Nothing else: the crate is committed (`e613b57c`, `229ab608`, `2c442687`, `68e9366e`, `16915213`,
  `ebd29042`).

## The Program wiring: the five exact line sets (to apply after Life's wiring is committed)

`crates/next/src/records.rs` is committed **undeclared** (no `mod` line, in no build, never compiled). The
next Records agent applies these additive lines through a private index (07 §5), after Life has committed
its own wiring in the same files, and checks lince-next with the rustc wrapper on the whole tree first
(07 §3). Every array named here grows by one.

1. `crates/next/Cargo.toml`, after `lince-tools-life = { path = "../tools-life" }`:
   ```
   lince-tools-records = { path = "../tools-records" }
   ```
2. `crates/next/src/main.rs`, after `mod programs;`:
   ```
   mod records;
   ```
3. `crates/next/src/fields.rs`, before the Life (80–99) comment, and in the tests' `TOOL_FIELDS`:
   ```
       // Records (63–79): a Record's assignees (the adapter adds each person's Record id); an extension schema's definition and a Record's values of it (rows of "extensions of record …").
       (63, "assignees"),
       (64, "schema"),
       (65, "schema_values"),
   ```
   ```
   ("lince-tools-records", &lince_tools_records::FIELDS)
   ```
4. `crates/next/src/store.rs`, in `KINDS` and in `TOOLS`:
   ```
       Entry { kind: crate::records::EXTENSIONS, name: "Extension Editor", description: "Schemas, fields and state labels", size: [660.0, 640.0], group: StoreGroup::Castles },
   ```
   ```
   ToolKinds { is_kind: crate::records::is_kind, is_default: crate::records::is_default, declare: crate::records::declare, forget: crate::records::forget, starting: crate::records::starting_settings, seeded: crate::records::SEEDED, seed_ops: crate::records::seed_ops },
   ```
5. `crates/next/src/window.rs`, after `crate::boards::install(&mut c.w, first_shown);`:
   ```
   crate::records::install(&mut c.w);
   ```

**Until the adapter answers the Record tools' queries** (`crates/next/src/adapter/records.rs`, on the
Program's `computed.rs` plug-in, P-73; next step 2), a Record view placed in lince-next shows "Loading
Record…" and an Extension Editor "Loading schemas and fields…".

## Next steps, in order

1. **The Program wiring** above, once Life's wiring is committed.
2. **The adapter** (`crates/next/src/adapter/records.rs`, its `mod` line and the parse hooks in
   `adapter/mod.rs`), on the Program's `computed.rs` plug-in (P-73) when `main` says it landed:
   `record {id}` → a `uid_eq` watch with the demand's fields; `people matching: {text}` → Records of kind
   person whose title or slug contains the text, by title, windowed; `extensions of record {id}` /
   `extension schemas` → `RecordExtensions::Inspect`, one row per pair (intern `ext:{record}:{schema}`),
   `name`, `schema`, `schema_values` as `queries.rs` documents; `find records: {json}` → the conditions;
   field writes of `schema_values` → `RecordExtensions::Apply` with the revisions read (RE-17);
   `RecordAction::Assign` → the assignment meaning's assertion added or retracted ("Assignment meaning
   unavailable; inspect feature meanings"); `RecordAction::Create` → one creation with the given identity;
   the `assignees` rows enriched with each person's Record id (RE-15). `estimate_min`, the timer and work
   logs are Life's mappings.
3. **Hosting keys:** switch `host::Hosted` to the Program's `crates/tool-hosts` keys when `main` says it
   is committed (Boards' assertion editor, threads and date picker; Life's timer and logs); add the
   assertion editor's draft (Boards' `editor::draft`) for the creation form.
4. **Record creation (RC)**: the form (title, slug and quantity, the hosted assertion draft, description,
   start and due with "Date / time", estimate, assignee and work-log rows), the matches of
   `RecordQuery::Find` with Up, Down, Enter and Escape on Title and Slug (their key handlers run before the
   field's editing), "Create" through `RecordAction::Create` (the receipt's Record shown in place as the
   full view), "Cancel" (`World::remove` of the item); then measure it.
5. **The rest, in the queue's order:** RX's schema editor, picker, Dropdown Sand and columns (RE-18); RV's
   remaining lines (the application-window header, the Fiote variant, extension columns); the relation
   and Protein castles (RL, PC) beyond what the Protein Area covers; the description's links, pictures,
   Mermaid, transclusion, "Draw…" and "Transclude…" (DE); the source view (SV); IF, IN, IR hosted by
   Elements' edit panel (exact lines through `main`).
6. **Waiting on Content** (queued by `main`): the long body's open in steps of at most 0.5 ms, an undo
   stack for local fields (RV56), an incremental re-cut of an edited block.
