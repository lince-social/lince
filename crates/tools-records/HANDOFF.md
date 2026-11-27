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
| The full Record view | RV | parity list; next to build |
| Record extensions | RX | parity list; built with RV |
| Record creation and search | RC | parity list |
| The relation Castle | RL | parity list (arrows and graph layout already in `components::protein`) |
| The Protein Castle | PC | parity list |
| The description | DE | parity list (Markdown blocks already in `content::markdown`) |
| The source view | SV | parity list |
| Information, inspection, the influence report | IF, IN, IR | parity lists; edit-panel parts, to be hosted by Elements' panel through an extension (`main`, 27 November) |

The crate holds the shared kit (`src/kit.rs`) and the typed query contract (`src/queries.rs`).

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

## Contracts with the Program (typed, one source of truth)

- Queries: `queries::RecordQuery` (`to_query` writes a subscription's text; `queries::parse` reads it
  back for the adapter, `crates/next/src/adapter/records.rs`, not written yet).
- Fields beyond the Program's: `lince_tools_records::FIELDS`, to be numbered from 63 in
  `crates/next/src/fields.rs` (the Program applies the lines `main` relays). The work-timer fields
  (`work_logs`, `work_timer`, `running_since`, `spent_seconds`) are shared with Life, which owns the work
  timer: agree their names through `main` before adding them.
- Installing in lince-next: mirror the Program's Boards wiring (store kinds, `tool_kind` arms, view
  state) once it is committed; `main` says when.

## Agreed with `main` (27 November)

- Hosted through `World::set_ext`, never a dependency: Boards' assertion editor, threads view and date
  picker; Life's work timer. The shared controls (`lince-controls`: dropdown, schedule editor) are a
  direct dependency.
- IF, IN and IR are components Elements' edit panel hosts through an extension; the panel's hook is in
  `crates/tools-workspace` (exact lines through `main`, a one-off).

## Next steps, in order

1. The full Record view (RV) with its extensions (RX), on the stage double, then one test on the real
   Stage's null host; measured.
2. Record creation (RC). 3. The relation and Protein castles (RL, PC), beyond what the Protein Area
   covers. 4. The description editor (DE). 5. The source view (SV). 6. IF, IN, IR.
7. The Program side: `crates/next/src/adapter/records.rs` and the install, exact lines through `main`.
