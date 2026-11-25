# Hand-off: `lince-tools-workspace`

Tools that act on the workspace, as ordinary elements on the content core (`05u` #38): the edit
panel, the toolbar and its corner mark, the Operation palette, the deletion confirmation, tooltips,
the shortcut editor, the tutorial's card and Overview. Owned by the Elements workstream (guard name
`elements`). Parity lists: `PARITY.md`; decisions: `DECISIONS.md` (EL-01…EL-28, also for
`lince-controls`).

## State

| Tool | Module | Parity | Status |
| --- | --- | --- | --- |
| Edit panel | `edit.rs` | EM | frame, tabs, General, Workspaces, Sand store, Shortcuts (the editor), Park and Licenses pages; default geometry = the owner's requirement (`edit_panel_usable_bounds`) |
| Toolbar, corner mark | `toolbar.rs` | CC, EM1 | Edit toggle, Tiling, Recenter, Bring here, zoom −/%/+ |
| Palette | `palette.rs` | OP | catalogue subscription, `@`/`/` suggestions, Enter, completion, receipts |
| Deletion dialog | `confirm.rs` | CF | modal, dimmed, Cancel first, Escape, settings honoured |
| Tooltip | `tooltip.rs` | TT | rows and the placement rule; shown by the Stage's tooltip events |
| Shortcut editor | `shortcuts.rs`, `keys.rs` | SK | draft, capture, rules, conflicts, Mod, search, affected filter, save |
| Tutorial card | `tutorial.rs` | TU | card over the Program's lesson; highlight requested from the Stage |
| Overview | `overview.rs` | OV | frame, cards, item buttons, keyboard; previews wait for the Stage's views |

The workspace's state the Program owns (workspaces, trash, settings, selection, store catalogue,
licences, command table, bindings, lesson, Overview's items) is `model::Model`; what the user does
leaves as `model::Op`.

## API

```rust
let ws = lince_tools_workspace::install(&mut c.w, Env { zones, catalogue_sub });
for d in Workspace::defaults() { /* seed d.kind, d.title, d.placement (Pin | Fill | Popup), d.layer, d.show as a scene placement */ }
ws.declare(&mut c.w, item, kind, title);              // Kind::{Toolbar, CornerMark, EditPanel, Palette,
                                                      //  DeleteDialog, Tooltip, Tutorial, Overview { monitor }}
let m = ws.model();  m.workspaces / settings / … are signals the Program sets;  m.take_ops() -> Vec<Op>
lince_controls::screen::take() -> Vec<Request>        // translate into ShellRequest (interim)
ws.set_edit_mode(w, on)                               // ShellEvent::Mode
ws.open_palette(w, item); ws.open_overview(w, item)   // the OPEN_OPERATION / OPEN_OVERVIEW commands
ws.request_delete(w, dialog_item, items)              // ShellEvent::DeleteRequest
ws.tooltip(w, tooltip_item, Some((node, text, anchored)) | None)   // ShellEvent::Tooltip
ws.capture_key(w, keys::Chord)                        // keys the Stage captured for the editor
ws.highlight(&w, Some(node) | None)                   // the tutorial's cut-out
```

## Build, test, measure

```
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-elements CARGO_BUILD_JOBS=1 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh elements test -p lince-tools-workspace
```

- `tests/edit_panel.rs` (the requirement and EM lines), `palette.rs`, `dialogs.rs` (CF, TT),
  `shortcuts.rs`, `overlays.rs` (TU, OV): the test protocol on the stage double; `tests/common`
  plays the Program's seeding and the Stage's pinned placements, popups, modals and capture.
- `tests/null_stage.rs`: the toolbar pinned to the screen on the real Stage's null host (an overlay
  view), a real click into its Edit toggle, and no frames while idle.
- `examples/measure.rs`: Content time per event and computations per event (edit mode entered, tab
  switches, dropdown, slider, hex colour, palette key over 1,000 Records, palette opened). Measure
  under the lock: write `target/.measuring.lock`, `tools/wait-quiet.sh elements`, three runs,
  median and spread, with load average, top CPU users, GPU busy share, frequencies and package
  temperature; label figures as taken under the owner's desktop load.

## Uncommitted

See `git status crates/tools-workspace` at hand-off time; this file lists what the last commit
left out.

## Next steps

1. When Content commits its `World` methods (EL-03): register the commands with `w.on_command`
   (`OPEN_OPERATION`, `OPEN_OVERVIEW`, `DELETE_SELECTION`, `TUTORIAL_RELEASE`) and the shell events
   with `w.on_shell` (Mode, Tooltip, DeleteRequest, PopupDismissed) in `install`; push the requests
   with `w.cover/set_visible/reveal/dismiss/modal/capture_keys/set_edit_mode`; ids from
   `w.alloc_item`; key handlers with modifiers for the shortcut editor's capture.
2. The Program: seed `Workspace::defaults()` into a new workspace's scene, translate
   `screen::take()` and `m.take_ops()`, give the model its data, and supply the command table
   (EL-25).
3. The Stage: value dragging, `Reveal`, tooltip events, `Camera`, `Highlight`, Overview's previews.
4. Remaining parity (DECISIONS.md, "What remains").
