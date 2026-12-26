# Workspaces in Lingua

Design proposal · Reviewed against `b4c2ac718`

**Give each persistent workspace a Lingua document. Fiote calls the same Protein Actions as the UI. A workspace Action changes the layout or component state first, then applies only authorized Record effects.** The host remains in charge of collaboration.

Follow [Lince's existing design](institute/trails/Lince.lingua#L644). Protein supplies authorized reads and subscriptions. “Protein Actions” are the [backend Actions](crates/engine/src/actions.rs#L2137) dispatched through `Engine::act`. An edit becomes available to Fiote only after a person can perform it through the same Action.

| Question | Authority |
|---|---|
| What can I recreate from this project? | The Lingua definition and the resources it references |
| What is the latest accepted local edit? | The native scene and its recovery journal, including changes since the last file write |
| What can other people see and change? | The host's accepted revision and current permissions |

## One edit path

The [inspector](crates/interface/src/canvas_host/inspector.rs#L316) already sends `Action::Canvas`. [Fiote's sketch editor](crates/interface/src/canvas_host/desk/edits.rs#L928) builds scene operations, inverses and receipts itself. Some [UI edits](crates/interface/src/canvas_host/topology.rs#L474) also commit directly. Sharing the final journal write still leaves different editing rules. Close this gap before expanding Fiote's reach.

1. **Read** the needed fields, stable IDs and revision through [canvas inspection](crates/nucleus/src/canvas.rs), Protein or the host's authorized view.
2. **Submit** the same typed edit from a UI gesture, approved Fiote request, safe file diff or accepted setup result. Use `Action::Canvas` locally and `Action::Workspace` on the host. Explicit data operations such as completing a task keep their existing domain Actions. Files cannot supply arbitrary Actions to execute.
3. **Validate and commit** through [dispatch](crates/engine/src/actions/dispatch.rs), [canvas planning](crates/interface/src/canvas_host/apply.rs), [revision checks](crates/nucleus/src/canvas/state.rs) and [journal commit](crates/journal/src/service.rs). Check bounds and permissions for all direct and indirect changes. Reject stale local edits. Only the native handler produces scene operations. Component savers and observers must never resubmit them.
4. **Report** the authorized result and revision. Use [existing history](crates/interface/src/canvas_host/history.rs) for recovery and undo. Scope receipts by actor, origin, workspace and request ID. On retry recheck access and match the payload before returning a retained receipt. Reject mismatches. If a receipt expired, inspect current state before deciding what remains to do.

Reuse `Move`, `Resize`, `Rebind`, `Configure` and other [mutations](crates/nucleus/src/canvas.rs#L322). Today's `Mutate` accepts one mutation. For compound edits allow a bounded, non-nested batch of canvas mutations with one request ID, expected revision, commit, receipt and undo. Check every member and the final state. Reject the entire batch on failure. Keep command size limits. Stage larger imports for one validated activation or reject them whole.

### Workspace changes and Record effects

| Intent | Result |
|---|---|
| Move a calendar, toggle a display option or remove a Record card | Change the scene and mark its declaration dirty. Leave Organ Records, including any catalog listing, untouched. |
| Move a Record into an enabled Area | Compare the original and proposed layout once. Resolve the Area's actual recipe and target, preview any Record changes and check the actor's rights to each one. |
| Activate a declared control | Resolve its allowed operation through the component's domain handler or host adapter. Editing the control's configuration never activates it. |

**Local.** Reuse [`PreviewAreaTransition`](crates/interface/src/adapter/areas.rs#L221) and the [engine's stale-state and replay checks](crates/engine/src/area_transition.rs#L309). Check access before preview. Respect arming rules, resolve overlapping recipes and reject forbidden or conflicting effects before moving anything. A grant to move a card alone cannot change its Record.

The local journal and Record store commit separately. Save a pending effect ID with the scene change. After journal acknowledgement, recheck the origin, grant, crossing and expected Record state. Submit `ApplyAreaTransition` with the same ID and preview. If interrupted, check the Record receipt before retrying. Show the committed layout and any unresolved effect separately. Never report full success without both receipts or replay under another actor. Reject operations requiring all-or-nothing changes across stores until the engine can guarantee that.

**Hosted.** Keep the [host transaction](crates/engine/src/workspace_sync.rs#L1806). Stage the layout, derive [effects](crates/engine/src/workspace_sync/effects.rs) on the host and commit revision, Record changes, history and receipt together. Preserve checks on affected properties and dependencies before and after the change. Shared Areas can act only on plain Records owned by the host. Pending and rejected proposals have no effects. A replica never runs the same effect locally.

Loading, subscription updates, checkpoints, replay and layout undo never fire Record effects. Reversing a Record change requires fresh authorization and a current-state check.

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

Use a Lingua Record header and a reserved `lince.workspace` Extension in the file. Its UID identifies the definition. Local recovery must work before login, without inserting anything into an Organ. Wait for an authorized session before applying new edits. A person can separately publish a catalog Record with its own UID, title, description, tags and an authorized template reference or host and workspace ID. Check access again when following the link. Editing or deleting the listing changes only the listing.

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

## An editable definition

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

For every field specify type, bounds, default, reset, owner, change event, authorized readers and writers, the Action that changes it and eligibility for export and hosting. Default unclassified fields to private and unavailable for editing. Decode embedded JSON into typed values. Preserve exact numbers and IDs. Keep raw scene keys out of public schemas.

Each adapter captures changes, validates input, maps edits to Actions, remaps references and explains restarts or missing dependencies. Apply geometry without rebuilding the component. Replace only changed subscriptions. Leave a visible slot for missing resources. Preserve unknown kinds and newer versions as inert entries. Report invalid known values by file, item and field.

A field has one owner at a time. A setup value seeds a new instance once. A saved value follows accepted edits from either the file or the UI. A bound value follows its source and can be overridden only by explicitly changing or removing the binding. Reject declarations that assign both a saved value and a live binding to the same field.

For external programs, extend [saved window matching](crates/interface/src/programs.rs#L57). Default to waiting for a matching application. Disambiguate multiple windows with a local slot assignment. Keep unmatched slots on unsupported platforms. Launch only through a locally approved association. A program owns its internal session. Moving its slot grants no capture, input or remote control.

## Fiote uses the user's Actions

Keep [`lince_workspace`](crates/cell-services/src/fiote/workspace_tool.rs) for consent, scoped inspection, alias resolution and translating intent. Retire its separate planner, commit, inverse and receipts as each operation moves onto the common path, including placement, group edits, Castle reuse and undo. Block direct scene, SQL and managed file edits by Fiote. File watcher events carry no user approval.

- Preserve the [desktop grants](crates/interface/src/canvas_host/desk/access.rs). Limit access to the granted conversation, active workspace, sketch or chosen subject and permitted fields. Require fresh inspection each turn, separate Store placement confirmation and explicit image sharing. Keep protected items, hidden neighbors, drafts and private fields out of results, diagnostics and receipts. Preserve checks against overwriting a person's corrections or undoing later edits.
- Keep the [local session requirement](crates/engine/src/canvas.rs#L564) and [block unscoped Fiote calls](crates/interface/src/canvas_host.rs#L310). Bind the existing live grant to the exact Action, revision, targets and effects in trusted engine context. Preserve the real session and [Fiote origin](crates/engine/src/operation_origin.rs) across queues, retries and Record writes. Reject caller-supplied grants, operator impersonation and changes to operator grants.
- Release the [host loop](crates/interface/src/canvas_host.rs#L105) after consent, then dispatch the approved Action asynchronously. Waiting inside that loop for its own Action would deadlock. Hold no transaction or engine lock across consent. Recheck grant generation, cancellation, active workspace and access at commit and before returning data, including cached replies. Stop, lock, switch or revoke must invalidate queued work.

**Example.** To move the queue 20 units below the calendar and show IDs, both clients submit `Move` to `[820 920]` and set `queue.config.show_ids` to `true` in one batch. Today's `Configure` takes a whole component. Let the common handler merge a typed field edit into current settings so neither client needs the draft. One undo restores both changes. Fiote must decline until the UI supports this and the grant permits reading both rectangles and editing those queue fields.

## Saving and synchronization

**Persistent** is the default. Write the local file automatically, even without Sync Castle setup. The native journal keeps edits recoverable through delayed or failed Lingua writes.

**Temporary** keeps the scene, receipts and undo in memory. Exclude it from desktop recovery, history, workspace files and backups. Flag components that cannot honor that lifetime. Closing discards the layout. **Keep workspace** commits a durable copy first. Explicit Record, file and external app edits still persist. Require explicit approval for Record effects and use the Record store's normal receipts.

### From accepted edits to Lingua

1. Track affected workspaces, items and fields from accepted operations, including undo and redo. A move between workspaces marks both dirty. Avoid a second scan of watched settings.
2. Capture dirty fields at a consistent journal sequence. After durability acknowledgement, a background worker updates the affected declarations, validates the result, verifies the expected file contents, syncs a private temporary file, atomically replaces the destination and syncs the parent directory where supported. Preserve unrelated text and authored ordering. Record the baseline at that sequence. Newer edits remain dirty.
3. Recover the [native journal](crates/journal/src/recover.rs) first. Keep the accepted definition, fingerprint and covered sequence through compaction. Reconcile a crash between file replacement and acknowledgement without overwriting newer edits. On a fresh installation the file alone can reconstruct declared state after resolving inputs.

### Defaults and Sync Castle

Add **Workspace files** beside the existing [directory sync](crates/sync/src/directory.rs) and shared workspace controls. Run the worker even when the Castle is closed.

- Save after **one second of quiet**. During continuous edits, start a write at least **every ten seconds** while committed changes are pending. Schedule on placement, release after move or resize, component commit, settled text edits, layout change, binding change, undo or redo. Skip unchanged output. Never write an idle heartbeat.
- Request an immediate checkpoint on creation, explicit save, clean close and before export. On shutdown, flush the journal and bound the file wait. If a file is still pending, retry on recovery. A failed journal flush must be visible as an unsaved change.
- Offer a global maximum interval of 2–60 seconds, per-workspace overrides and optional earlier writes on events such as switching workspaces or completing a drag. Keep these preferences local. Controls affect file freshness only. Preserve the [journal's](crates/journal/src/core.rs) own timing, live collaboration and data subscriptions.
- Show the path, last file write, pending changes, recovery status, errors and conflicts. Provide **Save now**, **Open source**, **Review changes**, **Split** and **Combine**. Distinguish saved locally, written to Lingua and accepted by the host.

### External edits and multiple files

Watch for changes and editor replacements. Ignore self-writes by content and generation. Compare the last accepted definition with both the current scene and incoming text. Merge disjoint field changes by ID. If Fiote moves the calendar while the file changes its month, keep both. Competing positions, delete versus edit and incompatible binding changes need a visible choice. Preserve both versions. Invalid, missing or inaccessible source pauses writeback for that document and leaves the last good scene usable. Never interpret a missing file as a request to trash a workspace.

Automatically apply only validated, reversible layout or setting edits on a trusted, open and writable workspace. Require explicit preview and approval for destructive changes, new resources, active behavior or any potential Record effect, including moving an Area over cards. Recompute the diff and its consequences before approval takes effect. An unfamiliar file opens for inspection. **Make a copy** leaves the source alone. A matching UID alone never attaches a new path.

Give a path exactly one writer. Reserve workspace roots in [File Sync](crates/engine/src/file_sync/directory.rs), including recursive overlaps. Route workspace documents through the dedicated loader before generic Record import. Keep the workspace namespaces outside the [general Extension allowlist](crates/engine/src/file_sync/lingua.rs#L1568). Reuse watcher, baseline and conflict handling where appropriate. A folder scan must never publish a workspace, create Records from its header or run commands.

Start with one file. Let users add named parts by relative path, for example `Project/Tools.lingua` and `Project/Room.lingua`. Each part has its own Record header and `lince.workspace.part` Extension. The root lists part UIDs and paths. Each item has one owning file. Keep cross-file references by ID. Restrict resolution to approved roots and reject cycles, duplicate ownership, path escapes and excessive expansion. Offer splitting before reaching [Lingua limits](crates/lingua/src/extension.rs) of 1 MiB per projected Extension, 4,096 entries per list or object and depth 32.

Cache parsed parts by content and schema version. Revalidate changed parts and their dependents. For a save spanning files, stage the changed files and keep a recoverable write intent with old and new fingerprints before replacing them. Advance the baseline only for the complete set. Reconcile interrupted writes before accepting watcher events. Never apply a partial set or overwrite an unexpected external edit.

## Data and behavior

- Bind `tasks` once to a saved Protein in an authorized Organ. Keep the chosen input value in the private instance mapping, update the queue through native subscriptions and leave the definition untouched when rows change. Switching workspaces never changes Record authority.
- Let a Trail supply a workspace template and named inputs for a lesson. Instantiate a fresh copy for each learner. A template update leaves their work alone until they review a diff.
- Add a bounded setup host using [Lingua's data queries](crates/engine/src/commands/script.rs). A script may return a proposed set of components keyed by stable IDs. Run on explicit setup or refresh, with a time, query and output budget and scoped access. Track generated fields so reruns preserve user overrides. Never execute scripts, commands, Area consequences or Karma actions on parse, reload or recovery. Consider opt-in Karma triggers only after preview, loop limits and revocation work.

## How to extend sharing

**Publish** previews the selected items, live behavior, missing inputs, exclusions and unsupported fields. Send only the allowed projection for host validation. Offer an explicit smaller selection or a template if needed. Never upload the private definition, raw file diff, grants or recovery state. Keep local saves local.

**Propose changes** compares the current published selection against its last accepted host revision. Use `Action::Workspace` with `Preview`, `Propose` and `Review`. Show host-derived effects before submission. Renew approval if targets or effects change. Never forward local Record operations. Block proposals the host cannot apply atomically or distinguish from an already applied effect.

Preserve these rules across the UI, Fiote, imports and retries.

- A local grant confers no hosted rights. Require host authentication, audience membership, capabilities, permission ceilings, Record filters and change-specific checks. Preserve suspended Areas and controls. Recheck the original author's admission and rights on approval. A reviewer cannot lend authority. Reauthentication cannot revive a revoked proposal.
- Preserve the [ban on delegating the host's Fiote authority](crates/engine/src/workspace_sync/effects.rs#L379). Keep hosted edits by Fiote unavailable unless the host can verify the original actor, delegation and revocation through review and commit. Never submit them as the local operator.
- Retain independent merges, conflict review, inert drafts and durable receipts. Never infer deletions from a filtered view. Apply the same redaction to previews, history, presence, policy, errors and receipts. On revocation, cancel queued requests and clear restricted views, caches and subscriptions. Reauthorize on reconnect. Merge incoming edits into a local copy only on request. An exported copy cannot be recalled.
- Prioritize faithful 2D geometry and text, then groups and pins. Require negotiated host support before expanding limits. Host a Todo only with authorized per-participant results and independent completion rights. Keep model document access and window sharing separate.

## Performance requirements

The shared Action path adds dispatch and validation to some UI edits. The greatest risks are waiting on the host, copying the whole scene and refreshing unrelated queries. First import and file writes add work. Dragging and typing should stay close to today's cost if the following conditions hold.

- Keep input, preview and rendering independent of Action replies, parsing, formatting and disk I/O. Coalesce previews. Submit one bounded mutation per gesture or settled edit. Bound queues, signal overload and never drop an accepted edit. Keep journal durability visible without blocking the next frame.
- Measure [canvas snapshot copies](crates/interface/src/canvas_host.rs#L347), the [journal trial clone](crates/journal/src/service.rs#L739) and [watched settings](crates/interface/src/saving.rs#L88). Plan from changed IDs and their dependencies. Avoid extra full-scene copies and scans per edit. Preserve validation, atomicity and permission checks when optimizing.
- The [empty-facts fallback](crates/engine/src/actions.rs#L2370) can trigger broad query refreshes. Classify [canvas reads](crates/nucleus/src/canvas/validation/requests.rs#L11) correctly. A pure layout mutation still requires write permission. Notify canvas observers without refreshing unrelated Protein queries. Preserve [Fact invalidation](crates/protein/src/invalidation.rs) and access-change notifications for real data and policy changes.

**Proposed targets, still unmeasured.** Compare repeated release runs on identical hardware at 10, 100, 1,000 and 10,000 local placements. Exercise identical UI and approved Fiote edits with subscriptions active. Reuse [canvas timings](crates/host/src/performance/stages.rs#L540) and [invalidation counters](crates/host/src/performance/counters.rs#L4). Separate queue delay, visible feedback, Action receipt, journal acknowledgement and file lag. Measure cold import, warm restore, switching, single versus split files, peak memory, copies and bytes written.

Require next-frame gesture feedback at p95. Allow at most 5% regression in p95 and p99 frame times versus today's UI and p95 dispatch-to-receipt latency versus today's equivalent canvas Action. Keep the [ten moves under 10 KiB journal test](crates/interface/src/canvas_host/history.rs#L212). Require zero idle file writes, frame-path parses, unrelated Record refreshes for layout edits and lost acknowledged edits. Fix regressions in the common handler before rollout.

## Delivery order and acceptance

| Step | Deliverable | Ready when |
|---|---|---|
| 1 | Baseline and shared Actions | Inventory UI, Fiote and component writes. Capture performance and permission baselines. Route edits through the common Actions. Trace identical intents in [canvas](crates/engine/tests/canvas.rs) and [Fiote](crates/interface/src/canvas_host/desk/tests.rs) tests. With equal scope, require equivalent payloads, results, receipts, undo and Facts while retaining distinct provenance. Deny unscoped calls, stale edits, unauthorized batch members, revoked queued work and leaked cached replies. |
| 2 | Record effects and recovery | Extend [Area tests](crates/engine/tests/area_transition.rs). Cover overlaps, stale targets, denied effects, undo after a manual correction, lost replies and interruption at each commit boundary. Verify one intended change, no replay on reopen and no promotion of a pending effect after revocation. |
| 3 | Schema and default persistence | Round-trip the example and inventory every component and field, including nested, private, unknown, 3D and program cases. Generate the first file from recovered state and workspace settings. Validate before retiring the old reader. Test invalid and concurrent edits, disk failures, crashes, temporary isolation and performance gates. |
| 4 | Sync Castle, fragments and multi-file projects | Verify configurable timing, split and combine, move across files, interrupted saves, deleted files and overlapping sync roots. Account for declarations in [module transfer](crates/cell/src/module_transfer/archive.rs) and [owner backup](crates/cell/src/owner_backup.rs). Test restore on a fresh machine with no local grants. |
| 5 | Reviewed sharing and catalog links | Run [engine](crates/engine/tests/workspace_sync.rs), [crash](crates/engine/tests/workspace_crash.rs) and [network](crates/transport/tests/workspace_live.rs) suites with a host and two guests of different rights. Exercise filtered views, hidden references, concurrent changes, manager review, reconnect, revoked authors, retry and atomic rollback. |
| 6 | Trail templates, setup scripts and later automation | Repeated setup adds no duplicates, preserves hand edits and cannot silently cause external effects. |
