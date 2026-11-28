# lince-tools-insight: hand-off

Tools that explain the running program, on the content core: **Information**, **Inspection** and
the **influence report** (pages and sections of the edit panel, hosted through
`crates/tool-hosts` keys) and the **Source view** (a canvas item). Built by
`crates/components/PORTING.md`; what each line of the old modules became is `PARITY.md`.

## State (28 November)

**Written and compiled, never run** (the owner's order: code and `cargo check` only). Unit tests
are beside the code (`queries`, `actions`, `runs`, `information`, `influence`, `outline`,
`outline/tree`, and in the Program `insight`, `adapter/insight`); none has run.

| Part | Crate side | Program side |
| --- | --- | --- |
| Information page, Sync activity | `src/information.rs`, `queries.rs`, `actions.rs`, `rows.rs` | `crates/next/src/insight.rs` (install lines), `adapter/insight.rs` (two computed queries, six actions) |
| Inspection's toggles | `src/inspection.rs`, `selection.rs` | install line |
| Influence report | `src/influence.rs` | install line; **no `Rules` given yet** |
| Source view | `src/source.rs`, `outline.rs`, `outline/tree.rs`, `runs.rs` | kind `insight.source` (`store::TOOLS`), events, `adapter/insight.rs` (`run`) |

Fields: `insight_kind` (500), `insight_data` (501) of the range 500–539.

## How the pieces talk

- **Hosted pages** keep nothing in their rows: `Insight` holds the state (one scope under the
  root), the queries are opened by the first copy of a page and closed when the last one's rows go
  (`rows::hold`).
- **Information** follows the Cell's information service: the adapter's query holds the service's
  watch and a task per subscription wakes the adapter's loop through the notice log's channel
  (`computed::Event::Notices`), ending when the subscription does. No shared adapter code changed.
- **Sync activity** is computed again at every sync event; `Insight::sync_activity` builds the
  section alone for the Sync Castle (it needs a key in `crates/tool-hosts`).
- **The selection** comes from `World::on_shell` (`ShellEvent::Selection`, `ShellEvent::Mode`), one
  listener for the crate (`selection.rs`).
- **Source view events** (`source.rs`): `open-source` (address; the Program places a view that
  opens it), `open-record-uid` (uid; the Program interns it and emits the Record tools'
  `open-record`), `open-link` and `open-resource` (nothing hears them yet), and from Information
  `open-laboratory` and `restart-for-update` (nothing hears them yet).

## What is left, in order

1. **The influence report's data.** `influence::Rules` (the evaluation of one element, the rule
   settings, the changes) has no implementation. It needs, outside this crate:
   - Content: a request that sends `DynCmd::Explain { row, query }` for an item and a tracked read
     of `DynContentEvent::Influence` (today `Content::dynamics` drops it);
   - the Program: the rule settings (`WorldSettings::rules_paused`, `cycle_limit`,
     `pending_limit` exist in Dynamics; no `Setting` reaches them) and the Areas' names, forces
     and pauses as `influence::Evaluation`;
   - then `insight.set_rules(Rc::new(..))` in `crates/next/src/insight.rs`.
   Old files still unticked for this: `influence_report.rs` (the evaluation reaching the report)
   and `influence_report/ui/controls.rs` (the controls show only with `Rules`).
2. **Inspection's marks over the canvas** (IN11–IN28): outlines, connection lines, labels, hidden
   previews. Content knows no positions; it needs a Stage overlay fed with (item, control region)
   pairs — GPU-path work, so `main`'s word first. Old files unticked: `inspection/drawing.rs`,
   `inspection/preparation.rs`. "Hover" has nothing behind it for the same reason.
3. **The rest of `source_view.rs`** (unticked): the Sync Castle's "Sources" section (SV5,
   SV37–SV55: preview with inputs and options, add to Cell, updates, Karma, audit, extract,
   export) — the same view with more controls, to build with the Sync Castle; the Record source
   card (SV65–SV74), which belongs in the Record cards; the media block (SV60–SV64), which waits on
   the media tools.
4. **The restart after an update** (IF18–IF21): lince-next has no exit that waits for saved text
   and starts the new program file; it belongs to the switch (`crates/lince/src/main.rs` has the
   old one). The button emits `restart-for-update`.
5. **Rich text in a previewed Record's body** (SV32): plain text until the description is ported
   (chunk 2); then host it through a key.
6. The tutorial's operations (`InspectInformation`, `InspectControl`), translations of the seven
   Information labels, the Laboratory button's listener.

## Waits on the backend

- A reference from a remote Organ's Record opens through the local Cell (SV8): the adapter has no
  Organ sessions.
- Nothing else: the information service, the update commands, the sync overview, its policy and
  the source commands are all used as they are.

## Build

```
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-insight CARGO_BUILD_JOBS=2 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh records check -p lince-tools-insight --all-targets
nix develop .#interface -c env RUSTC_WORKSPACE_WRAPPER=$PWD/.agents/reports/interface-architecture/tools/lince-rustc-wrapper.sh \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh records check -p lince-next --bins --tests
```

## Known weak points (never run)

- `rows::hold` relies on the edit panel building a page inside a scope that is disposed when the
  tab changes (EL-11); if a host builds a page outside such a scope the query stays open.
- The Source view's list is measured (`estimate` 26 px a row); long bodies rely on the list
  measuring a built row.
- `outline::link_label` and `bare` work on plain text; the old ones parsed the address with
  `lince-resources` (percent-encoding and odd addresses may read differently).
- Inspection reads an element's wiring only if its rows are built (an element off screen lists
  nothing).
