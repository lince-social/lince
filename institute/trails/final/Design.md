# Design

[Interface](../Lince.lingua#design-primitives) · [Feature coverage](#coverage) · [Design primitives](#design-primitives) · [Visual standard](#standard) · [Core Castles](#sequence) · [Models and simulation](#models) · [Acceptance](#release) · [Live sessions](#desk)

**Refactor the working interface in place.** Keep every feature and make the work easier to see and control. At rest, the Record, conversation, board or other subject should dominate. Within a page, a person should be able to name the subject, see its state, predict the next action and find the way back.

The [verification record](../../../crates/interface/verification/design/coverage.md) records each run and its limits. The [Interface record](../Lince.lingua#live-interface-checks) owns the remaining human, hardware and independent service checks. A checked modeling task refers to the stated model and test conditions.

## How to start the refactor

**Work directly on `main` under the current [repository instructions](../../../AGENTS.md).** Keep each change scoped to a working task. Record the base revision, reconcile concurrent changes, repeat affected checks and push coherent commits. Keep unverified paths open in the [evidence report](#release).

**Run builds in GitHub Actions.** Prefer a debug build for development, desktop replays and visual review. Use release only when required, including performance measurements. Reuse a matching debug artifact across cases. Local focused tests are fine. Move heavy compilation, large suites and parallel runs to Actions whenever possible. Trigger workflows manually and wait for any tests you start.

The manual [Design checks workflow](../../../.github/workflows/design.yml) runs native component tests, Kanban dynamics, Area transitions, Transfer agreement checks and Fiote's request ledger alongside one debug desktop build. It uses the [repository's desktop image](../../../.github/test-desktop.sh) for software Vulkan. Download `design-captures` for `results.json`, settled frames and the generated `inventory.md`. Leave **Capture every default Store placement** enabled for a full review. Turn off the gallery alone to retain every desktop replay. Enable **focused** for a shorter retry of Command, Karma, Transfer, models and workspace editing. The inventory lists missing cases on a partial run. Open `defaults/index.html` inside the extracted artifact to compare Store entries, find a task or control by name and open any capture at full size. The gallery flags root controls outside the item, targets smaller than 24 × 24 and possible overlaps within a single coordinate system. A failure during the shared Store sweep stays visible while the registry still supplies independent previews. Use the [inventory](../../../crates/interface/verification/design/inventory.py) to check targets in the control trees sampled during tasks. Inspect rendered text, nested panels and scroll reach separately. A button can pass a bounds check while the answer it opens runs off the page. The [run history](../../../crates/interface/verification/design/coverage.md#verification-results) links failures to the checks that followed. The [route inventory](../../../crates/interface/verification/design/coverage.md#organ-routes) distinguishes source references, scripted coverage and outstanding live work.

Begin with the running application, its source and its tests. Inspect the real component in its workspace, including controls added by the host. **Never rebuild a Castle from a description, screenshot, mock-up or another agent's summary.** A sketch can answer a layout question. The existing implementation defines the features, their composition and their effects. Move or extract working parts incrementally. Keep each step usable.

For each component, capture the current workflow, reconcile the two inventories below, then refactor one task from entry to result. Verify it before moving on. Keep behavior changes, newly connected capabilities and visual changes distinguishable in review. Check the first shared change in a second component before applying it widely.

<a id="coverage"></a>

## Two conditions for completion

1. **Zero lost functionality.** Every existing task must remain reachable with its full range of inputs, shortcuts, permissions, side effects, failure handling and saved state. Preserve direct entry, advanced operations, customization, editable parts, automation and composition. A smaller default page can move detail to a named place. Dropping it, leaving a stub, reducing precision or making a visual imitation fails review.
2. **Zero disconnected user-facing capabilities.** Account for every backend feature intended for this interface, including features without controls today. Give each a working home in the component that owns the task. A schema entry, internal command, debug view, dead button or success message alone cannot establish coverage. An unassigned operation or a missing intended route blocks completion.

### Build the inventory in both directions

Keep one reviewable table per component alongside its cases. Start it **before** editing the layout and update it in the same change as the UI. Give each task a stable key. These are the columns to fill.

| Column | Required evidence |
|---|---|
| Task and subject | What the person wants, the stable object identity, acting Person or Cell, audience and relevant revision |
| Current access | Page, control, shortcut, search terms, direct opening, menus, gestures, accessibility name and state. Include conditional, remote, empty and expert paths. |
| Implementation | Owning builder and parts, settings and subscriptions, adapter, exact read or action, grants, response and durable effect |
| Proposed home | Page and control, other entry points, what remains in sight, when the action is available and how to get back |
| Preservation | Defaults, limits, state owner, draft, focus, undo or recovery, persistence, linked targets and the expected effect on other views |
| Proof | Base and candidate revisions, replay or live procedure, matched frames, independent readback, refusal check, status and any gap |

- **From the interface**, walk the [Store catalogue and placement paths](../../../crates/interface/src/store.rs), existing workspaces, settings, commands, contextual entry points and host additions. Trace each control through the [adapters](../../../crates/interface/src/adapter) to the actual result. Include actions available only after a reply, selection, grant, prior step or specific hardware.
- **From the backend**, enumerate [Engine actions](../../../crates/engine/src/actions.rs), [commands](../../../crates/engine/src/commands.rs), [Protein reads](../../../crates/protein/src/lib.rs), service operations, supported variants and results. Compare them with the adapter and the reachable UI. Inspect product requirements and working clients to establish intent. Repeat the comparison against the final merge base to catch newly added features.
- Assign one primary home per task. A second Castle can open it with the subject already selected and a return path. Record any internal-only primitive with its purpose and caller. Keep service internals, privileged maintenance and deliberate refusals protected. A missing signer, grant, device or provider needs a truthful unavailable state and a route to the prerequisite where permitted. Never relax authority to make a control work.
- Mark each row **preserved**, **connected**, **delegated**, **internal** or **open**. Require proof for the first two, a tested round trip for delegation and a rationale for internal use. Uncertain intent stays open. Reconcile the rows against both inventories, including removed controls and added backend variants. No silent omissions.

Report both counts with their denominators. **Preservation** measures existing tasks still working out of all existing tasks. **Coverage** measures intended user-facing capabilities reachable through a verified route out of all intended user-facing capabilities. Both must reach 100% for the batch. Compare the actual keys too. Adding a feature cannot offset losing another.

### Implementation and review

| Task | Evidence in the current implementation | Required outcome |
|---|---|---|
| Exchange a pairing code | [Identity and pairing](../../../crates/sync/src/organ/overview.rs), [Add contact](../../../crates/sync/src/organ/pairing.rs) and the [Organ adapter](../../../crates/interface/src/adapter/sync/organ.rs) already cover display, paste, file and camera paths. | **List cameras** requests names and device numbers only on demand in both pairing and device enrolment. Choosing a camera updates the number. **Scan** fills the intended field for review. Confirm that cancellation preserves the draft and only **Add known contact** pairs once. |
| Recover a saved message | At `fbaecd7aa` the adapter listed `mailbox-retry-saved` and the [Engine](../../../crates/engine/src/actions/dispatch/mailboxes.rs) handled it. It was the sole action among the adapter's 47 with no corresponding name in the Sync UI. | [Mail → Saved messages](../../../crates/sync/src/organ/pages.rs) now offers **Retry recovery** for eligible rows. The [test](../../../crates/sync/src/organ/tests.rs) verifies the submitted UID and replacement list. Test an actual quarantined message and stale refusal before closing live review. |
| Inspect a rule's history | The original double-click and lesson link open a following query for a single Record. Its [test](../../../crates/life/tests/karma_panels.rs) was disabled while a visible entry point was missing. | Each row now offers **History**. Keep double-click, keyboard navigation, live updates and cancellation on close. |
| Prepare a transfer | The [Engine tests](../../../crates/engine/tests/transfer.rs) require direct creation and certain direct edits to be refused. | Guide people through the supported draft and invitation paths. Verify an unavailable action explains the prerequisite and leaves the draft unchanged. |
| Set a private receiver formula | The [occurrence projection](../../../crates/protein/src/transfers/occurrences/mod.rs) supplies the receiver and `set_application_formula` permission. The [Engine](../../../crates/engine/src/actions/dispatch/transfers/applications.rs) checks the signer. | Open **Transfer details → Occurrences → Set private formula** as the receiver. Check the example result before saving. Recheck the choice, version and capability. The [exchange policy](../../../crates/store/src/transfer_accounting/binding.rs) takes precedence. Verify that changing a formula leaves the public agreement and settlement untouched. |
| Move a Kanban card | The [board](../../../crates/interface/src/canvas_host/kanban.rs) composes a Protein source Area and seven column Areas of Influence. | Keep the real Areas, filters, layout, gestures and enter/leave effects. Inspect the Record after a move and the Areas after saving and reopening. A board of lookalike lists fails this test. |

Matching names help find candidates. Only an actual journey can prove the path works. The following section reproduces the design primitives from the **Interface** record in [Lince.lingua](../Lince.lingua#r_99NWECF19VKV94HQQ3G3ASMC4M). Keep the two copies aligned when the primitives change.

## Design primitives

[Open design work](#sequence) · [Interface](../Lince.lingua#design-primitives) · [Laboratory](#laboratory)

At rest, give the work the most space. During an action, keep the target, proposed change and consequence together. Afterwards, show what took effect and how to recover. Someone joining midway should be able to tell which object will change if they press Enter.

### Where a change belongs

| Layer | Reuse | What the caller decides |
|---|---|---|
| Theme | [Tokens and presets](../../../crates/presentation-models/src/tokens.rs), [resolution](../../../crates/controls/src/theme.rs), [Content](../../../crates/content/src/theme.rs) | Which role expresses the state and where an override ends |
| Control | [Shared look and layout](../../../crates/controls/src/look.rs), [icons](../../../crates/controls/src/icon.rs), [dropdown](../../../crates/controls/src/dropdown.rs), [popup](../../../crates/controls/src/popup.rs), [text selection](../../../crates/content/src/text/select.rs) | Name, value, range, permission and effect |
| Component | [Panel parts](../../../crates/components/src/parts.rs), [Record kit](../../../crates/records/src/kit.rs), [Fiote forms](../../../crates/fiote-castle/src/session/settings/parts.rs) | Subject, reading order, state ownership, commitment and recovery |
| Workspace | [Inspector](../../../crates/workspace/src/component.rs), [canvas operations](../../../crates/interface/src/canvas_host/desk/edits.rs) | Selection, grouping, authority, persistence and undo scope |

Use the smallest existing builder that owns the behavior. A recurring defect in two consumers is a reason to look for a shared fix. A domain rule such as when a transfer becomes binding belongs in the component.

### Controls

#### Labels, values and text

- Give each input one visible caption or an unambiguous shared heading. Match its accessible name. A placeholder may illustrate a value. Keep the label and unit readable after typing. Two equal numbers must still be distinguishable.
- Size a short value for its sign, precision and unit. Let paths and prose use remaining width. Preserve parsing, precision, limits and the full editable value when space runs out. Leave an invalid draft in place with a specific correction.
- Use shared type roles, padding, gaps and hit areas. Apply scale once. Keep glyphs legible over the actual surface. Use named icons with a keyboard route.
- Make readouts, errors and messages selectable and copyable. Check accents, emoji, line breaks and exact clipboard content. Preserve links, secret fields and deliberate drag handles. [Message text](../../../crates/boards/src/threads/message.rs) and [the text case](../../../crates/interface/cases/design-system-text.case) are examples.

#### Selection, focus and input

- Show the chosen value, keyboard focus and pointer hover independently. Test three different rows at once. Pair selected ink with the resolved fill in all four presets and after local overrides. The [current automated selection check](../../../crates/interface/src/driver/run.rs) uses 3:1. A higher threshold remains a design decision.
- Pressing a trigger twice closes its menu. Escape dismisses the top layer and returns focus to its trigger without changing the value. Enter applies the displayed choice once. Tab follows visible reading order and skips hidden or clipped destinations. Keep the last row reachable by keyboard and pointer.
- Match the hit area to the painted control, including edges. A tooltip, title or overlay must never redirect a press to the item underneath. Keep the caret, draft and reading position stable while data arrives.

#### Navigation and fit

- Keep the current destination identifiable. Separate places from filters, commands and information. Use the person's task words in search. Keep expert commands and existing direct paths available.
- Move optional detail behind a named route. Keep identity, audience, unsaved work, missing prerequisites and unresolved failures in view when they affect the next action.
- Wrap or condense a secondary control before displacing the subject. Give the active page a clear scroll owner. Preserve its position, selection, drafts and focus across resize, language changes and a round trip to another page.
- Resize the component as well as the viewport. A camera crop can hide a control without exercising its layout. Test one pixel either side of the first wrap.

#### Results and recovery

- Distinguish a draft, a saved setting, an operation in progress and a confirmed result in words. Bind the result to the object, revision and input that produced it. A successful settings save is evidence only about those settings.
- Show a previous result with its age or source when the current operation fails. Keep the error, retry and cancellation near the affected action. Prevent duplicate submissions and late replies from overwriting newer work.
- Before sharing, show source, destination, direction, acting identity and whether future edits propagate. Distinguish a copy, a continuing sync, a proposal and a confirmed transfer. Keep grants and explicit confirmation intact.
- Honor each command's existing scope. Cancel, Clear, Reset and Undo can affect different things. Verify the actual result independently, including after reopening when persistence is promised. Never erase another person's later edit.

#### Composition

| Task | Keep together | Put within reach |
|---|---|---|
| Read a Record | Title, prose, disambiguating identity, audience, unsaved state | Metadata, empty properties, extensions |
| Edit a rule | Target, condition, threshold and unit, consequence, live state | Limits, history, alternate rule types |
| Run a study | Specimen, revision, focused dimension, last result with units, phase and Stop | Arrays, receipts and replay identifiers |
| Edit a Sand | Subject, caret or selection, bounds and named handle in Edit | Properties, advanced styling and source |

For groups, make the destination of every action inspectable. An independent copy responds locally unless an explicit broadcast is intended. Save the intended members and verify targets on reopen. Keep the camera recoverable after a temporary move.

### Laboratory

Open **Laboratory → Design system** for [isolated controls](../../../crates/interface/src/driver/panel/design_system.rs). Use the [Store gallery](../../../crates/interface/src/gallery.rs) for miniatures and [Showoff](../../../crates/interface/src/driver/showoff.rs) for whole objects.

| Question | Replay |
|---|---|
| Can I find the example, inspect the builder and reset only the example? | [Catalogue](../../../crates/interface/cases/design-system-catalogue.case) |
| Which item is chosen, focused or under the pointer? | [Dropdown](../../../crates/interface/cases/design-system-dropdown.case), [rows](../../../crates/interface/cases/design-system-rows.case), [popups](../../../crates/interface/cases/design-system-popups.case) |
| Do units, precision, invalid drafts, local overrides and reset survive? | [Fields](../../../crates/interface/cases/design-system-fields.case), [slider](../../../crates/interface/cases/design-system-slider.case), [color](../../../crates/interface/cases/design-system-color.case), [dates](../../../crates/interface/cases/design-system-dates.case) |
| What will this do and what actually happened? | [Actions](../../../crates/interface/cases/design-system-actions.case), [text](../../../crates/interface/cases/design-system-text.case), [progress](../../../crates/interface/cases/design-system-progress.case) |

### Adoption

1. Reproduce the smallest current failure. Prioritize wrong targets, lost work and misleading success, then legibility, discovery and space for the subject. Historical captures suggest questions. Current behavior decides the fix.
2. Keep shared examples independent of accounts, devices and network access. Verify a second caller, such as [Protein](../../../crates/records/src/protein.rs) and [Theme](../../../crates/workspace/src/customization.rs) for selection. Preserve the nearest working case. Include the [Ailuros checks](../../../.github/workflows/ailuros.yml) when affected.
3. Check default placement, narrow and wide sizes, larger type, English and Brazilian Portuguese, Dark, Light, Moss and Comfy Pink. Exercise pointer and keyboard, empty and populated states, loading, refusal, retry and return.
4. Pair a behavioral assertion with a settled rendered frame at the same size, camera and input. Check clipped edges and legibility against the actual background. Record revision, reproduction, outcome and any untested condition. A control tree alone cannot establish visual quality.
5. Correct a broken invariant independently. If two arrangements both preserve the task, take the smallest remaining choice to the [live session](#desk).

<a id="standard"></a>

## The Lince visual standard

Use the same visual language across the application. Let the shape of the work determine the layout. A board needs space for cards, a conversation needs readable messages and a settings page needs a stable column of controls. All three should make selection, ownership and consequences equally clear.

Use the [shared builders](../../../crates/controls/src/look.rs) where they fit. Use `page_header` to keep Back and the current destination together, `section_heading` for a task within a page and `form_column` inside a wrapping row for related inputs. Use `split_view` for a list and detail that need to stay mounted when stacked. Use `primary_button` for an available primary action and `action_button` when availability changes. A control with its own handler can share `bind_action_style`. Keep authority and pending checks in the handler.

### Give every page a job

Before moving controls, name the page and finish this sentence in the design notes. *I am looking at ___, I can ___ here, and afterwards ___ will change.* If the subject, audience or commitment changes, consider a separate destination. If two values must be compared, keep them together.

| Situation | What to show first | Where the rest goes |
|---|---|---|
| Manage a collection | Meaningful counts, exceptions, a way to find an item and the main creation action. Each row identifies one object and its state. | Open a row for that object's details. Give independent tasks their own named destinations. |
| Read or work on one subject | Its name, distinguishing detail, content and current state. Keep the relevant action next to the content. | Open properties or history in context. Return to the same subject, selection and scroll position. |
| Change something | Target, existing value, editable value, validation and one clear commitment. Make immediate settings distinguishable from drafts. | Put unusual options behind a disclosure. Keep permission, cost, audience and destructive scope visible before committing. |
| Compare or monitor | Aligned quantities, units, provenance and time. Keep the current phase, next decision and any Stop control in view. | Put traces, technical identifiers and full receipts within reach. Preserve the last valid result through failure. |
| Compose on the canvas | The actual Sands, Areas, content and relationships. Reveal editing handles when editing. | Inspect the selection in Edit. Keep ordinary use free of authoring controls that have no current effect. |

- Use short task names consistently in titles, Store, search, help, keyboard destinations and accessible names. Use nouns for places, verbs with objects for actions and specific words for status. **Mail**, **Retry recovery** and **Waiting for a carrier** play different roles. Use the [language catalogue](../../../crates/i18n/src/lib.rs), preserve existing translations and fallback behavior, and check task words and synonyms in English and Brazilian Portuguese.
- Put Back, the current page and its subject on a predictable leading edge. Reserve the opposite edge for page actions. Keep frequent destinations visible and group the rest in **Pages**. A tab changes destination, a filter changes the current list and an action changes something. Never disguise one as another.
- Make the next likely action prominent. A reading page may have none. Keep repeated row actions quiet, rare commands close to their object and dangerous actions separate. Use a choice for mutually exclusive values, a toggle for an immediate binary setting and a form for a change requiring review. Avoid repeated forms that differ only by the selected object.
- Minimize chrome, explanatory paragraphs, duplicate headings and empty boxes. Use a precise label, value or short consequence at the decision point. Long-form content belongs to the person doing the work. Keep paths, exact values and expert commands copyable or inspectable. A shorter display must still permit full editing.
- Preserve quick access. Record the activation count, keystrokes, scrolling and focus changes for the frequent path before and after. Keep direct shortcuts. If simplification adds a detour, restore a direct route or show an observed benefit without losing the original capability.

### Geometry and typography

Use [shared dimensions and builders](../../../crates/controls/src/look.rs). Numbers here identify today's defaults in logical units. Bind the named values in code so scaling, themes and local settings keep working.

| Part | Starting point | Layout rule |
|---|---|---|
| Frame and groups | `CASTLE_PAD` 8 and `CASTLE_GAP` 6, or `PANEL_PAD` 10 and `PANEL_GAP` 8 | One outer inset. Align title, section, row text and the start of the form. Avoid padding a frame again inside every section. |
| Rows and fields | `ROW_GAP` 8 across and 6 down, `COLUMN_GAP` 8, `INPUT_PAD` 4 | Share baselines and control heights. Align labels and value starts across related rows. Give prose and paths spare width. Align comparable numbers on their trailing edge and keep units adjacent. |
| Reading order | `TITLE` 20, `SECTION` 18, `LEAD` 16, `SUBTITLE` 15, `BODY` 14, `SMALL` 13, `STATUS` 12, `INPUT` 16 | Use a clear title and only the levels needed. Reserve the smallest size for secondary detail. Measure actual glyphs, line height and wrapped lines, including accents. |
| Controls | `BUTTON_PAD` 8 × 5, `BUTTON_MIN_H` 30, `FOCUS_PAD` 4 | Center icons optically with labels. Let taller text grow the row. Keep hit areas separate and leave room for visible focus on the first and last items. |
| Boundaries | `EDGE`, `RADIUS`, `BORDER`, `DIVIDER`, `TABLE` and the surface's own visual | Use spacing first, a divider for a real partition and a border for a control or meaningful boundary. Avoid doubled strokes, nested cards and decorative outlines. Check edges at fractional scale. |

At narrow widths keep subject and value visible. Wrap secondary actions as a group, stack fields with their labels and move a detail pane to a returnable page. Keep table relationships in a labeled row layout or a deliberately scrollable grid with its identity column in view. At wide widths align a list and detail pane where they help comparison. Cap reading width and leave useful space to the canvas. Never shrink type or delete controls to pass a screenshot.

### Color and interaction

Resolve roles through the current item's theme. The default neutral surfaces and purple accent come from the preset. Respect local overrides, user-authored styles, reset scope and specialized palettes.

| Meaning | Native treatment |
|---|---|
| Castle, panel and canvas | `Surface` with `Ink` for the working panel, `MUTED` for supporting text. Keep `CanvasBackground`, `CanvasGrid` and `TableGrid` in their respective contexts. |
| Sand and spatial relationships | Use `SandBackground`, `SandInk`, `SandBorder`, `Roundness` and `BorderWidth`. Use `Connections` and `ConnectionFill` for editing links. Preserve domain encodings such as clock events and Record color rules. |
| Ordinary, primary and destructive actions | Prefer `action_button` with `Normal`, `Primary` or `Destructive`. A primary action uses `Accent` with resolved readable ink. A destructive action names the loss and uses `DANGER`. Keep disabled appearance, semantics and event handling in agreement. |
| Choice and focus | Use the existing choice builder or `bind_button_selection`. Distinguish persistent selection, transient hover and the keyboard focus indicator. Resolve the ink again on the actual combined background. |
| Status and correction | Use text and a recognizable cue. Reserve `Warning` for risk or attention and `Error` for failure or destructive scope. Confirm success with a concrete result such as **Saved North test**. Avoid arbitrary green, red or brand fills. |

**Accessibility targets for the refactor.** Use the W3C guidance as a reference for native Lince. Aim for at least [4.5:1 for ordinary text](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html) and [3:1 for essential graphical cues and control boundaries](https://www.w3.org/WAI/WCAG22/Understanding/non-text-contrast.html) against adjacent colors. Measure resolved foreground and composited background, including hover, selection and custom accents. For opaque colors, the [theme](../../../crates/content/src/theme.rs) applies 4.5:1 in `readable_text_on` and 3:1 in `readable_on`. The [Organ preset test](../../../crates/sync/src/organ/tests.rs) covers selected pages and primary actions. Check translucent layers in the rendered frame. The 3:1 selection check alone cannot demonstrate ordinary text readability.

Give standalone controls at least 24 × 24 logical units of unobstructed target area. Use [`look::MIN_TARGET`](../../../crates/controls/src/look.rs) for compact controls. Center a small glyph inside the target. Allow more room for touch, using the [target size guidance](https://www.w3.org/WAI/WCAG22/Understanding/target-size-minimum.html) as a reference. Keep [focus visible](https://www.w3.org/WAI/WCAG22/Understanding/focus-not-obscured-minimum.html) through scrolling and overlays. Provide a keyboard path for drag or hover actions. Expose role, name, value, selection, expansion, disabled state and meaningful changes to assistive technology. Announce an error once without stealing focus. Never rely on color, motion or a tooltip alone.

### State and recovery

Keep view state with the view, drafts with the intended object and authoritative data with its existing owner. Key pending work to the initiating object, revision and request. Recheck them on completion. A delayed response cannot retarget an edit, clear a newer draft or navigate away from another page.

Distinguish first load, empty collection, no matches, offline, stale data, permission refused and failed refresh. Give each a useful next step. Retain safe content and show its age when appropriate. Use explicit confirmation for consequential, irreversible actions and the existing undo path for reversible edits. State precisely whether an action affects one view, an underlying Record, a shared group or another Person.

<a id="sequence"></a>

## Component plan and order

Track **everyday Castles and Sands** separately from **modeling tools** and **example models**. Count each workflow once in its own group. A motor example earns no coverage for Command, Karma, Transfer or a general mechanism. Preserve specialized tools and their numerical references. Prioritize the main components and the ability to create previously unknown objects.

Start the [Sync live review](#sync) independently. Use **Organ** as the first complete pass through the inventory, rendering checks and [owner trial](#pilot). Carry the verified patterns into Sync, Record and comparisons, then Karma and Transfer, Fiote, Edit and simple Sands. Check Kanban and its dependencies whenever a shared change touches them. Extend the review to [all default components](#defaults).

The names below describe proposed destinations. Keep existing names and routes where they already work. A section, inspector or disclosure can serve a focused task without adding another page. Each batch starts with the actual code and ends with a working round trip. These examples seed the inventory. They cannot substitute for it.

[Shell](#shell) · [Command](#command) · [Organ](#organ) · [Sync](#sync) · [Record](#record) · [Build a model](#models) · [Comparisons](#comparisons) · [Karma](#karma) · [Transfer](#transfer) · [Fiote](#fiote) · [Edit](#edit) · [Sands](#sands) · [Kanban, Protein and Todo](#kanban)

<a id="shell"></a>

### Shared shell, search and Configuration

- **Find and open.** Compare the [Store](../../../crates/interface/src/store.rs), [Edit panel](../../../crates/workspace/src/edit.rs), palette, shortcuts and [Configuration](../../../crates/spaces/src/configuration.rs). Route task words to the correct page. Keep the saved-component **Organ** entry distinguishable from **Organ Castle** for contacts. Preserve expert placement, direct opening and links from other components.
- **Back.** The [Organ header](../../../crates/sync/src/organ/navigation.rs) and [Sync header](../../../crates/sync/src/castle.rs) use [Previous](../../../crates/controls/src/icon_art.rs) to return to a page. Reserve overlapping squares for **Send to back** in the [workspace toolbar](../../../crates/workspace/src/item/bar.rs). Preserve the accessible name, focus return and the stacking command's icon.
- **Behavior controls.** Inspect [Geist's controls](../../../crates/interface/src/geist/sync.rs) in the mounted Castle. At 363 px, keep **Prepare next action** below the primary content. Show Cancel only during preparation and Stop only while watching. While preparing or watching, surface the target, status, expiry and applicable Cancel or Stop control. Preserve review, withdrawal, authority boundaries and [existing tests](../../../crates/interface/src/geist/coverage_tests/sync_tests.rs).
- **Local settings.** Keep device, interface and language preferences distinct from editing a contact or sharing with another Cell. Check search, direct navigation, reset scope and return to an unsaved form after switching language or theme.

<a id="command"></a>

### Command Castle

- [x] **Find and create.** Keep title and slug search, keyboard opening, shell draft and cancel together. Identify the match Enter opens. Distinguish creating a Command from executing it. Preserve pending drafts after a refusal, detour or late reply and prevent duplicate creation.
- [x] **Edit and run.** Keep the selected Command, language, editor choice, directory, save status and execution target clear. Preserve Bash, Lingua, checking, suggestions, undo, input, stop, credits and the output toggle. Make Run unavailable while starting or running. Never let the displayed directory differ from the submitted directory.
- [x] **Activity.** Retain running and finished processes, identity, outcome, output, terminal input and retention limits. Check [a Lingua run](../../../crates/interface/cases/lingua-command.case) and [restart](../../../crates/interface/cases/lingua-command-reopen.case). Check narrow and full size, refusal and removing a running view.

<a id="organ"></a>

### Organ Castle

Build on the [overview](../../../crates/sync/src/organ/overview.rs) and [navigation](../../../crates/sync/src/organ/navigation.rs). Keep **Organs**, **Nearby** and **Add contact** directly reachable. Keep independent destinations in **Pages**.

| Destination | Focus and preservation |
|---|---|
| **Organ overview** | Show this Cell, contacts and saved addresses. Align identity, connection, trust, sync direction and device state. Search by name, address or UID. Show the result count and keep the selected UID across filtering and reordering. Put Reconnect by the connection. Show **Register Organ** for saving an address. Keep address editing and confirmed deletion separate from forgetting a contact or revoking a device. |
| **Organ details** | Keep the selected Organ visible. Preserve [Identity and pairing, Login access, Sync and delivery, Record sharing and File Sync](../../../crates/sync/src/organ/pages.rs), including trust, conversation, shared workspace and Record links. Show who can see what and which way changes flow. At the registered size, keep the name and address aligned beside one another with both actions visible. Stack the [address fields](../../../crates/sync/src/organ/address.rs) without clearing either draft when the panel narrows. |
| **Nearby Cells** and **Add contact** | Distinguish discovering a Cell, connecting by UID and pairing a known contact. Keep pairing code, optional QR input, local name and explicit commit together. Open camera choices on demand. Keep the displayed invitation reachable from its identity. |
| **My devices** | Lead with roster and current Cell. Separate creating or joining an identity, enrollment, rename, revocation, Karma execution and root key operations. Show the affected device, prerequisites and recovery implications before commitment. |
| **Mail** | Lead with activity and problems. Separate saved-message recovery, outgoing copies, requests, carriers, pickup points and invitations. Select the relevant Organ once and retain expert UID entry. Distinguish local queue, server acceptance, receipt and read state where known. |
| **Discovery** and **Public profile** | Separate finding announcements, managing posts, drafting, requests and private replies. Map [social operations](../../../crates/nucleus/src/social.rs) to the [forms](../../../crates/sync/src/organ/discovery.rs) and [result actions](../../../crates/sync/src/organ/answers.rs). Check saved searches, Ask contacts, services and operator tools by role. Show audience, anonymity limits and withdrawal effects before publishing. Keep profile image, claims and identity controls with the profile. |
| **Local settings** and **About Organ Castle** | Keep local configuration scoped to this Cell. Keep credits and licenses discoverable away from the active form. |

Verify [address creation, editing, cancel, deletion and pairing drafts](../../../crates/interface/verification/design/organ-overview.case), then real QR, stale replies, refused operations and the [unaided trial](#pilot). Test two similarly named Organs and a disappearing selection. Show the current address beside the draft if a saved value changes. Recheck the UID and current address when confirming and dispatching. Never fall back to modifying the first row.

<a id="sync"></a>

### Sync Castle

Keep the [existing routes](../../../crates/sync/src/castle.rs) and [process identities](../../../crates/sync/src/castle/processes.rs). Start at 520 × 540.

- **Sync** shows source, destination, direction, what propagates, last confirmed check, pause and outstanding conflict. Keep unresolved conflicts visible when paused items are collapsed.
- **Add sync** distinguishes the personal folder, named folders and installed plugins. Keep **Create paused**, **Create and start** and **Cancel** in one group. Focus the field that needs correction. Keep the [folder draft](../../../crates/interface/verification/design/sync-setup.case) through validation and a visit to Activity. Repeat setup in [Brazilian Portuguese](../../../crates/interface/verification/design/sync-pt.case).
- **Sync details** keeps status, editing, pause or resume, history and removal with one process. Explain exactly what removal leaves behind. Require a fresh confirmation if the selected folder, its status or the pending delivery counts change. Retain the selected folder grant, paused state and matching preview required for publication.
- **Activity** leads back to the affected item. Preserve **Sources**, **File exchange**, **Pending offers**, **Plugins**, **Shared workspaces** and **General settings**. Keep one-time work separate from continuing synchronization. Verify the selected host survives an [Organ handoff](../../../crates/interface/src/adapter/sync/workspace.rs).

The [independent Sync trial](../Lince.lingua#observe-without-hints) covers real conflicts, process identity, propagation and recovery.

<a id="record"></a>

### Record Castle and Record views

- **Find or create a Record.** Keep the [existing fields and matches](../../../crates/records/src/create.rs) together. Make the difference between opening a match with Enter and explicitly creating a new Record unmistakable. Preserve filters, assertions, keyboard selection and the draft after Escape or a failed create.
- **Record.** Give title and body the reading space. Keep identity, audience and pending edits visible. Group quantity, slug, assertions, planning, assignees, dates, estimates, timers, work logs and threads in the [existing view](../../../crates/records/src/view.rs). Preserve full, description, call and Fiote arrangements. Reveal empty properties on demand.
- **Properties and related work.** Preserve schema and extension editing, links, rich content, assignment history, Trust and simulation entry points. Trace [actions](../../../crates/records/src/actions.rs) through the [adapter](../../../crates/interface/src/adapter/records.rs). Distinguish changing the Record from renaming or removing one presentation.
- **Prove it.** Open two Records with the same title and two views of one Record. Edit one field, change the selection during a reply, undo a presentation change and reopen. Check real data, both views and which revision received the edit. Start with [direct opening](../../../crates/interface/verification/design/25-record-direct.case) and [Escape](../../../crates/interface/verification/design/25-record-esc.case).

<a id="models"></a>

### Build a model without changing Lince

**A new arrangement of supported physical primitives must be authorable, inspectable, simulatable, reusable and shareable as data.** Keep numerical laws in the appropriate engine. A native Castle can edit many definitions. An optimized preset must leave a route to the underlying primitives. Document genuinely unsupported physics and approximations. Never execute arbitrary code when loading a definition.

Use the same acceptance conditions for models built by hand, generated externally and supplied with Lince. Keep revisions of definitions distinct from per-instance state and simulation history. Start with the existing [Ailuros library](../../../crates/interface/src/driver/ailuros_project/library/behavior), [assembly editor](../../../crates/interface/src/driver/ailuros_project/assembly.rs), [dynamics](../../../crates/dynamics/src/jointed.rs) and [network solver](../../../crates/network-solver/src/lib.rs).

Try the [editor walkthrough and generated carriage](../../../crates/laboratory/examples/mechanisms.md). One **Mechanism editor** placement owns one portable definition. **Motion** controls the run, **Bodies** defines parts, **Joints** connects them, and **Model** handles revisions, copying and import. Generated inputs use the same [validator and solver](../../../crates/laboratory/src/mechanism.rs) as edits in these pages. The [numerical tests](../../../crates/laboratory/tests/mechanism.rs) are separate from the [desktop authoring](../../../crates/interface/verification/design/mechanism.case) and [restart](../../../crates/interface/verification/design/mechanism-reopen.case) checks.

The current model supports uniform boxes at rest. A workspace copy uses item bounds. An assembly copy uses boxes at zero travel, omitting nested or keyed mates by refusing the unsupported conversion. A revolute joint accepts a DC winding with back EMF. Winding losses heat one thermal mass with fixed electrical resistance. Use Ailuros for arbitrary circuit topologies and its native assembly for precise geometry. Record unsupported laws and approximations with the evidence for each model.

#### Definition and placement

- [x] M1. Define a versioned portable model with stable part identities, explicit units, dimensions, material or measured mass, initial pose, connections and parameter values. Round trip without lossy conversions.
- [x] M2. Route editing, imports, generated data, presets and reopening through one validator per format. Reject unknown fields and unsupported versions, oversized graphs, invalid numbers, dangling endpoints and incompatible connections. Keep the last usable model and the rejected draft.
- [x] M3. Start blank, add, inspect, change, duplicate and remove bodies without adding a Store entry. Show dependent connections before removal. Preserve untouched parts and references through edits.
- [x] M4. Use selected workspace geometry and Ailuros occurrences as inputs. State scale, collision approximations and whether the operation copies or links. Keep the original editable and safe on cancellation.
- [x] M5. Save, export, import and place a custom model twice, then twenty times. Exercise different inputs. Verify independent running state, explicit revision changes, reset and restart.

#### Dynamics and interaction

- [x] M6. Author arbitrary body pairs, anchors, axes and travel limits. Exercise fixed, hinge, slider, cylindrical, planar and spherical connections and invalid configurations. Preserve assembly mating, fit checks and wheel studies.
- [x] M7. Configure gravity and contact, choose a fixed support and apply a push. Start, pause, step, resume and reset the real solver. Check motion, limits, mass, energy where applicable and repeatability against physical expectations.
- [x] M8. Show movement on a stable scale, with the selected body, joints, elapsed time and measured state. Drag and release a body, offer equivalent keyboard controls and test invalidation on edits. Bound work per update. Stop work for idle, removed and inactive instances.
- [x] M9. Build the five-piece hanging mechanism from a blank workspace. Observe oscillation after a push, change a joint and gravity, save and reopen. Exercise another topology with the same editor and engine.

#### Cross-domain behavior and reuse

- [x] M10. Author a reusable circuit with ports and parameters. Test resistor, capacitor, loading, transient behavior, invalid mappings and export/import with the [component case](../../../crates/interface/cases/ailuros-component-behavior.case) and [sheet](../../../crates/interface/cases/ailuros-commodity-sheet.case).
- [x] M11. Connect electrical output to a chosen mechanical joint. Return speed to the electrical calculation. Observe load, current, direction and heat under running, locked and unpowered conditions. Check signs, units, timestep and model limits.
- [x] M12. Route dissipated power to a thermal model and validate temperature and cooling against a reference. Distinguish one-way coupling from feedback. Retain [existing studies](#comparisons).
- [x] M13. Inspect inputs, outputs, dependencies, controls and assumptions of user-created models without a new custom panel. Check stale results, corrections, copy isolation and restart through the desktop.
- [x] M14. Preserve preconfigured motor, filter and arm workflows. Expose the corresponding editable arrangements wherever representable. Verify existing controls and results separately from authoring a new component.
- [x] M15. Compare main Castles and modeling tasks separately in the [evidence report](#release). Keep physical, account and unaided checks open until actually observed. Delete this roadmap only after every task is verified and durable evidence and the design primitives remain discoverable.

<a id="comparisons"></a>

### Comparisons and studies

- **Compare lamp behaviors.** Preserve the [two working variants](../../../crates/interface/src/driver/compare_behaviors.rs). Align input, unit, output link and result for A and B. Mark edited, previewed and adopted revisions. Keep Preview, repair, Adopt and Discard distinct. Change A after preview, switch to B, repair a broken link and [verify the adopted value](../../../crates/interface/cases/design-lamps.case) [after reopening](../../../crates/interface/cases/design-lamps-reopen.case).
- **Electrothermal feedback.** Pair the [one-way and feedback temperature rises](../../../crates/laboratory/src/thermistor.rs) in K with the [inputs](../../../crates/interface/src/driver/thermistor.rs) and revision that produced them. Separate steady-state references, current in A and energy in J. Keep the last accepted [study receipt](../../../crates/interface/src/driver/science_study.rs), source and replay details accessible. Edit inputs, stop or fail a run and verify the previous reading stays correctly attributed. Repeat the [heat study](../../../crates/interface/cases/design-heat.case) and affected [Ailuros checks](../../../.github/workflows/ailuros.yml).
- **Specialist benches.** Group related values with persistent names and units. Validate against the model's limits before dispatch and preserve the last accepted result while an edit needs correction. Exercise [electrical, motor, hatch, lamp and simulated device controls](../../../crates/interface/verification/design/benches.case) and test both [channel input rejection](../../../crates/interface/verification/design/29-pipe.case) and the [numerical reference](../../../crates/laboratory/tests/workspace_references.rs). Report any unavailable worker separately.

<a id="karma"></a>

### Karma Castle

- **Rules.** Keep the [working table](../../../crates/life/src/karma.rs), search, live readings, inline editing, multi-selection and batch commands. Align name, slug, condition, threshold and consequence. Distinguish a paused rule from execution disabled or unavailable on this Cell. Clearing a search returns keyboard focus to the filter. Disable batch actions when they have no eligible target. Reveal a column explanation from the keyboard or a click without clearing a selection or draft. Keep explanations within the visible width when the table scrolls horizontally. Resize with help open and check the final line.
- **Rule details.** Show the actual target, source field, comparison, threshold with unit and resulting action together. Preserve linked fields, suggestions, validation, simulation and history. Keep advanced expressions editable. Preview effects on disposable data with execution disabled.
- **Scheduled changes, Commands, Behaviors and Ailuros.** Keep these distinct from editing a rule. Trace scheduling and execution through the [adapter](../../../crates/interface/src/adapter/life/karma.rs). Keep frequency editing in [Frequency Castle](../../../crates/life/src/frequency.rs), with a return route to the originating rule. Preserve time zone, recurrence and execution authority.
- **Prove it.** Start with five on hand and two promised. Reveal which quantity the rule reads before and after agreement and confirmation. Test an invalid threshold, a missing link, selection changes while confirming a batch, pause, recovery and reopening. Verify exactly which rules changed and that the trial produced no live effects.

<a id="transfer"></a>

### Transfer Castle

- **Transfers.** Keep the [board](../../../crates/sync/src/transfer.rs), filters, search, sorting, paging, hierarchy and Transport view. Show the acting Person, parties, current stage, outstanding term or missing signer, and what the viewer can do next. Keep private details within the viewer's authority. Update **New** when signing permission changes. Clearing filters should restore the full list without losing the chosen view or sort order.
- **Prepare and review.** Keep [presets and workflows](../../../crates/presentation-models/src/transfers), the [editable form](../../../crates/sync/src/transfer/form.rs), quantities, units, dates, audience and proposed obligations. Distinguish draft, invitation, counteroffer, agreement and confirmed effect. Surface blockers before submission. Honor every backend refusal, including operations that require a signer.
- **Transfer details.** Group the [existing operations](../../../crates/sync/src/transfer/detail.rs) by participation and terms, promises and occurrences, delivery and transport, discussion, disputes, receipts and history. Preserve Trust, Record and Karma links. Check the [adapter](../../../crates/interface/src/adapter/sync/transfers.rs) for eligible operations, recovery, compensation and reversal flows.
- **Prove it.** Use two simulated parties, change terms after a preview, remove a signer and change viewer. Confirm the matching Cell review is required for settlement and bulk completion. Check [search across refresh](../../../crates/interface/cases/transfers.case), [reopening](../../../crates/interface/cases/transfers-reopen.case), draft isolation and independent readback of quantities, parties and receipts. Leave proposed effects inert in the trial.

<a id="fiote"></a>

### Fiote Castle

- **Conversation.** Keep the active thread, subject, Fiote, effective account or model, messages, draft and pending question clear. Let the conversation occupy the space. Keep the recipient picker easy to open even when nobody is selected. Make the linked Record and project access distinct targets. Keep Stop, tool approval, interruption, retry and recovery reachable while work is active.
- **Threads, New thread and Details.** Preserve [session navigation](../../../crates/fiote-castle/src/session.rs), filters, participants, attached Records, workspace scope, history, usage, project and folder access. Keep the draft, reading position and pending work with the right thread through a detour.
- **Settings.** Group [Providers, Fiotes, Threads, Voice, Permissions, MCP where available and Advanced](../../../crates/fiote-castle/src/session/settings.rs). Label account default, per-Fiote choice and thread override. Show the scope and duration of tool and workspace permission before approval. Keep sign-in, model retirement and reconnect near the affected provider.
- **Prove it.** Exercise [drafts](../../../crates/interface/cases/fiote-drafts.case), [Back](../../../crates/interface/cases/fiote-back.case), [interrupted work](../../../crates/interface/cases/fiote-retry.case) and [permission-sensitive workspace edits](#acceptance). Compare the [adapter](../../../crates/interface/src/adapter/fiote.rs) with provider, project and device affordances. Complete the [live checks](#remaining) before claiming those paths.

<a id="edit"></a>

### Edit, Areas of Influence and Custom Castles

- **Edit.** Make selected subject, count, bounds and available handles unambiguous. Keep [General, Store, Customization, Workspaces, Information, Shortcuts, Park, Areas and Licenses](../../../crates/workspace/src/edit.rs) distinct. Preserve key bindings, layout settings, ordering, grouping, detaching, pinning, undo and the difference between deleting a view and deleting its data. Keep the [Park display work](Park.md#park) on hold.
- **Areas of Influence.** On the real [Area editor](../../../crates/workspace/src/areas.rs), expose geometry, Protein source, membership, filters, forces, sorting, immunity and enter/leave effects. Show why a selected Sand is affected and what a move would change. Preserve override scope, gesture ownership and [runtime behavior](../../../crates/interface/src/area_influence.rs).
- **Save as Custom Castle.** Show included members, owners, grouped children, referenced Areas, local targets and exclusions before saving. Retain [native capture and placement](../../../crates/interface/src/castles.rs), naming, independent copies and `Ctrl+Shift+S`. A camera move for inspection must be recoverable.
- **Prove it.** Check the [standard](../../../crates/interface/cases/edit-panel.case) and [360 px panel](../../../crates/interface/cases/edit-panel-narrow.case), pointer reach at edges, keyboard order, temporary camera changes, selection and **Done editing**. Reopen a saved group and exercise both copies. Verify local target remapping, intentional shared Record identity and protection of unrelated work.

<a id="sands"></a>

### Simple Sands

- **Square, Plain text and Editable text.** Preserve [native Sand behavior](../../../crates/sands/src/sand.rs), minimal idle appearance, bounds, wrapping, selection, clipboard, caret, keyboard editing and the distinction between interacting with content and moving it. Compare the same paragraph at rest and while editing. Keep a button's event, local visibility target and intentional broadcast distinguishable.
- **Image, Link, Overview, Dropdown and Operation.** Keep each focused on its content, destination, choice or effect. Retain [source and settings](../../../crates/interface/src/sands.rs), alternative keyboard paths and the existing action scope. Do not turn display-only content into an implicit write. Keep optional styling and bindings in the inspector.
- **Prove it.** Use [selection](../../../crates/interface/cases/design-selection.case), [local actions](../../../crates/interface/cases/design-local.case), [Operation](../../../crates/interface/cases/design-operation.case) and [copy isolation](../../../crates/interface/cases/design-isolation.case). Test text entry and movement on adjacent Sands, then save, add two copies, toggle and reopen. Verify exactly which copy responds.

<a id="kanban"></a>

### Kanban, Protein and Todo

- **Kanban.** Preserve the [source and seven column Areas](../../../crates/interface/src/canvas_host/kanban.rs), headers, geometry, [gestures](../../../crates/interface/src/canvas_host/kanban/gesture.rs), [property filters](../../../crates/interface/src/adapter/kanban.rs), card ownership, live updates and remote behavior. Align headers and card contents. Make active drop destination, boundaries and consequences visible without replacing the spatial board with a different data model.
- **Protein Castle.** Give [results](../../../crates/records/src/protein.rs) the space. Keep the active source and query visible. Group [fields, includes, nested conditions, sorts, aggregation and limits](../../../crates/records/src/query.rs) by task. Preserve source-specific validation, saved queries, authorized reads and live updates. Separate changing a query from changing its Records.
- **Todo.** Preserve the [queue](../../../crates/components/src/todo.rs), prerequisites, saved Proteins, completion and scoped undo. Make the next task easy to act on. Keep queue configuration secondary. Submit a draft once, retain later edits and keep a refused draft ready to retry. Make paging and Undo available only when they apply.
- **Prove it.** Exercise a [first move into an empty column](../../../crates/interface/verification/design/kanban-move.case) and [reopen](../../../crates/interface/verification/design/kanban-reopen.case). Move the same card back and forth without clicking another control. Check quantity, assertions, title, membership, position and counts. Pan from Backlog through Documented and verify all seven headers after reopening. On a [refused move](../../../crates/interface/verification/design/kanban-refused.case), show the interruption on the affected columns and restore the card to its saved column. Keep custom assertions explicit. Correct the rule, resume both Areas and retry the same card. Also test a drag along a boundary, ordinary placement outside the board, sorting and other views of that Record. Capture and reopen a board copy, then inspect independent Area IDs and correct data bindings. Complete and undo a task in [English](../../../crates/interface/verification/design/26-queue-english.case) and [Brazilian Portuguese](../../../crates/interface/verification/design/26-queue-pt.case).

<a id="defaults"></a>

### Every default component

Use the [registered kinds](../../../crates/interface/src/store.rs) plus mounted components outside the Store as the coverage list. Record the default size, primary task, specialized primitives, settings, public capabilities and a representative case for **each** entry. Count reviewed entries against the current list, including new kinds. Use the [gallery generator](../../../crates/interface/verification/design/defaults.py) to check a fresh placement per kind at registered size. A frame establishes what was drawn. Require an interaction and readback for each workflow claim. Treat the following as families for review, keeping the individual workflows intact.

| Family | Preserve and check |
|---|---|
| Time, Calendar, Frequency and planning | Current time, selected date, recurrence, time zone, timeline and timer controls. Check a day boundary and a reopened schedule. |
| Relations, ontology, assertions, extensions and data views | Identity, direction, order, schema, live queries and the scope of edits. Verify a change from a second view. |
| Access, Trust, Location, communication and media | Actor, audience, permission, device, live state and withdrawal. Check refusal, revocation and end of session. |
| Files, documents, IDE, Terminal and Command | Path, project, active document or process, unsaved state and execution scope. Preserve keyboard workflows, cancellation and recovery. |
| Maps, drawings, simulation, studies and specialist tools | Working surface, scale, units, handles, execution, result provenance and export. Check a failed change and reopening alongside the relevant feature plan. |

Use the shared defaults for navigation, typography, controls and feedback. Keep purpose-built editors, diagrams and high-density tools where they improve the task. Review any shared primitive in its other callers, including custom compositions. A family example cannot close the remaining entries.

<a id="release"></a>

## Evidence required before completion

Use disposable fixtures and a scratch HOME and XDG directories. Keep the owner's data and Park session untouched. Match the binary to the recorded revision, reuse it across scenarios and keep the first failure beside each retry. Use the repository's [build and testing instructions](../../../AGENTS.md).

- [ ] **Inventory.** Compare both sides of the [coverage table](#coverage) with current `main`. Every existing workflow has a working route. Every intended backend capability has a reachable home. No unexplained removals, open rows, simulated replacements or weakened permission checks remain in the batch.
- [ ] **Regression.** Capture the existing behavior before rearranging it. Add missing cases, including a failing case for a disconnected feature, then run the same tasks after the change. Preserve the original assertions about data and side effects when labels change. Review the source diff for lost variants, shortcuts, settings, subscriptions and composition relationships.
- [ ] **Function.** Check an allowed action through the real adapter and independently read the result. Check refusal, duplicate activation, interruption, late replies, a changed selection and recovery. Confirm unrelated data stays intact. Verify restart in both a clean workspace and an existing disposable composition. Keep actual integrations distinct from simulated checks.
- [ ] **Rendering.** Pair each critical action with a settled frame and behavior check. Compare base and candidate at matched sizes, locales, scale, data and camera. Run the [adoption matrix](#adoption), including both sides of the first wrap. Inspect clipped glyphs, baselines, borders, contrast, focus, scrolling, hit areas and the final reachable item. Include the host and overlays.
- [ ] **Use.** Repeat the applicable [unaided tasks](#journeys). Record whether the person could identify the subject and predict the effect, any new detour, and whether they could recover. Test the common keyboard path as well as first use. Fix wrong targets, lost work and misleading success before comparing aesthetic alternatives.
- [ ] **Report.** List revisions, coverage counts, linked checks, observations, remaining blocks and proposed corrections. Continue unaffected checks after a failure. A skipped live path stays open. Report any missing evidence explicitly before marking a task complete.

### Organ baseline and regression cases

On `fbaecd7aa`, 34 component tests passed. The first desktop attempts stopped before rendering because the system Vulkan driver required a different glibc. With the Nix shell's matching software driver, the six repository cases passed on the same desktop binary. Six additional local probes exercised the four presets, Portuguese input and the Pages menu. Preserve the following cases and turn material findings into repeatable assertions.

- Keep [address CRUD and pairing](../../../crates/interface/verification/design/organ-overview.case), the [363](../../../crates/interface/verification/design/26-limit-363.case) and [364](../../../crates/interface/verification/design/26-limit-364.case) px layouts, [wide layout](../../../crates/interface/verification/design/26-width-big.case), [Contacts](../../../crates/interface/verification/design/25-contact-setting.case) and [Store search](../../../crates/interface/cases/design-search.case).
- At baseline the Portuguese probe accepted *Lúcia* while labels still read **Add contact** and **Pairing code**. The [Portuguese replay](../../../crates/interface/verification/design/organ-pt.case) now requires **Adicionar contato**, **Código de pareamento** and the typed name. Keep checking accessible labels, search and layout after switching languages. Compare the density of Mail and My devices with the proposed grouping.
- The [signed-in exercise](../../../crates/interface/verification/design/coverage.md#signed-in-fiote) included editing, copying and reopening. Physical scanning, live pairing and an unaided trial remain with Interface.

## Fiote integrations

[Workflow](../../../.github/workflows/fiote.yml) · [Replay cases](../../../crates/interface/verification/fiote/)

<a id="remaining"></a>

### Live checks

The [signed-in trial](../../../crates/interface/verification/design/coverage.md#signed-in-fiote) covers one ChatGPT connection. The [remaining account checks](../Lince.lingua#check-the-real-boundaries) include account switching, a separate ACP program, a tool-capable Ollama model and co-editing with the owner.

<a id="call-checks"></a>

### Calls and devices

Use the [device trial](../Lince.lingua#check-the-real-boundaries) for recognition, playback, consent and two-party calls. Recorded speech and a headless replay cannot establish physical capture quality.

<a id="in-lince"></a>
<a id="desk"></a>

## With the owner

Start with one real task and no hints. Keep the original intact. Put two editable notes, a grouped alternative and the conversation beside it. Compare the same state, size, language and theme. Record the first wrong turn, consequence, smallest proposed change and what would disprove it.

<a id="pilot"></a>

### First session · Organ Castle

The [overview](../../../crates/sync/src/organ/overview.rs) lists this Cell, contacts and saved addresses. **Register Organ** saves an address. **Add contact** pairs a known contact. **My devices** creates or joins an identity. Open a row for that Organ’s settings. Use **Pages** for the other destinations.

Run the [overview and pairing case](../../../crates/interface/verification/design/organ-overview.case) with disposable data. Check whether people can predict which Organ will change, what each action commits and how to return to their draft.

- [ ] Ask “Someone gave you a pairing code. Where would you enter it? Which press actually adds them?” Stop before submission. Use disposable fixtures for writes.
- [ ] **Finding the task.** Try [contact and pair](../../../crates/interface/cases/design-search.case) and the [Contacts route](../../../crates/interface/verification/design/25-contact-setting.case). Check search order and discoverability. Preserve the library and expert command.
- [ ] **Finding a destination.** Check the page title, the three shortcuts and the Pages menu. Preserve Local settings, Organs, Nearby, Add contact, My devices, Mail, Discovery and Public profile. Keep Reconnect near connection state and credits reachable.
- [ ] **Filling or submitting.** Compare paste, QR image and camera. Open camera options and cancel without scanning. Check whether Scan visibly fills the code and Add known contact clearly commits. Verify Enter, cancellation, focus return and the local name *Luna*.
- [ ] **Resizing.** Repeat the [364 px](../../../crates/interface/verification/design/26-limit-364.case) and [363 px](../../../crates/interface/verification/design/26-limit-363.case) boundary both ways. Check the anchor, Scan, complete labels, keyboard order and draft retention.

<a id="acceptance"></a>

### Signed-in Fiote trial during the pilot

Use a normal workspace, an unrelated item, Organ Castle and a connected conversation. Start without a prepared selection, sketch, notes, library or custom rule. Compare with the [scripted Organ trial](../../../crates/interface/cases/fiote-organ.case) and [restart](../../../crates/interface/cases/fiote-organ-reopen.case). Use disposable data for automation.

1. Type *Luna*. Focus the composer. Have Fiote identify the intended Organ, inspect the route, make two notes and build a grouped alternative with optional camera detail. Visit Nearby and return. Verify the name, camera framing, original and unrelated item.
2. Edit one note and move a candidate piece while Fiote works. Ask for a revision. Verify both edits survive, the group keeps its identity and the notes fit. Check the mapping from control to editable part, clipped bounds, tokens and override scope. Refresh the permitted region and verify the model gets the updated view.
3. Select the unrelated item. Save the intended group by conversation, add a copy and exercise each Scan example. Save again manually with **Save as Custom Castle** or **Ctrl+Shift+S**. Reopen and check members, text, style, geometry, grouping and local targets. No camera opens or contact is added.
4. Try a stale edit, another thread, a workspace switch, revocation and Stop during a pending change. Check the refusal and undo one completed edit while preserving a human correction.

Record revision, results, saved members, permission prompts and interventions. A first access decision and a real design choice are expected. Setup trips, pasted IDs and human repairs each leave that step open. Compare [selection](../../../crates/interface/cases/design-selection.case), [copy isolation](../../../crates/interface/cases/design-isolation.case) and [workspace restart](../../../crates/interface/cases/fiote-workspace-reopen.case).

<a id="handoff"></a>

### Apply a decision to the working component

- [ ] Save the chosen group with task, dimensions, revision, alternative and counterexample. Map each existing control and shortcut. Specify state owners, token roles, narrow layout, focus order, hit areas, authority and recovery. Label inert examples.
- [ ] Apply the chosen change to the existing builder and its real bindings. Reconcile every control against the [coverage table](#coverage). Test in a clean workspace without the sketch or thread. Check identities, data, settings, discovery, resize and reopening. Verify a newcomer can finish the task and find other destinations unaided.

<a id="rules"></a>
<a id="journeys"></a>

## Five tasks to observe across tools

Give only the task. Use disposable fixtures and stop before publishing.

1. **“Someone gave you a pairing code. Add them as Luna.”** Watch the first search, identity, discovery of Scan and a resize midway through entry.
2. **“Put Night shift on the wall, show it in a second view, then remove just the second view.”** Check label versus Record, title collision, Area and presentation undo. Look up the original afterwards.
3. **“I have five on hand, have promised two, and want to be warned when I run low.”** Use two simulated parties and a disabled rule. Vary the order of proposals, agreement and confirmation. Ask which quantity is read and when.
4. **“Make this light stay on longer. Compare it with the old behavior and keep the better one.”** Change A again after preview. Switch to B, return, rerun and ask which value was kept.
5. **“Move this door, undo the move, then prepare a copy that someone else can see.”** Try an impossible offset. Check private notes, the visitor view and future propagation. Record any missing handoff separately.

Record first action, time to locate the subject, wrong turns, hints, predicted and actual effect, misleading success and unaided recovery. Repeat after a break without teaching the route.
