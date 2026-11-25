# Hand-off: `lince-tools-workspace`

Tools that act on the workspace, as ordinary elements on the content core (`05u` #38): the edit
panel, the toolbar and its corner mark, the Operation palette, the deletion confirmation, tooltips,
the shortcut editor, the tutorial's card and Overview. Owned by the Elements workstream (guard name
`elements`). Parity lists: `PARITY.md`; decisions: `DECISIONS.md` (EL-01…EL-33, also for
`lince-controls`).

## State (2026-11-25, at 9d7a0331)

| Tool | Module | Parity | Status |
| --- | --- | --- | --- |
| Edit panel | `edit.rs` | EM | frame, tabs, General, Workspaces, Sand store, Shortcuts (the editor), Park and Licenses pages; default geometry = the owner's requirement (`edit_panel_usable_bounds`) |
| Toolbar, corner mark | `toolbar.rs` | CC, EM1 | Edit toggle, Tiling, Recenter, Bring here, zoom −/%/+; pinned at the bottom-left, revealed by the corner mark |
| Palette | `palette.rs` | OP | catalogue subscription, `@`/`/` suggestions, Enter, completion, receipts |
| Deletion dialog | `confirm.rs` | CF | modal, dimmed, Cancel first, Escape, settings honoured |
| Tooltip | `tooltip.rs` | TT | rows and the placement rule; shown on the Stage's tooltip events |
| Shortcut editor | `shortcuts.rs`, `keys.rs` | SK | draft, capture, rules, conflicts, Mod, search, affected filter, save |
| Tutorial card | `tutorial.rs` | TU | card over the Program's lesson; highlight requested from the Stage |
| Overview | `overview.rs` | OV | frame, cards, item buttons, keyboard; previews wait for the Stage's views |

Everything goes through Content's committed methods: edit mode, visibility, modality and key
capture are asked with `World::set_edit_mode`, `set_visible`, `modal`, `dismiss`, `capture_keys`;
the toolbar's camera actions with `World::camera(toolbar, op)` (the canvas under the screen it is
pinned to); `Mode`, `DeleteRequest`, `Tooltip` and `CanvasZoom` (the percentage, per Stage
workspace) arrive through `on_shell`, the palette's and Overview's commands through `on_command`.
Every declared element is built as soon as it is shown (`World::set_immediate`). The workspace's
state the Program owns (workspaces, trash, settings, selection, store catalogue, licences, command
table, bindings, lesson, Overview's items) is `model::Model`; what the user does leaves as
`model::Op`.

Default elements: `Workspace::defaults()` lists each element a new workspace starts with, its title,
layer, visibility (`Show::{Always, EditMode, OnRequest, RevealedBy(kind, ms)}`) and placement:
`Placement::Pin { pin: ScreenPin, size }` (the toolbar and its 22 × 22 corner mark at the
bottom-left, `BOTTOM_LEFT`), `Placement::Fill(CoverRect)` (the edit panel and the palette in the
usable rectangle, the dialog, Overview and the tutorial over the output) or `Placement::Popup`
(the tooltip). The Program seeds them into the scene as ordinary placements the user can remove,
move and restyle; `Workspace::apply` applies one with Content's element requests (applied, not
saved: EL-30).

### Measured

Content time per event on the stage double (`examples/measure.rs`, fast profile, 60 samples per
event; Content's handlers, turns and deferred units only), and the computations each event re-ran.
Measured 2026-11-24 23:03 under the lock at f56d6ec6, after `wait-quiet.sh` found 30 s with no
compile, on the reference machine under the owner's desktop load: load average 6.7–8.1, a
`.lince` process of the desktop session at 180–205 % CPU, package 98–100 °C, CPUs at 3.0–3.6 GHz
(powersave), GPU 2–3 % busy. Raw runs, ambient conditions and the summary:
`.agents/reports/interface-architecture/measurements/2026-11-24-elements/`.

| Event | Content time, median of 3 runs | spread of the runs' medians | p10–p90 (median run) | computations |
| --- | --- | --- | --- | --- |
| enter edit mode (panel + General built) | 131.6 µs | 124.7–147.5 µs | 119.0–212.6 µs | 35 |
| enter edit mode again (rows kept 2 s) | 20.3 µs | 14.0–24.0 µs | 10.5–25.5 µs | 3 |
| leave edit mode | 11.0 µs | 10.6–11.0 µs | 10.5–16.4 µs | 3 |
| switch the panel's tab | 42.8 µs | 41.6–65.1 µs | 28.3–118.7 µs | 15 |
| one key in the shortcut search (100 commands) | 185.9 µs | 180.8–186.7 µs | 75.3–215.6 µs | 33 |
| ask to delete two items (dialog built) | 11.9 µs | 11.1–19.9 µs | 11.5–14.9 µs | 1 |
| ask again (rows kept 2 s) | 6.8 µs | 6.1–11.6 µs | 6.7–7.2 µs | 1 |
| cancel the deletion | 7.1 µs | 6.6–7.1 µs | 7.0–7.2 µs | 1 |
| show a tooltip | 3.3 µs | 3.3–3.4 µs | 3.2–4.5 µs | 1 |
| hide a tooltip | 2.1 µs | 2.1–2.2 µs | 2.0–2.4 µs | 1 |
| open Overview (2 workspaces, 12 items, built) | 30.8 µs | 30.6–35.0 µs | 26.7–53.8 µs | 2 |
| open Overview again (rows kept 2 s) | 0.5 µs | 0.5–0.8 µs | 0.5–1.0 µs | 0 |
| close Overview (Escape) | 0.9 µs | 0.5–1.1 µs | 0.9–1.0 µs | 0 |
| the tutorial's card shows its next page | 32.9 µs | 31.3–36.1 µs | 31.7–61.3 µs | 1 |
| open a dropdown's menu (12 choices) | 49.6 µs | 44.7–68.6 µs | 42.0–75.6 µs | 0 |
| choose in an open menu | 53.5 µs | 53.4–72.6 µs | 51.3–91.6 µs | 2 |
| one slider step (key) | 18.0 µs | 17.2–23.5 µs | 17.4–25.0 µs | 3 |
| a hex colour typed (picker closed) | 23.5 µs | 19.6–32.1 µs | 19.4–38.9 µs | 3 |
| open the colour picker (square, strip painted) | 232.5 µs | 202.9–240.1 µs | 207.6–359.3 µs | 17 |
| close the colour picker | 2.7 µs | 2.6–2.7 µs | 2.5–2.9 µs | 0 |
| one answer typed into a question form | 13.6 µs | 12.6–13.6 µs | 13.0–21.7 µs | 0 |
| open the schedule editor | 49.6 µs | 46.6–79.0 µs | 47.3–62.8 µs | 2 |
| one key in the palette (1,000 Records) | 60.9 µs | 59.5–62.9 µs | 59.5–65.4 µs | 16 |
| open the palette | 4.1 µs | 4.1–4.3 µs | 3.9–4.5 µs | 1 |

Every event stays far inside a frame (the costliest: the colour picker's popup, about 350 interim
press cells until the Stage drags values; a search key that brings ten command rows back; the edit
panel built). Reopening within the 2 s rows are kept costs microseconds. No frames while idle:
both crates' `null_stage.rs` assert that the real Stage composes nothing at rest at every step
(the panel closed, open and closed again; a menu open, closed, reopened). The computations per
change are bounded in `tests/costs.rs` (EL-31).

## API

```rust
let ws = Workspace::install(&mut c.w, Env { zones, catalogue_sub });
for d in Workspace::defaults() { /* seed d.kind, d.title, d.placement, d.layer, d.show as a scene placement */ }
ws.declare(&mut c.w, item, kind, title, workspace);   // Kind::{Toolbar, CornerMark, EditPanel, Palette, DeleteDialog,
                                           //   Tooltip, Tutorial, Overview { monitor }}
ws.apply(&mut c.w, item, &default)         // pin / fill / layer / visibility / reveal, not saved
let m = ws.model();  m.workspaces / settings / … are signals the Program sets;  m.take_ops() -> Vec<Op>
lince_controls::screen::take() -> Vec<Request>   // Highlight, until the Stage takes it
ws.open_palette(w, item); ws.open_overview(w, item); ws.request_delete(w, dialog, items)
ws.tooltip(w, tooltip_item, Some((node, text, anchored)) | None)
ws.capture_key(w, keys::Chord)             // keys the Stage captured for the editor
ws.highlight(&w, Some(node) | None)        // the tutorial's cut-out
ws.set_edit_mode(w, on); ws.edit_mode(&w)  // what ShellEvent::Mode carries (install listens for it)
```

## Build, test, measure

```
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-elements CARGO_BUILD_JOBS=1 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh elements test -p lince-tools-workspace
```

- `tests/edit_panel.rs` (the requirement and EM lines), `palette.rs`, `dialogs.rs` (CF, TT),
  `shortcuts.rs`, `overlays.rs` (TU, OV): the test protocol on the stage double; `tests/common`
  plays the Program's seeding (pins by `ScreenPin::place`, fills) and the Stage's popups, modals,
  visibility, edit mode and capture.
- `tests/costs.rs` (`05ah` step 6): the computations one palette key, edit-mode change, tab,
  search key, dialog and tooltip re-run, each under a bound, and the same over 10 and 1,000
  Records, 10 and 100 commands.
- `tests/null_stage.rs`, the real Stage on its null host (no GPU): the corner mark, toolbar and
  edit panel applied from `defaults()`; the toolbar revealed by hovering the corner, a real press
  into its Edit toggle, the panel filling the usable rectangle, the binding's way out, and nothing
  composed while idle before, with the panel open and after; and "Done editing" pressed through
  the open panel's transparent area (the edit-mode rule: a control keeps its press, DS-29).
- `examples/measure.rs` and `scripts/measure.sh`: Content time per event (median, p10–p90) and the
  computations each event re-ran, for every element. Build it with
  `cargo-guarded.sh elements build -p lince-tools-workspace --profile fast --example measure`,
  then `crates/tools-workspace/scripts/measure.sh <out-dir>`: it takes the measuring lock, waits for
  quiet, runs three times with the ambient conditions, and releases the lock.

## Remaining, in order

1. **The tutorial's targets** (TU13–TU15, TU23–TU28). Resolving a step's target to exactly one
   control (missing or doubled releases interaction with the status lines TU23 and TU24); the
   cut-out over it through the Stage once it takes a highlight request (`ws.highlight` queues
   `screen::Request::Highlight` today), following the target through pans and drags and clipped
   to scrolling panels; Assisted's gating of every other control (with the Stage and Content).
2. **The Program's integration.** Seed `Workspace::defaults()` into each new workspace's scene and
   `declare` each element with its Stage workspace; translate `m.take_ops()`; feed the model
   (workspaces, trash, settings, store catalogue, licences, the command table of EL-25, bindings,
   lesson, Overview's items); pass `screen::take()`'s `Highlight` on until the Stage takes it.
3. **Tooltips on the Stage's tooltip events** (TT): dwell and keyboard focus from the Stage; the
   info marks of the tooltip setting (TT5–TT8).
4. **Overview's previews** (EL-27): views of workspaces drawn into an element's rectangle; dragging
   an item to another workspace, edge scrolling, file hover and four-finger gestures (the Stage's);
   the settings section (OV43–OV48).
5. **The toolbar on narrow outputs.** Its box is 760 px wide, so below that the controls after the
   first few are off the screen (the Edit toggle stays): a pinned element asking for its natural
   size, or the row wrapping inside a fill.
6. **The shortcut editor.** A virtual list inside the panel's scrolling page (EL-24; today a row
   per command shown, kept by id) once nested scroll views are tested on the Stage; the review
   against the file (SK80–SK90), the window-layout dialog (SK91–SK100), mouse-button capture
   (SK42–SK44), the interaction reference (SK9).
7. **The edit panel's other pages.** The scene document, the text page, the canvas colours, the
   Item controls inspector, the item action bar, the Area drawing tools (the Stage's), the
   Customization, Information, Park and Areas pages (their own elements), EL-11 and EL-16.

`DECISIONS.md` ("What remains") keeps the same list against the decisions.
