# Hand-off: `lince-tools-workspace`

Tools that act on the workspace, as ordinary elements on the content core (`05u` #38): the edit
panel, the toolbar and its corner mark, the Operation palette, the deletion confirmation, tooltips,
the shortcut editor, the tutorial's card, Overview and the interface's file picker (`05u` #40). Owned by the Elements workstream (guard name
`elements`). Parity lists: `PARITY.md`; decisions: `DECISIONS.md` (EL-01…EL-33, also for
`lince-controls`).

## State (2026-11-25, at 7f699ef9)

| Tool | Module | Parity | Status |
| --- | --- | --- | --- |
| Edit panel | `edit.rs` | EM | Delete in edit mode runs the Stage's `DELETE_SELECTION` (its root's keys, EL-38); frame, tabs, General (with the selection: named, "Delete selection", one item's actions), Workspaces, Sand store, Shortcuts (the editor), Park and Licenses pages; default geometry = the owner's requirement (`edit_panel_usable_bounds`); its frame is its body in edit mode (EDIT_BODY) |
| Toolbar, corner mark | `toolbar.rs` | CC, EM1 | Edit toggle, Tiling, Recenter, Bring here, zoom −/%/+, each with an anchored tooltip of its name (CC12); pinned at the bottom-left, revealed by the corner mark; their boxes are their bodies in edit mode only (EDIT_BODY, DS-38) |
| Palette | `palette.rs` | OP | catalogue subscription, `@`/`/` suggestions, the Stage's `/selection/delete`, Enter, completion, receipts; its field's help behind the tooltip setting (OP7) |
| Deletion dialog | `confirm.rs` | CF | modal, dimmed, Cancel first, Escape, settings honoured; asked by the Stage's `DELETE_SELECTION` (the Delete key, the panel's button, the palette) and by the store's Remove |
| Tooltip | `tooltip.rs` | TT | the Stage tells, the element shows (`World::show_tooltip`, sized to its paragraph), the Stage places and hides; Content hides with `World::hide_tooltip`; keyboard navigation shows tooltips (TT2) |
| Shortcut editor | `shortcuts.rs`, `keys.rs` | SK | draft, capture (real keys reach it: `keys::chord_of`), rules, conflicts, Mod, search, affected filter, save |
| Tutorial card | `tutorial.rs` | TU | card over the Program's lesson; the step's target found once by role and name on what is shown (TU13–TU15), its status line (TU22–TU24); the Stage's cut-out (`World::highlight`) over its laid-out region only then, followed when it moves (EL-40) |
| Overview | `overview.rs` | OV | frame, cards, item buttons, keyboard; previews wait for the Stage's views |
| File picker | `picker.rs` | `05u` #40 | made per request by the opener Content calls (`World::pick_file`); who asks and for what; places, folder, up, hidden files; a virtual list listed and sorted on a worker through the Program's `Folders`; "Open"/"Save" and the entries carry `Handlers::pick`; `file_picked` then `file_picker_closed`; Cancel/Escape cancel (EL-39) |

Everything goes through Content's committed methods: edit mode, visibility, modality and key
capture are asked with `World::set_edit_mode`, `set_visible`, `modal`, `dismiss`, `capture_keys`;
tooltips with `show_tooltip`; deleting the selection with `stage_command`; an element's body in
edit mode with `Handlers::edit_body`; value drags with `Handlers::value`;
the toolbar's camera actions with `World::camera(toolbar, op)` (the canvas under the screen it is
pinned to); `Mode`, `DeleteRequest`, `Tooltip`, `Selection` and `CanvasZoom` (the percentage, per
Stage workspace) arrive through `on_shell`, the palette's and Overview's commands through `on_command`.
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
Measured 2026-11-25 23:55 under the lock (`take-lock.sh`) at 7f699ef9. **Under load:** wait-quiet
found no quiet 30 s within 10 minutes (four `rustc` of other workstreams' builds running), so the
three runs were taken labelled: load average 11.6, package 91–94 °C, governor powersave. The
spread is wide; the fastest run is the near-quiet bound. Raw runs, ambient conditions and the
summary: `.agents/reports/interface-architecture/measurements/2026-11-25-elements/`. The figures
of 2026-11-24 (load 6.7–8.1, at f56d6ec6) are in the same directory's sibling
`2026-11-24-elements/`.

| Event | median of 3 runs | spread of the runs' medians | computations | 24 Nov |
| --- | --- | --- | --- | --- |
| enter edit mode (panel + General built) | 259.1 µs | 141.7–294.5 µs | 36 | 131.6 µs |
| enter edit mode again (rows kept 2 s) | 21.7 µs | 13.6–25.4 µs | 4 | 20.3 µs |
| leave edit mode | 17.5 µs | 10.5–19.9 µs | 4 | 11.0 µs |
| switch the panel's tab | 80.6 µs | 50.5–99.1 µs | 16 | 42.8 µs |
| the selection changes (panel open, 1 or 2 items) | 81.8 µs | 47.7–98.0 µs | 1 | new |
| one key in the shortcut search (100 commands) | 333.8 µs | 197.6–383.3 µs | 33 | 185.9 µs |
| ask to delete two items (dialog built) | 21.5 µs | 13.4–24.9 µs | 2 | 11.9 µs |
| cancel the deletion | 11.8 µs | 7.8–14.2 µs | 1 | 7.1 µs |
| show a tooltip (the Stage's hover, text kept) | 2.2 µs | 1.2–2.4 µs | 0 | new |
| hide a tooltip | 1.0 µs | 0.6–1.1 µs | 0 | 2.1 µs |
| open Overview (2 workspaces, 12 items, built) | 56.4 µs | 34.3–66.7 µs | 3 | 30.8 µs |
| the tutorial's card shows its next page | 55.9 µs | 35.4–63.4 µs | 1 | 32.9 µs |
| open a dropdown's menu (12 choices) | 74.9 µs | 61.7–85.0 µs | 0 | 49.6 µs |
| choose in an open menu | 90.7 µs | 53.4–101.3 µs | 2 | 53.5 µs |
| one slider step (key) | 23.3 µs | 14.1–26.0 µs | 3 | 18.0 µs |
| one step of the Stage's slider drag | 22.9 µs | 13.6–25.3 µs | 3 | new |
| a hex colour typed (picker closed) | 27.9 µs | 17.2–32.0 µs | 3 | 23.5 µs |
| open the colour picker (square, strip painted) | **75.3 µs** | 46.7–91.5 µs | 19 | **232.5 µs** |
| one step of the Stage's drag in the picker's square | 65.2 µs | 37.9–77.8 µs | 16 | new |
| close the colour picker | 4.0 µs | 2.7–4.5 µs | 0 | 2.7 µs |
| one answer typed into a question form | 20.6 µs | 12.2–22.7 µs | 0 | 13.6 µs |
| open the schedule editor | 82.3 µs | 50.9–99.1 µs | 2 | 49.6 µs |
| one key in the palette (1,000 Records) | 101.0 µs | 64.4–112.9 µs | 16 | 60.9 µs |
| open the palette | 7.8 µs | 4.6–8.7 µs | 1 | 4.1 µs |

Every event stays far inside a frame even under load. The colour picker's opening fell from
232.5 µs to 46.7 µs in the near-quiet run (75.3 µs median under load): the 16 × 12 + 24 cells
are gone. A step of the Stage's drag costs Content 13.6 µs on a slider and 37.9 µs in the
picker's square (the hex text, four channel sliders, the swatch and the ring follow); the thumb
itself moves on the Stage in the frame the pointer moves, with no Content time. The near-quiet
run's other figures are within about 25 % of 24 Nov's (some lower), under a heavier load (11.6
against 6.7–8.1); the medians of three track the load. No frames while idle: both crates'
`null_stage.rs` assert that the real Stage composes nothing at rest at every step, including
the new edit-body test. The computations per change are bounded in `tests/costs.rs` (EL-31):
tooltip show and hide went from 1 and 1 to 0 and 0 (the text is kept while hidden).

## API

```rust
let ws = Workspace::install(&mut c.w, Env { zones, catalogue_sub, folders });   // folders: Option<Arc<dyn picker::Folders>>
// install registers the file picker's opener with Content (World::set_file_picker)
ws.open_picker(w, &PickerAsk { requester, name, mode, scope }) -> Option<ItemId>   // what Content's pick_file calls
for d in Workspace::defaults() { /* seed d.kind, d.title, d.placement, d.layer, d.show as a scene placement */ }
ws.declare(&mut c.w, item, kind, title, workspace);   // Kind::{Toolbar, CornerMark, EditPanel, Palette, DeleteDialog,
                                           //   Tooltip, Tutorial, Overview { monitor }}
ws.apply(&mut c.w, item, &default)         // pin / fill / layer / visibility / reveal, not saved
let m = ws.model();  m.workspaces / settings / … are signals the Program sets;  m.take_ops() -> Vec<Op>
ws.open_palette(w, item); ws.open_overview(w, item); ws.request_delete(w, dialog, items)
ws.tooltip(w, tooltip_item, Some((node, text, anchored)) | None)   // as the Stage's hover; None hides
ws.tooltip_shown(w, tooltip_item) -> Option<NodeIdx>
ws.ask_delete(w, items)                    // the deletion dialog asks (CF1, CF2)
ws.track_target(w)                         // the tutorial step's target, at each turn's end (installed)
m.selection                                // the Stage's selection (ShellEvent::Selection), in order
ws.capture_key(w, keys::Chord)             // keys the Stage captured for the editor
ws.highlight(w, Some(node) | None)         // the tutorial's cut-out (World::highlight over region_of)
ws.set_edit_mode(w, on); ws.edit_mode(&w)  // what ShellEvent::Mode carries (install listens for it)
```

## For the Program: integration

The spec agreed through main on 26 November (item 4 of the Elements queue). Every type exists in
`lince_tools_workspace::model` (`ws.model()`); nothing here changes the tools. **The rule:** the
tools keep no copies. The Program sets each signal from its source and sets it again after it
applies an `Op` (`w.set` drops equal values, so re-setting is free); a change the Program refuses is
simply not re-set, and the panel keeps showing the old value.

**A. Signals the Program sets**

| Signal | Source | When |
| --- | --- | --- |
| `workspaces: Vec<WorkspaceRow>` | `elements::workspace_rows` | start (done), and after every workspace op |
| `trash: Vec<TrashRow { id, name, days_left }>` | trashed workspaces in the scene | start, after Trash/Restore, once a day |
| `settings: Settings` | see C | start, and after every `Op::Set` or Reload |
| `store: Vec<StoreKind>` | `store::catalogue()` | done |
| `placed: Vec<PlacedItem { item, name, size, has_text }>` | the open workspace's placements; names "{kind} {n}" (the edit panel's selection list and the store's "In this workspace" read them) | start, and after add/remove |
| `licences: Vec<Licence { name, author, text }>` | a static list generated at build | start |
| `command_table: Vec<CommandDef { id, name, scope, default, mouse }>` | the Program's command table (the product's 121 commands, EL-25) | start |
| `commands: Vec<CommandRow { path, label, binding, scope, unavailable }>` | that table plus `bindings` | start, after SaveBindings |
| `bindings: Bindings { mod_key, set }` | `interface.lingua` | start, after SaveBindings |
| `lesson: Option<Lesson>` | the lesson engine; `practice` (the practice workspace is shown: the cut-out and gating apply only then, TU15/TU28) and `samples` (TU26); `target` only while the step waits | per step |
| `overview_items: Vec<(workspace u32, OverviewItem { item, name, rect, focused })>` | the Stage's placements per workspace; `rect` in the workspace's preview space | when Overview opens |

Fed by the Stage through the tools' own listeners (nothing to do): `selection`, `zooms`, `edit`.

**B. Ops the Program carries out** (`model.take_ops()` in its turn-end hook; `DeleteItems`,
`RemoveItem` and `AddItem` are done)

- `Set(Setting)`: see C.
- `ReloadWorkspaceSettings`: read the workspace settings file again; an error goes to
  `settings.settings_error`.
- `CreateWorkspace`: a scene `AddWorkspace` named "Workspace {n}", seeded with the defaults
  (`elements::seed`), shown.
- `RenameWorkspace { id, name }`: the scene's name (at most 80 characters, already checked).
- `SwitchWorkspace(id)`: the output shows it. `OpenWorkspace { workspace, item }` (Overview): the
  same, then focus `item`.
- `TrashWorkspace(id)`: marked trashed in the scene (a setting holding the time), not deleted; it
  leaves `workspaces` and joins `trash`; the active workspace moves to another.
  `RestoreWorkspace(id)` unmarks it. Workspaces trashed longer than `retention_days` are purged at
  start.
- `EditText(item)`, `EditComponent(item)`, `SurfaceEffect(item)`: open those editors when they
  exist; ignored until then.
- `RunCommand(path)`: run the command as its binding would (the palette and the Stage share the
  paths, "/launch/terminal").
- `SaveBindings(b)`: write `interface.lingua` atomically, hand the Stage its bindings
  (`Stage::set_binding` per chord), set `bindings` and `commands` again; on failure keep the old
  ones and report it.
- `Tutorial(op)`: to the lesson engine (Next, Skip, Perform, Retry, Continue, Close, Keep, Discard,
  Mode).

**C. What each `Setting` means**

- `AlwaysControls(b)`: the toolbar placement's visibility in the scene, Always if `b`, else Reveal
  by the corner mark (`SetPlacement … Visibility`), undoable like any element change (`05u` #38).
- `Physics(b)`: the workspace's Dynamics on or off (a scene setting).
- `Tiling(b)`: the workspace's tiling (a scene setting; the Stage's arrangement).
- `Inspect(kind, b)`: the Stage's inspection overlays; may stay unapplied, but `settings.inspect`
  follows.
- `ShaderEffects`, `ReducedMotion`, `ShadowRadius`, `BlurRadius`, `FadeMs`: appearance, for the
  Stage; stored now.
- `ConfirmItems`, `ConfirmRecords`: the backend's deletion confirmation; `saving_deletion` while
  writing, `deletion_error` on failure (the dialog already honours `confirm_items`).
- `RetentionDays(d)`: the trash's retention.

**D. Also**

- `Env { folders: Some(Arc::new(folders::LocalFolders)), ..Env::default() }` at install: the file
  picker's listing (EL-39). `Workspace::install` already registers the picker's opener with
  Content, so `World::pick_file` works once `folders` is given.

**Open questions for the Program (answer through main):** is there a trash in `lince_scene`, or
should trashed workspaces use the settings mark above? Where does the command table live — a
Program module generating `CommandDef`s from the product's table, shared with the Stage's bindings,
is the suggestion.

## Build, test, measure

```
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-elements CARGO_BUILD_JOBS=1 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh elements test -p lince-tools-workspace
```

- `tests/edit_panel.rs` (the requirement and EM lines; the selection listed and deleted through
  the Stage), `palette.rs` (also `/selection/delete`), `dialogs.rs` (CF; TT: the Stage's tooltip
  flow, keyboard navigation, help behind the tooltip setting),
  `shortcuts.rs`, `overlays.rs` (TU, OV): the test protocol on the stage double; `tests/common`
  plays the Program's seeding (pins by `ScreenPin::place`, fills) and the Stage's popups, modals,
  visibility, edit mode and capture.
- `tests/costs.rs` (`05ah` step 6): the computations one palette key, edit-mode change, tab,
  search key, dialog and tooltip re-run, each under a bound, and the same over 10 and 1,000
  Records, 10 and 100 commands.
- `tests/null_stage.rs`, the real Stage on its null host (no GPU; its tests run one at a time, as
  each asserts that an idle screen composes nothing for 300 ms): the corner mark, toolbar and
  edit panel applied from `defaults()`; stage DS-38 (a press in the toolbar's gap reaches the
  card under it outside edit mode, and selects and moves the toolbar in edit mode, its toggle
  keeping its press); the toolbar revealed by hovering the corner, a real press
  into its Edit toggle, the panel filling the usable rectangle, the binding's way out, and nothing
  composed while idle before, with the panel open and after; and "Done editing" pressed through
  the open panel's transparent area (the edit-mode rule: a control keeps its press, DS-29).
- `examples/measure.rs` and `scripts/measure.sh`: Content time per event (median, p10–p90) and the
  computations each event re-ran, for every element. Build it with
  `cargo-guarded.sh elements build -p lince-tools-workspace --profile fast --example measure`,
  then `crates/tools-workspace/scripts/measure.sh <out-dir>`: it takes the measuring lock, waits for
  quiet, runs three times with the ambient conditions, and releases the lock.

## Remaining, in order

1. **The tutorial's gating and scrolling** (the cut-out is done, EL-40). Assisted's gating
   (TU26–TU28): every other control of the practice canvas disabled while the target is found
   once, lifted at once when it is missing or doubled — it needs a Stage request (presses, Tab
   order between elements) and Content's Tab order inside items. Bringing the target into view
   in scrolling panels (TU14) needs a Content request that scrolls a node's scroll ancestors
   (Content has `list_scroll_to` for lists only).
2. **The Program's integration** (`crates/next/src/elements.rs` already seeds, places and declares
   the defaults per workspace and carries out `Op::DeleteItems` and `Op::RemoveItem` through
   `World::on_turn_end`). Still to agree through main: feeding the model (workspaces, trash,
   settings, the store's catalogue, `placed` with the names the selection list shows, licences,
   the command table and the palette's `commands`, bindings, the lesson with its `target`,
   Overview's items); translating the other `Op`s (settings, workspaces, bindings, the tutorial's
   choices); the picker's `Folders` in `Env` (main routed it to the Program, 26 November). The
   store's Remove asks the deletion dialog (CF2), so `Op::RemoveItem` comes only from elsewhere.
3. **The picker's rest** (EL-39): a name field for a new file once the Backend grants create-only
   paths (queued for its next round; the row is there); a location field (a typed path); the
   folders last chosen kept across restarts; the gesture gate end to end on the real Stage's null
   host (Content's and the Stage's own tests cover their halves).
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
   Item controls inspector, the item action bar (its Delete runs the same `DELETE_SELECTION`), the
   Area drawing tools (the Stage's), the Customization, Information, Park and Areas pages (their
   own elements), EL-11 and EL-16.

`DECISIONS.md` ("What remains") keeps the same list against the decisions.
