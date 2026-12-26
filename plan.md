# Workspaces in Lingua

Design proposal · Based on the code at `c0205a80f`

**Give every persistent workspace an editable Lingua document. Keep native scene operations for interaction and recovery. Use a Record to describe and link to a workspace, and keep the host in charge of collaboration.**

The test of this design is a round trip. Arrange a workspace visually, change one setting through Fiote, edit a position in a text editor and reopen it. The same components should still be there, with the same content and relationships. Publishing that workspace should show exactly what another person can receive and do.

| Question | Authority |
|---|---|
| What can I recreate from this project? | The Lingua definition and the resources it references |
| What is the latest accepted local edit? | The native scene and its recovery journal, including changes since the last file write |
| What can other people see and change? | The host's accepted revision and current permissions |

## What sharing does today

[Sync Castle](crates/sync/src/workspace.rs) can connect to a local or remote Organ, list workspaces, capture the current canvas, validate a layout and policy, and publish. The [replica editor](crates/sync/src/workspace/replica.rs) presents a scaled view and prepares changes. The [adapter](crates/interface/src/adapter/sync/workspace.rs) refreshes the default filtered view on changes or a five-second timer. Full remote views use a subscription. This is collaboration on a hosted layout. A guest does not automatically get a running copy of the desktop.

- The [host](crates/engine/src/workspace_sync.rs) stores a separate `workspace_…` identity, revision, JSON layout and policy in [SQLite](crates/store/migrations/0001_init.sql#L3063). The host tracks proposals, history and receipts. Participants can keep drafts locally. Independent edits can merge. Sensitive changes can require review. The host checks the original actor's rights, the workspace's permission ceiling and access to referenced Records. An exact view requires read access to every exposed Record. The separate filtered view omits inaccessible elements and Area recipes.
- [Capture](crates/interface/src/adapter/sync/workspace.rs#L522) rejects grouping, pins and several spatial properties. The [host adapters](crates/engine/src/workspace_sync/adapters.rs) accept a limited set of text, Record, Area, button and composition forms. The layout is bounded to 256 elements including nested parts, 256 exposed Records and 256 KiB. There is no general host adapter for Todo, IDE or external programs.
- A hosted layout can reference a [live model document](crates/interface/src/scene_doc/network/host.rs) with its own storage and session, governed by [workspace admission](crates/engine/src/workspace_sync/document.rs). [Sharing a window in a call](crates/workspace/src/shared_windows.rs) is another separate action. Preserve both boundaries.

**The main obstacle to sharing is the gap between what the desktop can restore and what the host can represent and authorize.** Changing the file syntax alone leaves that gap intact.

## Where a Record helps

| Choice | Benefit | Cost and decision |
|---|---|---|
| Store the entire live workspace in an ordinary Organ Record | Existing search, links and replication | Routine moves become Record edits. Generic replication can expose hidden fields. Whole-layout conflicts compete with the host's per-change history. Reject. |
| Use Lingua only to create a workspace once | Easy to distribute and reproduce | Visual edits and Fiote changes drift away from the file. Offer this as **Make a copy**. |
| Keep a local Lingua definition and optionally publish a catalog Record | Offline editing, reproducible copies, discovery through Trails, assertions and Protein | Requires stable identities, a file synchronizer and explicit publication. Choose this. |

Use a normal Lingua Record header and a reserved `lince.workspace` Extension in the file. The Record UID identifies the definition. Opening a desktop must work before login and without inserting anything into an Organ. A person can separately publish a catalog Record with a title, description, tags and an authorized template reference or host and workspace ID. Give it its own Record UID. Check access again when following the link. Editing or deleting the listing changes only the listing.

Keep a private mapping from definition UID and item ID to native scene IDs, and separately to any hosted placement IDs and last accepted host revision. Renaming a file or moving a component between files preserves identity. Opening the same definition twice focuses the existing instance. A copy gets fresh identities, remaps internal references and retains external Record references. It inherits no publishing rights or local grants.

## What belongs in each file

Use the [Lingua parser](crates/lingua/src/lib.rs) and [Extension projection](crates/lingua/src/extension.rs) for editable declarations. Define a typed workspace schema alongside the [canvas types](crates/nucleus/src/canvas.rs). Parse each changed source once, then share the validated result across consumers. Keep the grammar independent of component kinds. Each domain still owns its validation. Keep operational data in the store that can recover or protect it.

| Existing owner | Destination and decision |
|---|---|
| [Scene](crates/scene/src/model.rs) and [component settings](crates/interface/src/saving.rs) | `workspaces/Workspace1.lingua` by default. Include title, components, links, natural geometry, stacking, groups, pins, visibility, tiling, Areas, rooms, portals, materials, lighting, named views, workspace background, theme overrides and durable component fields. |
| [`workspaces/<pid>/workspace.toml`](crates/interface/src/workspace/config.rs) | Move physics and rule settings into the workspace declaration. Retire the separate reader and duplicate physics setting once round trips pass. Enforce runtime limits even for hand edits. |
| [`interface.lingua`](crates/interface/src/commands.rs#L1406) and [interface preferences](crates/interface/src/workspace/interface.rs) | Keep one user profile for shortcuts, input, opening rules and layout defaults. Consolidate global theme and appearance preferences here. Workspace overrides travel with the file. A workspace cannot change the profile. |
| [`custom-castles/*.castle`](crates/interface/src/castles.rs) | Use the same component and relationship schema for reusable Lingua fragments. Preserve dependency capture and ID remapping. Insert a copy by default. Keep full workspace capture separate since Castle capture recenters items, clears room membership and drops programs. |
| [`scene/journal-*.log` and `snapshot-*.scene`](crates/journal/src/storage.rs) | Retain native recovery. Keep the accepted file baseline, undo bookkeeping, output history, trash, last viewport and focus local. Explicitly saved views belong in Lingua. Do not rewrite the file during ordinary navigation. |
| [`park.json`](crates/interface/src/desktop.rs), [picker history](crates/interface/src/folders.rs), [thread drafts](crates/interface/src/drafts.rs), [IDE drafts](crates/interface/src/adapter/ide.rs) | Keep device commands, capabilities, private paths and recovery text local. A later private `park.lingua` can reuse the parser under the desktop's own validation and permissions. A workspace must never configure startup commands. |
| [Assets](crates/interface/src/world3d.rs), source files, media, [model documents](crates/store/src/workspace_scene.rs), Record data and hosted policy | Store typed references and required inputs in Lingua. Resolve them through their owners. Exclude payloads, query results, credentials, permission tokens, live connections and rendering resources. |

A local file can contain personal content, including the actual text of a standalone note. Show that explicitly when copying or exporting. **Export template** produces a reviewed copy with local bindings replaced by inputs. **Publish** creates a hosted layout under its own policy. Neither occurs during autosave.

## A definition people and Fiote can read

This example uses existing Lingua syntax. The proposed fields need workspace-specific validation and runtime support.

```lingua
Project desk (@project-desk: 0) { r_8C7KHNCDGDCPJB0B0M9WXCX1RM
Keep the task list and reference window side by side.
} r_8C7KHNCDGDCPJB0B0M9WXCX1RM

Extension @project-desk "lince.workspace" {
    version 1
    physics false
    inputs {
        tasks {
            type "protein"
        }
    }
    items [{
        id "queue"
        kind "todo"
        center [280 320]
        size [500 580]
        config {
            show_ids false
        }
        bindings {
            protein {
                input "tasks"
            }
        }
    } {
        id "calendar"
        kind "calendar"
        center [820 320]
        size [520 580]
        state {
            year 2026
            month 12
        }
    } {
        id "reference"
        kind "program"
        center [1550 320]
        size [880 580]
        config {
            app_id "firefox"
            restore "match"
        }
    }]
}
```

Use stable, readable IDs scoped to the definition. Keep labels editable independently. Define `center` in canvas units and `size` as unconstrained width and height. Store tile constraints separately. Specify the spatial coordinate system, precision, pin anchors and stacking order once for every adapter.

Check two geometry risks early. The [replica draws from a corner](crates/sync/src/workspace/replica.rs) while [Area containment uses centers](crates/engine/src/workspace_sync/effects.rs). Also, [new placements](crates/scene/src/model.rs) default to positive depth. The [canvas snapshot](crates/interface/src/canvas_host/snapshot.rs) exposes positive depth and capture rejects non-default spatial data. Test a plain 2D placement through capture, validation and display before promising that it will publish.

## One contract for every component

Build on the [component registry](crates/interface/src/store.rs), [canvas factories](crates/interface/src/canvas_host/factories.rs) and [setting changes](crates/interface/src/saving.rs). Today's public canvas projection is incomplete by design. For example, [Todo](crates/interface/src/component_settings.rs) also saves an unfinished task, and the [IDE](crates/interface/src/ide.rs) remembers roots, tabs and tool commands. Dumping the projection loses state. Dumping every scene setting leaks private data.

Require each kind, including built-ins, managed controls, compositions and program slots, to register a versioned description and a native adapter. A stateless component declares that explicitly. Generate the editor controls, Lingua diagnostics and Fiote field descriptions from this contract.

| Section | How it behaves | Examples |
|---|---|---|
| `config` | Editable persistent choices. An omitted value uses the versioned default. | Show IDs, document zoom, Area shape, style |
| `state` | Restorable values that can also be set in the file. Update on a committed user change. | Note text, calendar month, drawing reference, selected tab by logical ID |
| `bindings` | Typed references or subscriptions. Rebind when the reference changes. | Record UID and Organ, saved Protein, target item, asset or document |
| Local state | Restore privately when permitted. Represent required local resources as named inputs in the definition. | File grant mapping, tool command, unsent task draft, machine-specific app selection |
| Derived or transient state | Recompute or discard. | Protein rows, generated Area members, cursor, live surface, animation frame |

For every field specify the type, bounds, default, meaning of reset, ownership, change event, permitted readers and writers, and eligibility for template export and hosting. Default new fields to private until classified. Require explicit adapters for nested objects, lists, references and large resources. Decode existing embedded JSON once into typed values. Never ask authors to edit escaped JSON or raw scene keys. Preserve exact numbers and IDs across round trips.

Each adapter must capture changes, validate input, create or patch the native component, enumerate and remap references, and explain any required restart or missing dependency. Apply geometry without rebuilding the component. A changed query replaces its subscription. A missing resource leaves a visible slot with a rebind action. Preserve unknown kinds and newer versions as inert entries without discarding their original fields. Invalid known values produce a diagnostic with file, item and field.

A field has one owner at a time. A setup value seeds a new instance once. A saved value follows accepted edits from either the file or the UI. A bound value follows its source and can be overridden only by explicitly changing or removing the binding. Reject declarations that assign both a saved value and a live binding to the same field.

For external programs, extend [saved window matching](crates/interface/src/programs.rs#L57). Default to waiting for a matching application. Disambiguate multiple windows with a local slot assignment. Keep unmatched slots on unsupported platforms. Launch only through a locally approved association. A program owns its internal session. Moving its slot grants no capture, input or remote control.

## Saving and synchronization

**Persistent** is the default. The local file is automatic and requires no Sync Castle setup. The native journal already provides persistence independently of any file mirror. A delayed or failed Lingua write must never turn a workspace into a temporary one.

**Temporary** is an explicit choice at creation. Give it a separate in-memory scene and undo history. Keep its operations out of the desktop journal, snapshots, workspace list on disk, output history, file workers and backups. Route component recovery through the same lifetime or flag components that cannot honor it. Closing discards the layout. **Keep workspace** validates and commits a durable copy before discarding the temporary one. Explicit edits to real Records, files or external applications still have their normal effects. Use an isolated practice Cell for disposable data.

### One edit path

1. The visual editor, Lingua loader, Fiote and setup scripts all produce typed changes keyed by stable IDs. Validate the complete change against the component registry, references, permissions and current revision. Reuse [canvas planning](crates/interface/src/canvas_host/apply.rs) and the [version-checked commit](crates/journal/src/service.rs). Group a logical edit for undo. Reject stale input before mutation.
2. Keep rendering and gestures native. Record completed changes through the normal scene path. Track affected workspaces, items and fields from accepted operations, including undo and redo. A move between workspaces dirties both. Avoid adding a second per-turn scan to the existing component saver.
3. At a checkpoint, take a consistent view of the dirty fields and their journal sequence. Wait for the relevant durability acknowledgement before writing the file. A background worker updates the affected declarations, validates the result, compares the expected file contents, syncs a private temporary file, atomically replaces the destination, syncs the parent directory where supported and records the accepted baseline. Preserve unrelated text and authored ordering. A newer edit remains dirty.
4. On restart, recover the [native journal](crates/journal/src/recover.rs) first. An unchanged file must never overwrite newer recovered edits. A file alone can reconstruct the declared workspace on a fresh installation after resolving inputs. Keep the last accepted definition, source fingerprint and covered sequence through journal compaction so a crash between replacement and acknowledgement is recoverable.

### Defaults and Sync Castle

Add **Workspace files** beside the existing [directory sync](crates/sync/src/directory.rs) and shared workspace controls. Run the worker even when the Castle is closed.

- Save after **one second of quiet**. During continuous edits, start a write at least **every ten seconds** while committed changes are pending. Schedule on placement, release after move or resize, component commit, settled text edits, layout change, binding change, undo or redo. Skip unchanged output. Never write an idle heartbeat.
- Request an immediate checkpoint on creation, explicit save, clean close and before export. On shutdown, flush the journal and bound the file wait. If a file is still pending, retry on recovery. A failed journal flush must be visible as an unsaved change.
- Offer a global maximum interval of 2–60 seconds, per-workspace overrides and optional earlier writes on events such as switching workspaces or completing a drag. Keep these preferences local. Controls affect file freshness only. Preserve the [journal's](crates/journal/src/core.rs) own timing, live collaboration and data subscriptions.
- Show the path, last file write, pending changes, recovery status, errors and conflicts. Provide **Save now**, **Open source**, **Review changes**, **Split** and **Combine**. Distinguish saved locally, written to Lingua and accepted by the host.

### External edits and multiple files

Watch for changes and editor replacements. Ignore self-writes by content and generation. Compare the last accepted definition with both the current scene and incoming text. Merge disjoint field changes by ID. If Fiote moves the calendar while the file changes its month, keep both. Competing positions, delete versus edit and incompatible binding changes need a visible choice. Preserve both versions. Invalid, missing or inaccessible source pauses writeback for that document and leaves the last good scene usable. Never interpret a missing file as a request to trash a workspace.

Apply safe edits automatically to an open, writable workspace. Preview destructive edits, new resource requests and changes to active behavior. A file from someone else opens for inspection. Choosing **Make a copy** creates a private writable definition and leaves the source alone. Never attach a new path to an existing workspace solely because its UID matches.

Give a path exactly one writer. Reserve workspace roots in [File Sync](crates/engine/src/file_sync/directory.rs), including recursive overlaps. Route workspace documents through the dedicated loader before generic Record import. Keep the workspace namespaces outside the [general Extension allowlist](crates/engine/src/file_sync/lingua.rs#L1568). Reuse watcher, baseline and conflict handling where appropriate. A folder scan must never publish a workspace, create Records from its header or run commands.

Start with one file. Let users add named parts by relative path, for example `Project/Tools.lingua` and `Project/Room.lingua`. Each part has its own Record header and `lince.workspace.part` Extension. The root lists part UIDs and paths. Each item has one owning file. Keep cross-file references by ID. Restrict resolution to approved roots and reject cycles, duplicate ownership, path escapes and excessive expansion. Offer splitting before reaching [Lingua limits](crates/lingua/src/extension.rs) of 1 MiB per projected Extension, 4,096 entries per list or object and depth 32.

Cache parsed parts by content and schema version. Revalidate changed parts and their dependents. For a save spanning files, stage the changed files and keep a recoverable write intent with old and new fingerprints before replacing them. Advance the baseline only for the complete set. Reconcile interrupted writes before accepting watcher events. Never apply a partial set or overwrite an unexpected external edit.

## Fiote, data and behavior

Extend [Fiote's workspace tool](crates/cell-services/src/fiote/workspace_tool.rs) to discover supported kinds and inspect just the permitted items, fields, constraints, references and current revision. Keep [existing workspace grants](crates/interface/src/canvas_host/desk/access.rs), request IDs, cancellation, receipts and undo. Use typed edits through the same command path as the visual editor. Direct file access is unnecessary.

For “move the queue below the calendar with a gap of 20 and show IDs,” Fiote reads the two rectangles in the example. It proposes changing `queue.center` from `[280 320]` to `[820 920]` and `queue.config.show_ids` from `false` to `true`. Recheck the revision and grant on commit. One undo restores both fields. Neither the task list nor an unsent draft needs to enter the conversation.

- Bind `tasks` once to a saved Protein in an authorized Organ. Keep the chosen input value in the private instance mapping, update the queue through native subscriptions and leave the definition untouched when rows change. Switching workspaces never changes Record authority.
- Let a Trail supply a workspace template and named inputs for a lesson. Instantiate a fresh copy for each learner. A template update leaves their work alone until they review a diff.
- Add a bounded setup host using [Lingua's data queries](crates/engine/src/commands/script.rs). A script may return a proposed set of components keyed by stable IDs. Run on explicit setup or refresh, with a time, query and output budget and scoped access. Track generated fields so reruns preserve user overrides. Never execute scripts, commands, Area consequences or Karma actions on parse, reload or recovery. Consider opt-in Karma triggers only after preview, loop limits and revocation work.

## How to extend sharing

Use the same typed definition to produce a **publication preview**. For each item, show what will work live, what requires a local input, what stays private and what the host cannot represent. Block silent loss and offer an explicit smaller selection or a template. Validate both the proposed layout and policy on the chosen host. No authorized window stream, running process or local command is implied by a program slot.

Publishing creates a separate hosted revision. Subsequent local file saves remain local. **Propose changes** compares only the previously published selection against its accepted host revision. Show incoming host edits separately and merge them into a local copy only on request. Submit through the existing change and review protocol. Where several edits must succeed together, require an atomic host operation before offering that change. A filtered view must never be used to infer deletions. Treat revocation as loss of live access and clear restricted views and subscriptions. An exported copy cannot be recalled.

Prioritize ordinary 2D geometry and faithful text, then groups and pins, then data-backed adapters. For example, host a Todo only after the host can validate its Protein, limit results for each participant and authorize completion independently of layout editing. Keep shared model documents on their existing protocol. Require explicit capability negotiation and measured limits before expanding the hosted format.

## Delivery order and acceptance

| Step | Deliverable | Ready when |
|---|---|---|
| 1 | Field inventory, schema and offline round trip | Enumerate every registered kind and scene content variant. Cover nested components, links, aliases, private fields and unknown versions. Parse, restore, capture and reopen with equivalent declared state. Report every unsupported field. |
| 2 | First working desktop and Fiote example | Use the example above plus a note and Area. Create, inspect, move, rebind, undo and reopen. Preserve IDs, drafts, bounds and native instances. Test missing and duplicate program windows. A stale or revoked Fiote edit changes nothing. |
| 3 | Complete coverage and automatic local files | Cover all persistent kinds, including managed controls, 3D and external resources. Generate each existing workspace's first file from recovered state and its workspace settings. Validate before replacing its former settings path. Exercise concurrent edits, invalid source, disk failures, crash recovery and temporary isolation. |
| 4 | Sync Castle, fragments and multi-file projects | Verify configurable timing, split and combine, move across files, interrupted saves, deleted files and overlapping sync roots. Account for declarations in [module transfer](crates/cell/src/module_transfer/archive.rs) and [owner backup](crates/cell/src/owner_backup.rs). Test restore on a fresh machine with no local grants. |
| 5 | Reviewed sharing and catalog links | Test a host and two guests with different access. Exercise unsupported items, partial views, reconnect, concurrent changes, retry, review and revocation against the [engine](crates/engine/tests/workspace_sync.rs) and [network](crates/transport/tests/workspace_live.rs) suites. |
| 6 | Trail templates, setup scripts and later automation | Repeated setup adds no duplicates, preserves hand edits and cannot silently cause external effects. |

**Performance expectation.** Rendering and dragging should stay close to today's cost if parsing, formatting and disk I/O stay off the interaction path. First import, large changes and extra writes cost more. The [current commit path](crates/journal/src/service.rs) can clone the whole scene. Measure this before using it for frequent edits. Batch changes and read only dirty state for checkpoints. Keep clean files untouched.

Compare release builds on identical hardware with 10, 100, 1,000 and 10,000 local placements. Measure first import, warm restore, workspace switching, p95 and p99 frame time during dragging and typing, peak memory, scene copies, bytes written and time from edit to durable journal and file. Compare a single file where it fits with equivalent split projects. Require zero idle workspace file writes, zero parsing on the frame path, no lost acknowledged edits and no material regression in interactive latency before enabling automatic files by default. These targets still need measurement.
