# lince-tools-insight: hand-off

Tools that explain the running program, on the content core: **Information**, **Inspection** and
the **influence report** (pages and sections of the edit panel, hosted through
`crates/tool-hosts` keys) and the **Source view** (a canvas item). Built by
`crates/components/PORTING.md`; what each line of the old modules became is `PARITY.md`.

## State (28 November, round 2)

**Written, never run.** What compiled: this crate (`cargo check --all-targets`, after the last
edit here), `lince-tool-hosts`, and Content, Stage and Dynamics with the evaluation path.
**The Program's side of round 2 was never type-checked** (`crates/next/src/insight.rs`,
`adapter/insight.rs`, the four edits in `window.rs`): the shared tree did not compile for other
workstreams' mid-edits — one pass got as far as lince-next's name resolution, with no error in
these files — and then the owner ordered no more `cargo` (28 November); `main` makes one compile
pass at the end. Unit tests
are beside the code (`queries`, `actions`, `runs`, `information`, `influence`, `source_card`,
`outline`, `outline/tree`; in Content `explain`; in the Program `insight`, `adapter/insight`);
none has run.

| Part | Crate side | Program side |
| --- | --- | --- |
| Information page, Sync activity | `src/information.rs`, `queries.rs`, `actions.rs`, `rows.rs` | `crates/next/src/insight.rs` (install lines, the key `SyncActivity`), `adapter/insight.rs` (two computed queries, six actions) |
| Inspection's toggles, Click and Hover | `src/inspection.rs`, `selection.rs` | install line |
| Influence report | `src/influence.rs` | install line; the evaluation comes through Content (`lince_content::explain`); the rule settings are the Program's (`crates/next/src/workspace/config.rs`, codex's, `Insight::set_rules`) |
| Source view | `src/source.rs`, `outline.rs`, `outline/tree.rs`, `runs.rs` | kind `insight.source` (`store::TOOLS`), events, `adapter/insight.rs` (`run`) |
| Record source card | `src/source_card.rs` | the key `RecordSourceCard`; `adapter/insight.rs` (`InspectRecord`, `record_control`) |
| The restart after an update | the button's event | `crates/next/src/insight.rs` (`Restart`, `hear_restart`, `start_again`), four exact edits in `window.rs` |

Fields: `insight_kind` (500), `insight_data` (501) of the range 500–539.

## How the pieces talk

- **Hosted pages** keep nothing in their rows: `Insight` holds the state (one scope under the
  root), the queries are opened by the first copy of a page and closed when the last one's rows go
  (`rows::hold`).
- **Information** follows the Cell's information service: the adapter's query holds the service's
  watch and a task per subscription wakes the adapter's loop through the notice log's channel
  (`computed::Event::Notices`), ending when the subscription does.
- **The selection and the hover** come from `World::on_shell` (`ShellEvent::Selection`, `Mode`,
  `Tooltip`), one listener for the crate (`selection.rs`).
- **The influence report** asks `World::explain(subject)` from one effect per shown report (the
  subject, the Areas' naming and states, the rule settings, "Evaluate again"); the path is
  `ShellRequest::Explain` → the Stage → `DynCmd::Explain` → `DynContentEvent::Influence` →
  `World::influence`. Dynamics answers a row with no body with no lines.
- **Events the Program hears** (`crates/next/src/insight.rs`): `open-source` (a new Source
  view), `open-record-uid` (the Record tools' `open-record`), `open-link` (the file tools'
  chooser), `open-resource` (a Source view, the document viewer, or a notice for media),
  `open-laboratory` (a notice), `restart-for-update` (the restart).
- **The source card's controls** go as `InsightAction::RecordControl { record, control }`: the
  adapter reads the Record's own `lince.controls` through the engine's inspection and applies
  the control at that place; engine action JSON never passes through a tool.

## What is left, in order

1. **Hosts that must look the keys up** (not this crate's files): the Record card and Records'
   full view for `lince_tool_hosts::RecordSourceCard` (`crates/tools-records`, another agent's);
   the Sync Castle for `SyncActivity` and its own "Sources" section (SV5, SV37–SV55), when it is
   ported. `source_view.rs` stays unticked until the Sources section and the media block exist.
2. **Inspection's marks over the canvas** (IN11–IN28) are written (render, 28 November; code
   only, never compiled): `inspection::marks` builds `OverlayShape`s from the toggles and the
   inspected element's rows (`wires`: each connection with its control's box), one effect per
   shown panel sends them with `World::set_overlay(host, Some(workspace), …)` and its cleanup
   takes them away; the Stage places and draws them (`crates/stage/src/stage/overlay.rs`,
   DR-101). **Gated:** nothing is drawn without `LINCE_UNVALIDATED_GPU=1` until the overlay has
   run on lavapipe with validation; the panel then shows `NO_MARKS` (`World::overlay_drawn`).
   Left of it: hidden elements' preview text (they get an outline only); marks of a control
   inside a scroller follow no scroll offset (the offset is the Stage's); the marks are read
   when a toggle or the inspected element changes, not when the element's rows change. Hover
   over an element's bare body needs the Stage to tell Content of items entered and left
   (input, not drawing).
3. **The media block** (SV59–SV69) in the Source view and the source card, and audio, video,
   pictures and models from `open-resource`: with the media tools.
4. **The restart by itself** once an update is installed (IF19's first half): something must
   follow the update service while the Information page is closed (a computed query held by the
   Program, or the adapter posting to Content), then emit `restart-for-update`.
5. **The report's richer lines** (forces, sorting slots, size multipliers: IR9, IR11, IR13) and a
   user's pause of one Area (IR21): Dynamics' answer has neither; `influence::Pull`, `Sorting`,
   `AreaEntry::pausable` and `Rules::evaluation` are ready for them. "Workspace physics is
   off" (IR8) is not said: `RuleSettings` has no physics field (adding one changes codex's
   `Report` in `workspace/config.rs`).
6. **Rich text in a previewed Record's body** (SV32): plain text until the description is hosted
   through a key.
7. The tutorial's operations (`InspectInformation`, `InspectControl`), translations of the seven
   Information labels, the Laboratory itself (chunk 8).

## A source's preview (chunk 5e, `resource_preview.rs`; written only, never compiled or run)

- `src/preview.rs`: `preview::resource_preview(w, parent, resource_json)` shows "Loading source preview…",
  then the picture (at most 320 px tall) or "Preview unavailable: {reason}", for an image, a video or a PDF /
  EPUB reference; nothing for another media type. The picture is the run `InsightRun::Preview`
  (`runs.rs`, reply `ResourcePreview`: encoded bytes for `World::image_from_bytes`), kept in a signal of the
  part's own (a run without an owner is forgotten 64 turns after its end) and forgotten with its rows.
- The adapter (`crates/next/src/adapter/insight.rs`, `PreviewResource`, one of the runs' previews: four at a
  time) makes it on a blocking thread: an image's own file (hash checked, cut to its region), a video's
  frame (`lince_resources::video::preview`, 512 × 288) or a document's excerpt (`lince_document`, 512 px),
  as a PNG. `lince-next` now depends on `lince-resources` (`Cargo.lock` gets the line at the first build).
- Shown under a Record source card's resource (`source_card.rs`), and offered to other tools as
  `lince_tool_hosts::SourcePreview` (`(world, parent, resource json)`, installed in
  `crates/next/src/insight.rs`): **the Video Castle's poster and the embedded media card (codex's) look it up
  there; neither does yet.**

## Waits on the backend

- A reference from a remote Organ's Record opens through the local Cell (SV8): the adapter has no
  Organ sessions.
- Nothing else: the information service, the update commands, the sync overview, its policy, the
  source commands and the inspection of a Record are all used as they are.

## Build

```
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-insight CARGO_BUILD_JOBS=2 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh records check -p lince-tools-insight --all-targets
nix develop .#interface -c env RUSTC_WORKSPACE_WRAPPER=$PWD/.agents/reports/interface-architecture/tools/lince-rustc-wrapper.sh \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh records check -p lince-next --bins --tests
```

## Known weak points (never run)

- **The restart has never run** (`crates/next/src/insight.rs`): `work_saved` reads Content's
  fields, pending changes and text sessions; `start_again` replaces the process (`exec`) after
  `window::run` has stopped the Stage, Content, the adapter and the Cell and closed the journal.
  It ends a windowed run's hold early through the session's end channel; whether every thread
  has let go of what the new process needs (the instance lock, the display) is unproven.
- The influence report asks Dynamics once per change it can hear; a card that moved (reach,
  boundary) is evaluated again only at "Evaluate again". Each ask wakes the subject's world for
  a step.
- Hover follows `ShellEvent::Tooltip` only: an element with no control that has help text is
  never hovered.
- The source card keeps its state in its build scope: a card rebuilt asks again.
- `rows::hold` relies on the edit panel building a page inside a scope that is disposed when the
  tab changes (EL-11); if a host builds a page outside such a scope the query stays open.
- The Source view's list is measured (`estimate` 26 px a row); long bodies rely on the list
  measuring a built row.
- `outline::link_label` and `bare` work on plain text; the old ones parsed the address with
  `lince-resources` (percent-encoding and odd addresses may read differently).
- Inspection reads an element's wiring only if its rows are built (an element off screen lists
  nothing).
