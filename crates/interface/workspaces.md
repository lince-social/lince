# Workspaces in Lingua

In a local Sync Castle, choose **Review a .lingua workspace** and select the [reading desk](../nucleus/examples/Workspace.lingua). Check the items and inputs, then choose **Create private copy**. Move the blue Notes button, edit its note and switch the workspace theme from `"night"` to `"day"`. The button keeps its local link. The browser slot waits for a matching application. Copying a declaration never runs a launch command.

## Saving, reopening and resolving conflicts

Lince recovers the desktop from the native journal. A background worker saves each ordinary workspace under `workspaces/Workspace-<id>.lingua` in the desktop data folder. The header UID identifies the workspace independently of the filename. To rename the file to `Workspace1.lingua`, save first, move the unchanged file within that directory and wait for Lince to recognize the new name before editing it. Leave the internal UID intact. Keep one root per UID. The private `.accepted` directory holds the last accepted project and any custom filename.

The default is a checkpoint after one quiet second or ten seconds of continuous changes. In Sync Castle, choose a maximum interval between two and sixty seconds globally or for this workspace. You can also request earlier checkpoints after moves or on workspace switches. **Save workspace now** requests a checkpoint. **Open source** shows the file and its parts. **Review changes** compares the on-disk fields with the last accepted file. Camera navigation, pointer motion, live colors and incoming rows stay out of the file.

A workspace file may contain personal text, labels, application identifiers, visual settings and Record references. Protect this directory. Files there are reserved for workspace checkpoints. Keep ordinary Record file sync and template exports in separate folders.

Open the workspace and unlock the desktop for automatic edits. Lince compares the current file, last accepted version and live workspace. Independent changes can merge, including geometry, the title, colors, theme selection and selected component settings. Rules can be paused or tightened. Changes with potential Record effects require review. A conflicting, missing or malformed file pauses saving. The live scene stays available in the journal. Keep a separate copy of your external changes before resolving a conflict. Deleting a definition never deletes its workspace.

**Split file** writes local parts and publishes the manifest last. **Combine files** brings items back together when they fit. Lince splits projects automatically above 1,024 items or 192 KiB of serialized layout data, whichever comes first. The rendered text size can differ. Keep the part names and references intact. Old parts can remain after a successful replacement. The worker reuses verified generated parts on subsequent saves.

## Portable workspaces and temporary sessions

Choose **Review a workspace folder** to resolve a root and its sibling parts. A single-file grant cannot read siblings. A verified local file can open its existing workspace. An explicit copy gets fresh identities, remapped internal links and no inherited authority. The copy starts with physics off, automation paused and Area changes disarmed. A missing component can remain an inactive slot. Some changes require the original owner, device or assets.

Use **Export template** to replace local references with named inputs. Review note text and the description before exporting. Resolve the inputs against authorized local Records, saved Proteins and application IDs. The setup preview can select from at most 21 matching IDs per saved Protein. Commit checks the input data again. Normal parsing and recovery never evaluate setup expressions. Activation is atomic and bounded to 256 KiB and 256 operations. A large workspace can be checkpointed in parts even when it exceeds the copy budget.

Open the same template from a workspace created with setup and choose **Preview setup** to see which Record and saved Protein references would change. **Apply reviewed refresh** rechecks access and updates the reviewed bindings together. A private history of approved inputs protects local overrides and deleted items. Application matching, owner-managed slots, positions and other local settings stay as they are.

**New temporary workspace** keeps its layout, undo history and receipts in memory. Closing or discarding it drops those edits. **Keep workspace** first commits a durable copy. Other applications, explicit file edits and explicit Record actions still have their normal persistence. **Allow one Record change** enables one crossing for up to 30 seconds. Switching workspaces or locking cancels that approval.

## Record changes on a move

An Area can have a rule that changes a Record when a card enters or leaves. Drag the card directly to trigger a reviewed crossing. Lince checks the held card, active rules, overlapping Areas, permissions and current Record before accepting the move. If an automated move would cause a crossing without this review, Lince refuses it. A layout grant alone cannot edit a Record.

A local move saves its layout before submitting the corresponding Record change. If the Record changes in the meantime, the layout may be saved with the effect unresolved. On restart Lince checks the receipt and reports unresolved changes. Restoring or undoing a layout never repeats or reverses a Record edit. Review the Record separately. A shared workspace uses the host transaction for both the layout and its effects.

## Components and appearance

A definition contains a zero-quantity Lingua Record and one versioned `lince.workspace` Extension. Each item declares an ID, kind, schema, center and natural size in workspace units. Owners declare restorable fields and export rules. Lince writes only nondefault placement metadata. Leaving out a field such as the stacking layer restores its default. Commands, private drafts, authorizations, installed behavior revisions, cached query results and external asset bytes stay with their owners. A placement marked `requires_owner true` has omitted or unavailable state. The workspace file alone cannot restore those resources.

Set a square's `SandBackground` to `"#25508C"` or remove the token to inherit its color. Authored theme, workspace, item and part settings are distinct from the local profile. Changing a profile requires separate permission. A paint binding can supply a temporary value while authorized. Manual overrides pause the binding. Inspect its source, reset it or explicitly resume the binding. The live value never goes into the workspace file.

A reusable Castle can use the same Lingua schema for portable components. Full-fidelity owner-specific Castles retain their native representation. Castles recenter their contents and omit program windows. Use a workspace definition for the whole layout.

## Collaboration

Choose **Capture selected items** in Sync Castle. Review the draft, host and policy before **Validate publication**, which sends the proposed layout to the host. **Publish reviewed workspace** requires matching validation. Supported selections include plain notes, compatible groups and pins. Sharing static note background and border colors is optional. Private bindings, local program windows, drafts and automation authority never travel with the selection.

Use **Compare selected items** to prepare an update against the accepted host revision. The host checks the author, audience, Record access, proposed layout and any resulting effects. A pending proposal has no Record effects. Access is rechecked on review, replay and reconnect. A catalog Record can point to a workspace or template. Deleting the listing leaves the workspace intact. Local file changes never publish automatically.
