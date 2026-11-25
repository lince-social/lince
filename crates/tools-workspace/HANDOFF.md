# Hand-off: `lince-tools-workspace`

Tools that act on the workspace, as ordinary elements on the content core (`05u` #38): the edit
panel, the toolbar and its corner mark, the Operation palette, the deletion confirmation, tooltips,
the shortcut editor, the tutorial's card and Overview. Owned by the Elements workstream (guard name
`elements`). Parity lists: `PARITY.md`; decisions: `DECISIONS.md` (EL-01…EL-33, also for
`lince-controls`).

## State (2026-11-24)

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
`Mode`, `DeleteRequest` and `Tooltip` arrive through `on_shell`, the palette's and Overview's
commands through `on_command`. The workspace's state the Program owns (workspaces, trash, settings,
selection, store catalogue, licences, command table, bindings, lesson, Overview's items) is
`model::Model`; what the user does leaves as `model::Op`.

Default elements: `Workspace::defaults()` lists each element a new workspace starts with, its title,
layer, visibility (`Show::{Always, EditMode, OnRequest, RevealedBy(kind, ms)}`) and placement:
`Placement::Pin { pin: ScreenPin, size }` (the toolbar and its 22 × 22 corner mark at the
bottom-left, `BOTTOM_LEFT`), `Placement::Fill(CoverRect)` (the edit panel and the palette in the
usable rectangle, the dialog, Overview and the tutorial over the output) or `Placement::Popup`
(the tooltip). The Program seeds them into the scene as ordinary placements the user can remove,
move and restyle; `Workspace::apply` applies one with Content's element requests (applied, not
saved: EL-30).

### Measured

Being measured under the lock (`scripts/measure.sh`); the figures land here with their conditions.

## API

```rust
let ws = Workspace::install(&mut c.w, Env { zones, catalogue_sub });
for d in Workspace::defaults() { /* seed d.kind, d.title, d.placement, d.layer, d.show as a scene placement */ }
ws.declare(&mut c.w, item, kind, title);   // Kind::{Toolbar, CornerMark, EditPanel, Palette, DeleteDialog,
                                           //   Tooltip, Tutorial, Overview { monitor }}
ws.apply(&mut c.w, item, &default)         // pin / fill / layer / visibility / reveal, not saved
let m = ws.model();  m.workspaces / settings / … are signals the Program sets;  m.take_ops() -> Vec<Op>
lince_controls::screen::take() -> Vec<Request>   // Camera and Highlight, until the Stage takes them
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
  composed while idle before, with the panel open and after. Its second test, the toggle pressed
  through the open panel, is ignored until the Stage lets presses reach an interface element's
  controls in edit mode (below).
- `examples/measure.rs` and `scripts/measure.sh`: Content time per event (median, p10–p90) and the
  computations each event re-ran, for every element. Build it with
  `cargo-guarded.sh elements build -p lince-tools-workspace --profile fast --example measure`,
  then `crates/tools-workspace/scripts/measure.sh <out-dir>`: it takes the measuring lock, waits for
  quiet, runs three times with the ambient conditions, and releases the lock.

## Open issues

- In edit mode the real Stage moves (or resizes) any element a left press lands on
  (`lince_stage::input::gesture::decide`, `05d` §3, written when the panel was chrome): the edit
  panel's tabs and settings and the toolbar's "Done editing" never get the press, so on the real
  Stage the panel cannot be used yet (reported with two possible rules: pinned elements take
  presses as content in both modes and move with Mod+drag, or a press on a pinned element's control
  reaches it in edit mode). The double does not model edit-mode gestures, so its tests pass;
  `null_stage.rs`'s second test checks the real path once the rule lands.
- The toolbar's box is 760 px wide: on outputs narrower than that its later controls are off the
  screen (the Edit toggle and the first controls stay). A pinned element cannot ask for its natural
  size yet.
- The shortcut editor builds a row for every command shown (kept by id); a virtual list inside the
  panel's scrolling page waits for nested scroll views on the Stage (EL-24).

## Next steps

1. When the Stage's edit-mode rule for interface elements lands: un-ignore
   `done_editing_takes_a_press_through_the_edit_panels_transparent_area`.
2. The Program: seed `Workspace::defaults()` into a new workspace's scene, translate
   `screen::take()` and `m.take_ops()`, give the model its data, and supply the command table
   (EL-25).
3. The Stage: value dragging, tooltip events, `Camera`, `Highlight`, Overview's previews.
4. Remaining parity (DECISIONS.md, "What remains").
