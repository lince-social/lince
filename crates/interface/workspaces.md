# Local Lingua workspaces

In a local Sync Castle, choose **Review a .lingua workspace** and select the [reading desk](../nucleus/examples/Workspace.lingua). Check the listed items and Record references, then choose **Create private copy**. Lince creates a new workspace with new item IDs. Try moving the blue Notes button, editing its note and switching the theme from `"night"` to `"day"` in the new workspace file. The copy starts with physics off, rules paused and any Area disarmed. The browser slot waits for a matching window. A declaration cannot supply a launch command.

## Saving and editing

Lince keeps its native journal for recovery. In the desktop data folder it writes a local file under `workspaces/Workspace-<id>.lingua` for each ordinary workspace. The edit panel shows the save status and the **Save workspace now** button exposes the path. Sync Castle offers the same action, optional saving on switch, and a maximum interval of 2, 5, 10, 30 or 60 seconds during continuous edits. The default is 10 seconds. A quiet second also triggers saving.

The file is personal data. It can include note text, Record references, program identifiers and visual settings. Keep it private. Hosted publication and collaboration use their own review, permissions and revision history. Use the sharing controls to select what to publish.

Keep the header, IDs and extension namespace intact when editing a live file. Open the workspace and unlock the desktop for edits to take effect. The loader compares the file and the live workspace with the last accepted version. It can apply independent changes to positions, sizes, names, colors, theme selection and selected component settings. For example, change a square's `SandBackground` to `"#25508C"`. To inherit the color again, remove that token. File edits can reduce rule limits, pause rules or turn off physics.

For changes to text, wiring, membership or behavior, edit the live component or review a private copy. The loader pauses on unsupported edits, missing files, bad syntax and conflicting changes. Keep a separate copy of your edits, resolve the reported conflict and save again. Deleting a file never removes its workspace. The private `.accepted` directory holds recovery data.

## Scope and limits

- A declaration contains one zero-quantity Lingua header and a version 1 `lince.workspace` extension. Parsing it runs no scripts. Each item has a stable ID, kind, center and size in workspace units. Local links use IDs. Components define their own supported fields.
- **Split file** puts item lists into local Lingua parts. **Combine files** brings them back together when they fit. Large files split automatically. Do not rename individual parts. The manifest is published after its parts. Older parts may remain after combining.
- To copy a split project, place a copy of the manifest named `Workspace.lingua` and its referenced parts in a separate folder. Choose **Review a folder containing Workspace.lingua** in Sync Castle. Lince checks all referenced files together before creating the copy. The single-file picker cannot read sibling files. The combined sources, the resulting declaration and the expanded Canvas request each have a 256 KiB limit. The request can contain at most 256 operations.
- Some components need their original owner, active controls, private drafts, external resources or device permissions. Their local journal state remains authoritative. A placement marked `requires_owner true` needs its original owner to resolve omitted behavior, settings or private links. A file can also describe a placement that the copy operation cannot instantiate. Lince rejects an unsupported copy as a whole. A declaration alone is insufficient as a full desktop backup.

## Sharing a selection

In the Sync Castle workspace page, choose **Capture selected items** to fill a local draft. Inspect the draft, host and policy before choosing **Validate publication**, which sends the layout to the selected host. **Publish reviewed workspace** requires a matching validation. Later changes to the local file stay private.

Capture uses natural sizes and centers in a flat workspace. Plain single-area notes become hosted text. The draft excludes Sync Castle itself. Choose a smaller selection if an item needs a local program, grouping, custom styling, a visibility rule or other behavior the host cannot preserve. The host independently checks the supported components, Records, audience and permissions.
