# Workspaces in Lingua

Implementation guide and design record · Original review against `5ca1c7c21`

**Use the same Protein Actions for the UI, Fiote and authorized behaviors.** Lingua describes what to restore. [Protein](institute/trails/Lince.lingua#L644) supplies authorized data. Geist discovers operations and binds their inputs. Karma decides when a Rule fires. The [engine Actions](crates/engine/src/actions.rs#L2137) change the workspace first, then apply authorized Record effects. The collaboration host owns shared revisions.

A useful test is a custom Castle containing an editable note and a button that hides it. Let Fiote move the button, let Karma change its color and let a person correct the note. Reopen from Lingua. The button must still control the same note, the correction must survive and the color must have an inspectable source. Sharing this Castle must never confer the author's local powers.

## Implementation status

The [local file guide](crates/interface/workspaces.md) describes the workflow. The [acceptance checklist](workspace-acceptance.md) records evidence, merge gates and known limits. The inventory below documents the starting point. Use the [reading desk](crates/nucleus/examples/Workspace.lingua) for a runnable example of the implemented syntax.

| Area | Implementation | Boundary |
|---|---|---|
| Actions | [Stage gestures and settings](crates/interface/src/window/native.rs), [specialized editors](crates/interface/src/canvas_host/editor.rs), [workspace lifecycle](crates/interface/src/workspace/lifecycle.rs) and [Fiote](crates/interface/src/canvas_host/desk/actions.rs) use typed Canvas Actions. Nested parts retain their state owner and handlers. | Exact owner, caller and revision checks apply at commit. Global history, application commands, hosted documents, data Actions and workspace persistence preferences retain their own authority. |
| Appearance | [Themes](crates/interface/src/theme.rs), [live paint](crates/interface/src/theme/live.rs) and [Geist operations](crates/cell/src/geist/appearance.rs) support scoped choices, inspection, override, pause, expiry and release. | The workspace can declare a relationship. The installation and grant remain private. Profile changes require a separate operator decision. |
| Files | [Checkpointing](crates/interface/src/canvas_host/checkpoint.rs) compares the scene, accepted baseline and current project. A [field contract](crates/nucleus/src/canvas/declaration/fields/contract.rs) controls capture and transfer. [Temporary scenes](crates/journal/src/temporary.rs) stay out of the durable journal. | Reversible changes to supported fields may apply automatically. Sensitive or conflicting changes require review. Owner-only state, private drafts and launch commands stay local. |
| Portability | [Sync Castle](crates/interface/src/workspace/config/import.rs) reviews copies, template inputs, bounded setup expressions and backup restores. Eligible [Castles](crates/interface/src/canvas_host/checkpoint/fragment.rs) share the schema. | Automatic splitting supports large local projects. Reject copies exceeding the existing atomic activation bounds. Retain native Castles where the portable schema would omit behavior. |
| Record effects | [Local Area recovery](crates/interface/src/adapter/areas/pending.rs) links a held layout to a Record receipt. [The host](crates/engine/src/workspace_sync/approval.rs) binds reviewed effects to the author and dependencies. | Local recovery never replays an unconfirmed Record effect. Shared changes use the host transaction. |
| Collaboration | [Publication](crates/interface/src/adapter/sync/workspace/publication.rs) includes compatible selections, note colors, pins and groups. History and catalog access use current authorization. | Local files and live values remain private. A listing grants no access. Delegated hosted changes require verifiable authority. |
| Performance | The common handler measures changed placements, reuses exact projections and coalesces input. File work runs on the checkpoint worker. | See the [measurement record](workspace-acceptance.md) for headless, native, journal and file timing boundaries. |

## Original inventory

The following sections preserve the design decisions and acceptance targets. Use the [implementation guide](crates/interface/workspaces.md) and the [tested declaration](crates/nucleus/examples/Workspace.lingua) for file syntax, controls and supported operations. The older references to direct writers, declaration sketches and limitations below describe the starting point.

| Entry point | Reuse | Gap to close |
|---|---|---|
| [Stage gestures](crates/stage/src/shell/saved.rs#L158), [selection](crates/stage/src/shell/select.rs), [commands](crates/interface/src/commands.rs), [component settings](crates/interface/src/saving.rs) | Immediate previews, native hit testing, group constraints and gesture boundaries | Stage, component watchers and some [editor jobs](crates/interface/src/canvas_host/topology.rs#L474) write scene operations directly. Submit each accepted intent once. |
| [Inspector](crates/interface/src/canvas_host/inspector.rs#L316) and [Canvas](crates/nucleus/src/canvas.rs#L322) | `Engine::act(Action::Canvas)`, typed mutations, part patches, revision checks, receipts and undo | Expose narrow edits and atomic batches. Avoid replacing whole components to edit one setting. |
| [Fiote](crates/interface/src/canvas_host/desk/edits.rs#L928) | Conversation consent, aliases, automatic arrangement and protection of user corrections | The sketch editor also plans scene operations, inverses and retries. Move those responsibilities to Canvas. |
| [Geist desktop](crates/interface/src/geist.rs#L164) | Discovery, native handlers, control generations, private-subtree filtering, review and expiry | Some [workspace commands](crates/interface/src/geist/workspace.rs#L479) report only that work was queued. Return the actual Action receipt for durable edits. |
| [Component actions](crates/interface/src/adapter/mod.rs#L867), [native tools](crates/transport/src/native.rs) and [transport sessions](crates/transport/src/session/actions.rs#L106) | Typed dispatch, agent origin, session checks and signed remote intents | Keep the original caller across callbacks. Enforce the same operation limits even if an edit arrives through a generic tool. |
| [Karma](crates/engine/src/effects.rs#L404) and [Geist](crates/cell/src/geist.rs#L687) | `ShowComponent` issues `PresentComponent`. Karma can also invoke a pinned Geist binding. | Preserve the [managed presentation slot](crates/interface/src/canvas_host.rs#L469) and bring its commit under the same checks. Add typed theme targets to existing Actions. |
| [Areas](crates/interface/src/geist/area.rs#L110), [boards](crates/interface/src/canvas_host/kanban/gesture.rs), controls and event links | Crossing guards, declared actions and native event handling | Compute crossings once. Keep preview, initial membership and restoration silent. |
| [Design writeback](crates/interface/src/geist/design/workspace.rs), [model documents](crates/interface/src/scene_doc/network/host.rs), [Sync Castle](crates/interface/src/adapter/sync/workspace.rs) | Reviewed changes to specific handles, separate document revisions and hosted proposals | Preserve each owner's authority, units and commit protocol. A local scene edit cannot substitute for any of them. |

### What Geist contributes

Geist already demonstrates the desired design. [`desktop/component/set`](crates/interface/src/geist/document.rs#L75) resolves a permitted live part, calls the UI inspector and produces a Canvas `Patch`. An [existing test](crates/interface/src/geist/coverage_tests/component_tests.rs#L106) sets a part background and rejects a superseded review. A [second test](crates/cell/tests/geist_karma.rs#L189) varies a placement's X coordinate through a Geist slot while refusing a change of target. Fiote already uses [Geist's filtered control discovery](crates/interface/src/geist/control.rs#L221).

Use Geist's [Call and Draft](crates/nucleus/src/geist.rs#L24), [owner contracts](crates/engine/src/geist/declaration.rs) and [catalogue](crates/nucleus/src/geist/catalogue.rs) for discovery, events, typed inputs and automation. Reuse `Describe`, `Discover`, `Read`, `Check`, `Apply` and `Release`. An [engine destination](crates/cell/src/geist/owners.rs#L345) already uses `Engine::act`. A desktop destination can invoke a native control. Its handler submits the same Action for persistent edits. Keep manual edits independent of the Geist runtime, inference and network availability.

Resolve one policy difference first. The [component inspector](crates/interface/src/canvas_host/inspector.rs#L445) asks Geist for review. The [generic engine classification](crates/engine/src/geist.rs#L340) exempts ordinary Canvas `Mutate` requests from automatic review. Derive the decision from the actual operation, caller and effects across both routes. Never downgrade an existing review by changing the entry point.

## One edit path

1. **Resolve.** Use one registered description per operation for UI controls, Geist offers, Fiote tools and Lingua diagnostics. Include the owner, version, target kinds, readable fields, allowed values, side effects, review requirement and undo support. Filter discovery and readback by the caller's rights. Resolve explicit targets before preview.
2. **Submit.** A gesture, shortcut, control, tool, approved behavior or validated file diff submits the same typed Action for the same intent. Use `Action::Canvas` locally, `Action::Workspace` for hosted changes and domain Actions for explicit data operations. Keep input, hover, drag previews, physics steps and rendering native. Commit only meaningful changes. A rejected gesture reconciles to accepted state.
3. **Check.** Validate all targets, bounds, dependencies and indirect effects against the proposed result. Bind review to the actor, origin, exact normalized edit, owner instance, revision and effects. Recheck them at commit. A changed target or effect needs a fresh preview. Apply the strictest applicable review requirement across equivalent routes.
4. **Commit.** Reuse [dispatch](crates/engine/src/actions/dispatch.rs), [canvas planning](crates/interface/src/canvas_host/apply.rs), [state](crates/nucleus/src/canvas/state.rs) and [journal commit](crates/journal/src/service.rs). The handler alone produces scene operations. Publish accepted deltas to the UI, subscriptions and file worker. Watchers must never resubmit them.
5. **Report.** Return the permitted outcome, revision and [receipt](crates/interface/src/canvas_host/history.rs). Distinguish queued, applied, durable, awaiting review and failed. Scope retries by actor, origin, workspace and request ID. Recheck access and match the original payload before returning a retained result. Reconcile missing receipts against current state before any retry.

Use `Move`, `Resize`, `Rebind`, `Group` and `Patch` wherever possible. Today's `Mutate` takes a single mutation. Extend it with a bounded, non-nested batch for compound local edits. Keep one expected revision, request ID, commit, receipt and undo. Validate each member and the final state. Reject the entire batch on failure. Stage oversized imports for one validated activation or reject them whole. [Geist atomic groups](crates/nucleus/src/geist/installation.rs) already require a single native transaction.

Keep [global scene undo](crates/interface/src/geist/canvas.rs) separately authorized. A placement grant permits at most a guarded reversal of that caller's own edit. Check current ownership and all touched fields before undo. A hosted reversal is a new proposal.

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

## Sharing and the role of a Record

[Sync Castle](crates/sync/src/workspace.rs) already captures, validates and publishes to a local or remote Organ. The [replica](crates/sync/src/workspace/replica.rs) prepares edits. The [adapter](crates/interface/src/adapter/sync/workspace.rs) refreshes filtered views on change or every five seconds. Full remote views use a subscription.

The [host](crates/engine/src/workspace_sync.rs) keeps a separate `workspace_…` identity, revision, JSON layout and policy in [SQLite](crates/store/migrations/0001_init.sql#L3063). Exact access requires every exposed Record. Filtered views omit inaccessible elements and Area recipes. [Live model documents](crates/engine/src/workspace_sync/document.rs) have separate admission. [Window sharing](crates/workspace/src/shared_windows.rs) requires a separate decision.

**Host coverage limits sharing.** [Capture](crates/interface/src/adapter/sync/workspace.rs#L522) rejects groups, pins and some spatial properties. [Host adapters](crates/engine/src/workspace_sync/adapters.rs) support limited text, Record, Area, button and composition forms. Limits are 256 elements including nested parts, 256 exposed Records and 256 KiB. Todo, IDE and programs lack general host adapters.

| Choice | Decision |
|---|---|
| Entire workspace in an ordinary Organ Record | Reject. Routine moves would trigger Record writes, replication of private state and whole-layout conflicts. |
| One-time Lingua creation | Offer **Make a copy**. Further edits belong to the copy. |
| Local Lingua definition with optional catalog Record | Choose this. Keep offline recovery, editable files and discovery through Trails, assertions and Protein. Budget for ID mapping, synchronization and reviewed publication. |

Use a Lingua Record header and reserved `lince.workspace` Extension. Its UID identifies the definition. Recover the local scene before login without inserting any Organ Records. Require an authorized session for edits. A separately published catalog Record has its own UID, title, tags, description and template or host reference. Check access when opening it. Deleting the listing leaves the workspace intact.

Map definition and item IDs privately to scene IDs, hosted placements and last accepted revision. File renames and splits preserve identity. Reopening the same definition focuses the existing instance. A copy gets new IDs, remapped internal references, unchanged external references and no grants.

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

## Original declaration sketch

For working syntax see the [reading desk](crates/nucleus/examples/Workspace.lingua) and [named input templates](crates/nucleus/tests/workspace_templates.rs). The original design sketch below uses a proposed workspace schema and cannot be imported as written. It declares a day and night theme, a Castle with two native Sands and a bounded input for a local Geist binding. The example assumes the square's adapter exposes a stable `face` part. Opening the file grants no access and starts no automation.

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
        lighting {
            type "geist"
        }
    }
    themes {
        day {
            scheme "Light"
        }
        night {
            scheme "Moss"
            tokens {
                Accent "#83C9B7"
            }
        }
    }
    theme "day"
    tokens {
        GridSpacing 32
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
    } {
        id "checklist"
        kind "castle"
        center [280 850]
        size [360 260]
        items [{
            id "memo"
            kind "note"
            center [0 -40]
            size [280 112]
            state {
                text "Milk"
            }
        } {
            id "toggle"
            kind "square"
            center [0 60]
            size [144 56]
            state {
                text "Details"
            }
            tokens {
                Padding 8
            }
            bindings {
                target {
                    item "memo"
                }
            }
            parts [{
                id "face"
                uses {
                    background "Accent"
                }
            }]
        }]
    }]
    behaviors [{
        id "switch-theme"
        input "lighting"
        mode "set"
        scope "workspace"
        field "theme"
        choices ["day" "night"]
    }]
}
```

Use stable, readable IDs. At the root `center` uses canvas coordinates. Nested positions are offsets from the parent center, positive Y down. `size` is unconstrained width and height. Store tile constraints separately. Resolve local names to stable IDs independent of display names, list order and visual parents. Serialize qualified references when leaving a group.

Check two geometry risks early. The [replica draws from a corner](crates/sync/src/workspace/replica.rs) while [Area containment uses centers](crates/engine/src/workspace_sync/effects.rs). Also, [new placements](crates/scene/src/model.rs) default to positive depth. The [canvas snapshot](crates/interface/src/canvas_host/snapshot.rs) exposes positive depth and capture rejects non-default spatial data. Test a plain 2D placement through capture, validation and display before promising that it will publish.

## One contract for every component

Extend the [registry](crates/interface/src/store.rs), [canvas factories](crates/interface/src/canvas_host/factories.rs) and [setting changes](crates/interface/src/saving.rs). The public snapshot intentionally omits private state such as [Todo drafts](crates/interface/src/component_settings.rs) and [IDE commands](crates/interface/src/ide.rs). Each kind, including a stateless component, declares its schema version, adapter and supported operations.

| Section | Ownership and update rules | Examples |
|---|---|---|
| `config` | Persistent choices with versioned defaults | Show IDs, Area shape, zoom |
| `state` | Restorable, committed values | Standalone note, calendar month, selected tab by logical ID |
| `bindings` | Typed references and subscriptions | Organ and Record, saved Protein, toggle target, document |
| `tokens`, `parts` and `behaviors` | Authored overrides, structure, references and allowed inputs | Padding, layout parent, button wiring, theme choices |
| Private instance | Recover locally under current permissions | File grant mapping, command, draft, installed behavior revision |
| Derived or transient | Recompute or discard | Protein rows, resolved colors, generated Area members, cursor, live surface |

Describe types, bounds, defaults, reset, change events, writers, readers, implementing Action and export eligibility for each field. Default unclassified fields to private and unavailable. Keep raw scene keys and embedded JSON out of Lingua. Preserve exact numbers and IDs. A field has one owner. Setup seeds it once, an authored value follows accepted edits, a live binding supplies its value until explicitly overridden or detached.

Apply geometry without rebuilding the component. Replace only changed subscriptions. Leave a visible slot for missing resources. Preserve unknown kinds and versions as inert entries. Report invalid values by file, item and field.

For programs, extend [saved window matching](crates/interface/src/programs.rs#L57). Wait for an existing application by default. Disambiguate locally. Retain unmatched slots. Launch only through a locally approved association. Moving a slot grants no capture, input or remote control.

## Themes, tokens and part styles

[Customization](crates/workspace/src/customization.rs#L200) already changes global, Sand-type and instance overrides. [Theme persistence](crates/interface/src/theme.rs) stores `theme` globally and `theme.tokens` per placement. [Workspace backgrounds](crates/interface/src/background.rs#L54) have their own settings. The [inspector](crates/interface/src/canvas_host/inspector.rs#L249) independently edits native part properties. Unify their validation, addressing and persistence while preserving the distinction between a semantic token such as `Accent` and a part's use of it as `background`.

| User intent | Proposed common operation | Scope |
|---|---|---|
| Switch the active theme | Select a named theme or inherit the profile | Profile or one workspace |
| Change a theme itself | Set or clear a token on a named definition. Preview all affected consumers. | Writable owner of that theme, even while inactive |
| Change just this workspace or component | Set or clear an override | Workspace, Sand type in scope, placement or exposed part |
| Follow a theme value | Bind a supported part property to a compatible token. Reset removes only that assignment. | One stable part and property |

Extend `Action::Canvas` for workspace and placement tokens. Reuse `Patch` for part properties. Profile changes belong to local settings with separate authority. Keep bundled presets immutable. Editing a preset creates a named variant. Switching schemes preserves overrides. Store the selection, base scheme and sparse edits. The [theme exporter](crates/presentation-models/src/tokens/document.rs) materializes effective values for interchange and would freeze inheritance on every save.

Resolve each token from lowest to highest precedence. Start with the selected scheme and named theme, then profile overrides, workspace overrides and the placement. Within each layer apply general values before kind-specific values. A part uses an inherited style, a token reference or one explicit local value. Expose the authored value, effective value, winning source, consumers and reset result. Keep accessibility settings and trusted confirmation UI under local control.

Reuse [token identifiers, color parsing and numeric bounds](crates/presentation-models/src/tokens.rs). Validate against the destination's actual type and limits too. `FontSize` and the inspector's `font-size` have different ranges today. Reject cycles, unknown references, unsupported usages and invalid alpha. A width default must never resize an explicitly sized placement. In the example, switching to `night` changes the button background through `Accent` while leaving `Padding` and its toggle target intact.

## Rearrange parts without breaking behavior

**Default to editing inside the instance.** Let a person or Fiote select a nested part, change its layout and preview it in context. Keep the original component, state owner, event handlers and subscriptions alive. A library definition changes only through an explicit save or revision.

| Structure | Safe operation |
|---|---|
| [Scene group or Custom Castle](crates/interface/src/castles.rs#L313) | Group, detach and ungroup existing placements in place. Keep their IDs and internal targets. When copying, allocate fresh IDs and remap all internal references together. |
| [Native authored component](crates/nucleus/src/canvas/authoring.rs) | Use `Patch` with existing part, parent, order, layout, group, token, link and behavior edits. Keep the native root mounted. Removing a visual group leaves behavior intact. |
| [Portable composition](crates/components/src/composition.rs) | Keep part IDs, local values, expressions, event bindings and the composition's state owner. Its [adapter](crates/interface/src/canvas_host/authoring.rs#L120) currently rejects native style properties and active part links. Advertise and support only verified operations. |

Never implement ungroup by [rebuilding a composition from a selection](crates/interface/src/canvas_host/compose.rs#L88). That export assigns sequential IDs, converts editable notes to text and creates parts with empty events. Allow full extraction only when the adapter can preserve every dependency and state owner. Otherwise offer in-place editing and identify the blocking dependency.

1. **Address by identity.** Persist definition, instance and stable part IDs. Give native adapters explicit public part keys. [Geist discovery](crates/interface/src/geist/control.rs#L114) can produce key paths, source locations or live generations. The [canvas tree](crates/interface/src/canvas_host/native_parts.rs#L44) can use child indexes and the [inspector](crates/interface/src/canvas_host/inspector.rs#L96) currently requires unique names. Use these as live lookup hints only. Verify the current generation. Refuse ambiguous, private or replaced targets.
2. **Preview the move.** Resolve parents, transforms, layout constraints, inherited styles, references, event routes, subscriptions, Areas and external behavior targets. Preserve world position on reparent unless the user requests a move. Show changes in inherited appearance. Preserve token references. Reject cycles, illegal pins, broken links and unapproved changes of scope.
3. **Commit once.** Merge changed fields into the existing [part edit](crates/nucleus/src/canvas/authoring/changes.rs#L166). `SetPart` replaces that entry today. A style edit cannot erase a layout edit or change executable behavior. Require separate authority for wiring, cascade deletion or changes to a control's meaning. Revalidate existing grants after a structural change. Suspend unresolved bindings instead of following a matching label.

In the example, move `toggle` above `memo` and ungroup the Castle. Keep both identities, the button's target and the user's latest wording. Serialization must preserve their references after the visual parent disappears. Undo the movement and grouping together without reverting a later text correction.

## Fiote uses the user's Actions

Keep [`lince_workspace`](crates/cell-services/src/fiote/workspace_tool.rs) for consent, scoped inspection, alias resolution and translating intent. Expose the [sketch arranger](crates/interface/src/canvas_host/desk/edits.rs#L319), toggle pairing and free-space search in the UI and shared planner. Retire duplicate mutation, inverse and receipt code only after parity tests. Block direct scene, SQL and managed file edits by Fiote. File watcher events carry no user approval.

- Preserve the [desktop grants](crates/interface/src/canvas_host/desk/access.rs). Limit access to the granted conversation, active workspace, sketch or chosen subject and permitted fields. Require fresh inspection each turn, separate Store placement confirmation and explicit image sharing. Keep protected items, hidden neighbors, drafts and private fields out of results, diagnostics and receipts. Preserve checks against overwriting a person's corrections or undoing later edits.
- Keep the [local session requirement](crates/engine/src/canvas.rs#L564) and [block unscoped Fiote calls](crates/interface/src/canvas_host.rs#L310). Bind the existing live grant to the exact Action, revision, targets and effects in trusted engine context. Preserve the real session and [Fiote origin](crates/engine/src/operation_origin.rs) across queues, retries and Record writes. Reject caller-supplied grants, operator impersonation and changes to operator grants.
- Release the [host loop](crates/interface/src/canvas_host.rs#L105) after consent, then dispatch the approved Action asynchronously. Waiting inside that loop for its own Action would deadlock. Hold no transaction or engine lock across consent. Recheck grant generation, cancellation, active workspace and access at commit and before returning data, including cached replies. Stop, lock, switch or revoke must invalidate queued work.

**Example.** To move the queue 20 units below the calendar and show IDs, both clients submit `Move` to `[820 920]` and set `queue.config.show_ids` to `true` in one batch. Today's `Configure` takes a whole component. Let the common handler merge a typed field edit into current settings so neither client needs the draft. One undo restores both changes. Fiote must decline until the UI supports this and the grant permits reading both rectangles and editing those queue fields.

## Saving and synchronization

**Persistent** is the default. Write the local file automatically, even without Sync Castle setup. The native journal keeps edits recoverable through delayed or failed Lingua writes.

**Temporary** keeps the scene, receipts and undo in memory. Exclude it from desktop recovery, history, workspace files and backups. Flag components that cannot honor that lifetime. Closing discards the layout. **Keep workspace** commits a durable copy first. Explicit Record, file and external app edits still persist. Require explicit approval for Record effects and use the Record store's normal receipts.

### Checkpoints and Sync Castle

Run the file worker independently of [directory sync](crates/sync/src/directory.rs), even when Sync Castle is closed.

1. Track dirty fields from accepted changes, including component settings, themes, grouping, binding edits, undo and redo. A cross-workspace move marks both. Skip idle and unchanged writes.
2. Save after **one second of quiet** or **every ten seconds** during continuous committed edits. Checkpoint immediately on creation, explicit save, clean close and before export. Flush the [journal](crates/journal/src/core.rs) on shutdown and bound the file wait. Report journal failure. Retry pending files on recovery.
3. Capture dirty fields at a consistent journal sequence. After durability acknowledgement, update the affected declarations in the background, preserve unrelated text and ordering, validate, check the expected contents, sync a private temporary file, atomically replace the destination and sync the parent where supported. Record that baseline. Keep newer edits dirty.
4. [Recover the journal](crates/journal/src/recover.rs) first. Retain the accepted definition, fingerprint and covered sequence through compaction. Reconcile interrupted writes without overwriting newer edits. The file alone can reconstruct declared state on a fresh installation after resolving inputs.

Offer a 2–60 second maximum interval, per-workspace overrides and earlier saves on drag completion or workspace switch. These local preferences affect file freshness only. Show pending changes, conflicts and separate journal, file and host status. Provide **Save now**, **Open source**, **Review changes**, **Split** and **Combine**.

### External edits and multiple files

Watch editor replacements. Ignore self-writes by content and generation. Compare the accepted baseline, current scene and incoming text. Merge disjoint fields by ID. Preserve both versions for competing moves, delete versus edit or conflicting bindings. Invalid, inaccessible or missing files pause writeback and leave the last good scene usable.

Apply only validated, reversible, effect-free edits automatically on trusted open workspaces. Require preview and approval for destructive changes, new resources, behavior or potential Record effects, including moving an Area over cards. Recheck the approved diff at commit. Open unfamiliar files for inspection. A matching UID alone never attaches a path.

Reserve roots in [File Sync](crates/engine/src/file_sync/directory.rs), including recursive overlaps. Give each path one writer. Route workspace files before generic Record import. Exclude these namespaces from the [general Extension allowlist](crates/engine/src/file_sync/lingua.rs#L1568). Scanning a folder never publishes, creates Records from headers or runs commands.

Start with one file. Optional parts such as `Project/Tools.lingua` have a Record header and `lince.workspace.part` Extension. The root lists relative paths and UIDs. Require one owner per item, approved roots and bounded expansion. Reject cycles, duplicate ownership and path escapes. Offer splitting before [Lingua limits](crates/lingua/src/extension.rs) of 1 MiB per projected Extension, 4,096 entries per list or object and depth 32.

Cache by content and schema version. Revalidate changed parts and dependents. Stage multi-file writes with recoverable old and new fingerprints. Advance the baseline only for the complete set. Reconcile interrupted writes before watcher events. Never apply a partial set or overwrite unexpected external edits.

## Karma, Geist and live data

**Use the existing Karma → Geist → Action route.** A simple [Geist Rule](crates/nucleus/src/geist.rs#L134) can map a value to an Action without a model or external provider. Reuse [Karma's binding](crates/nucleus/src/karma/geist.rs), [behavior editor](crates/interface/src/geist/panel.rs), typed slots, [review and receipts](crates/cell/src/geist/decisions.rs#L538). A workspace declares inputs, intended targets and bounds. Resolve them to a locally installed, approved binding revision. Installation, grants, runtime memory, tickets and activation stay private.

| Example | What happens |
|---|---|
| At night use Moss | A Karma Rule invokes `Decide` on the installed lighting binding. Its only choices are `day` and `night` for this workspace. Selecting `night` updates the authored selection once. Switching the entire desktop requires a separate profile grant. |
| Change the night theme's accent | A permitted edit targets `night.tokens.Accent`. Every inheriting consumer updates when that theme is active. Editing an inactive theme changes no current pixels. |
| Highlight one component while overdue | An authorized Protein supplies a condition. A binding selects a permitted color for one exposed property. Use a temporary override that clears on expiry, revocation or loss of input. Keep its fallback and binding declaration in Lingua. |
| Move an object or rearrange a Castle | A pinned placement or part accepts bounded coordinates through the same move or patch as the UI. Require approval for newly affected Areas, changed wiring or wider access. |

Use two explicit persistence choices. **Set** is a committed edit with undo and checkpointing. In the example, `switch-theme` issues a Set when triggered. **Bind** persists the relationship. Its changing output uses the same typed validation and authorization, updates only the live presentation and never rewrites the file. Start with paint-only live outputs. Geometry, state changes and Record effects require committed Actions. Allow one binding per property. A manual override pauses it until explicitly resumed.

For unattended changes, use existing Geist grants only where the owner permits operation without per-use review. Show a preview, target, range, trigger, duration and stop control. Require a new decision when the target or authority changes. Existing review requirements still apply on every invocation.

- Pin the owner, canvas, workspace, placement, part, operation, units and allowed field. Let slots vary only approved values. Extend [selector validation](crates/cell/src/geist.rs#L119) to every nested batch member. Use [role revisions](crates/nucleus/src/geist/installation.rs#L177) to retarget with review. A copied binding starts inactive.
- Derive a fresh request ID for each occurrence from its delivery ticket and destination. Capture the current revision at preview. Reuse the same ID, payload and expectation on retry. A later firing gets a fresh preview. Do not persist a reusable raw `Mutate` request with a fixed request ID and old revision.
- Preserve [operator controls](crates/cell/src/geist.rs#L780), grant and activation checks, owner replacement guards, cancellation and review. Fiote invoking Geist needs a binding explicitly available to that agent or thread, plus applicable workspace consent. Carry the initiating identity through native callbacks. Simulated input cannot grant access or confirm its own proposal.
- Give manual input priority. Suppress no-ops, deduplicate accepted event IDs and bound feedback by ancestry, rate, run count and time. Publish committed crossings once. Keep observations and Signal producers read-only. Use one scheduler per behavior. On unmount or revocation, release resources and pause unresolved edits.

Bind `tasks` once to a saved Protein. Refresh rows through native subscriptions. Trails can supply templates with named inputs. On explicit setup or refresh, a bounded [Lingua query](crates/engine/src/commands/script.rs) can propose a diff keyed by stable IDs. Preserve user overrides on rerun. Parsing or recovering a file never executes scripts, active controls, Karma rules or commands.

## How to extend sharing

**Publish** previews the selected items, behavior, missing inputs and exclusions. Send only the allowed projection for host validation. Offer an explicit smaller selection or a template if needed. Never upload the private definition, raw file diff, local profile, grants or recovery state.

**Propose changes** compares the current published selection against its last accepted host revision. Use `Action::Workspace` with `Preview`, `Propose` and `Review`. Show host-derived effects before submission. Renew approval if targets or effects change. Never forward local Record operations. Block proposals the host cannot apply atomically or distinguish from an already applied effect.

Apply the same rules to direct edits, tools, control events, file imports, automation and retries.

- A local grant confers no hosted rights. Require host authentication, audience membership, capabilities, permission ceilings, Record filters and change-specific checks. Preserve suspended Areas and controls. Recheck the original author's admission and rights on approval. A reviewer cannot lend authority. Reauthentication cannot revive a revoked proposal.
- Preserve the [ban on delegating the host's Fiote authority](crates/engine/src/workspace_sync/effects.rs#L379). Keep hosted Fiote, Karma and Geist edits unavailable unless the host can verify the initiating actor, delegation, binding revision where applicable and revocation through review and commit. Never submit them as the local operator.
- A viewer's local theme stays private. Shared token edits require a host adapter and permission over every affected item. Keep personal overrides separate from shared state. A color, position, label or visibility flag can reveal a restricted Record. Project only authorized inputs and consequences. Evaluate private indicators per viewer, discard them on access loss and exclude them from shared snapshots, history and exports. Block publication of derived values whose audience the host cannot verify.
- A layout grant cannot change an event destination, hide a required warning, simulate approval or turn a suspended control back on. Revalidate [declared endpoints and references](crates/engine/src/workspace_sync/adapters.rs#L296) after regrouping. Treat changes to a sensitive control's meaning, label or hit target as behavior changes requiring review. Keep consent surfaces outside the editable tree.
- Retain independent merges, conflict review, inert drafts and durable receipts. Never infer deletions from a filtered view. Apply the same redaction to previews, history, presence, policy, errors and receipts. On revocation, cancel queued requests and clear restricted views, caches and subscriptions. Reauthorize on reconnect. Merge incoming edits into a local copy only on request. An exported copy cannot be recalled.
- Prioritize faithful 2D geometry and text, then groups and pins. Require negotiated host support before expanding limits. Host a Todo only with authorized per-participant results and independent completion rights. Keep model document access and window sharing separate.

## Performance requirements

The shared Action path adds dispatch and validation to some UI edits. The greatest risks are waiting on the host, copying the whole scene and refreshing unrelated queries. First import and file writes add work. Dragging and typing should stay close to today's cost if the following conditions hold.

- Keep input, preview and rendering independent of Action replies, parsing, formatting and disk I/O. Coalesce previews. Submit one bounded mutation per gesture or settled edit. Bound queues, signal overload and never drop an accepted edit. Keep journal durability visible without blocking the next frame.
- Measure [canvas snapshot copies](crates/interface/src/canvas_host.rs#L347), the [journal trial clone](crates/journal/src/service.rs#L739) and [watched settings](crates/interface/src/saving.rs#L88). Index affected IDs, parent relationships and token consumers. A one-field edit should inspect only those dependencies. Cache schemas by owner version. Recheck authorization on every commit.
- Reuse [theme classes](crates/controls/src/theme.rs#L325) and [in-place restyling](crates/content/src/theme.rs#L282). A color change should repaint only affected consumers. A spacing or font change can invalidate layout and text. Coalesce live paint changes per frame. A theme switch is one Action and one sparse checkpoint, regardless of item count. Skip disk work for live outputs.
- Prepare bindings on install. Deliver only subscribed events through [bounded queues](crates/interface/src/geist/events.rs), with reserved capacity for cancellation and release. Keep model evaluation, file parsing, review and history serialization off the frame path. Never wait for a callback from a queue currently handling its own request.
- The [empty-facts fallback](crates/engine/src/actions.rs#L2370) can trigger broad query refreshes. Classify [canvas reads](crates/nucleus/src/canvas/validation/requests.rs#L11) correctly. A pure layout mutation still requires write permission. Notify canvas observers without refreshing unrelated Protein queries. Preserve [Fact invalidation](crates/protein/src/invalidation.rs) and access-change notifications for real data and policy changes.

**Measurement plan.** The [acceptance checklist](workspace-acceptance.md) records the measured scope and the limits of a headless run. Compare repeated release runs on identical hardware at 10, 100, 1,000 and 10,000 local placements. Exercise UI, Fiote, Geist, Karma and file edits with subscriptions active. Reuse [canvas timings](crates/host/src/performance/stages.rs#L540) and [invalidation counters](crates/host/src/performance/counters.rs#L4). Separate discovery and consent time, queue delay, visible feedback, Action receipt, journal acknowledgement and file lag. Measure theme switches, repeated single-token edits, nested rearrangement, cold import, warm restore, single versus split files, peak memory and bytes written.

Require next-frame gesture feedback at p95. Allow at most 5% regression in p95 and p99 frame times versus today's UI and p95 dispatch-to-receipt latency versus today's equivalent canvas Action. Keep the [ten moves under 10 KiB journal test](crates/interface/src/canvas_host/history.rs#L212). Require zero idle file writes, frame-path parses, unrelated Record refreshes for layout edits and lost acknowledged edits. Fix regressions in the common handler before rollout.

## Delivery order and acceptance

Start with one end-to-end case. Change a square's background using the inspector, the existing Geist component route, an approved Fiote request, a Karma-triggered binding and a Lingua diff. Trace the actual handler in each case. Require equivalent typed edits, visible results, journal deltas and undo for equal authority. Preserve distinct attribution and review. Include a blocked attempt through every route.

| Step | Deliverable | Ready when |
|---|---|---|
| 1 | Operation inventory and baseline | List each read, event, write, destination, permission and direct scene writer. Extend [Canvas](crates/engine/tests/canvas.rs), [Fiote](crates/interface/src/canvas_host/desk/tests.rs) and [Geist](crates/interface/src/geist/coverage_tests/component_tests.rs) coverage. Reject stale generations, unscoped calls, ambiguous targets, unauthorized batch members and revoked cached results. |
| 2 | Shared edits, themes and bindings | Run the background case. Extend [theme switching](crates/controls/tests/theme_switch.rs#L50) to prove stable row IDs, bounded style tables, reset and inheritance. Extend [Geist](crates/cell/tests/geist_karma.rs) and [Karma](crates/engine/tests/karma_geist.rs) tests for repeated firings, target substitution, loops, cancellation, paused bindings and restart. |
| 3 | Composition and Record effects | Move the toggle, ungroup, edit, undo, copy and reopen. Check the correct note toggles exactly once. Test repeated labels, cycles, broken links, pins, hidden inputs and unsupported extraction. Extend [Area tests](crates/engine/tests/area_transition.rs) for overlaps, stale previews, lost replies and interruption at each commit boundary. |
| 4 | Default persistence | Round-trip every component and field. Generate initial files from recovered state and workspace settings before retiring old readers. Test missing apps, unknown kinds, conflicts, disk failures, crashes, temporary isolation and performance gates. |
| 5 | Sync Castle and portable projects | Exercise timing, split, combine, interrupted saves, overlapping roots, [transfer](crates/cell/src/module_transfer/archive.rs) and [backup](crates/cell/src/owner_backup.rs). Restore on a fresh device without grants. Repeated setup preserves hand edits and adds no duplicates. |
| 6 | Shared adapters and catalog | Run [engine](crates/engine/tests/workspace_sync.rs), [crash](crates/engine/tests/workspace_crash.rs) and [network](crates/transport/tests/workspace_live.rs) suites throughout. Before enabling a new adapter, test two differently authorized guests, hidden data in styles, concurrent changes, review, reconnect, revoked authors and rollback. |
