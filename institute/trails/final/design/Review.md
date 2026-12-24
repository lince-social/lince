# Design review reference

[Open work](../Design.md) · [Glossary](#start) · [Index by term](#alpha) · [Component index](31-Index.md) · [Design system](Design-System.md)

These examples document the [reviewed builds](#evidence). Reproduce each finding on the current component before proposing a change. The [Final plan](../README.md) tracks unresolved work.

<a id="small-fixes"></a>

## Regression examples

| Keep covered | Examples | What to verify |
|---|---|---|
| A1 · Accepted values | [Lamp edits](../../../../crates/interface/cases/design-lamps.case), [reopen](../../../../crates/interface/cases/design-lamps-reopen.case), [heat report](../../../../crates/interface/cases/design-heat.case) | Compare draft, last solved input and committed result in other studies. |
| A2 · Input routing | [Title at 359](../../../../crates/interface/cases/design-title-359.case) and [360](../../../../crates/interface/cases/design-title-360.case), [width commands](../../../../crates/stage/tests/select_null.rs), [Operation](../../../../crates/interface/cases/design-operation.case) | Whether the warning before Enter is sufficient belongs in the later session. |
| A3 · Recovery | [Inspector refusal](../../../../crates/workspace/src/component.rs), [region cancellation](../../../../crates/interface/src/region_review.rs), [Clear and Undo](../../../../crates/interface/cases/design-garden.case) | Clarify what a new seed or rule replaces before changing its history. |
| A4 · Discovery and names | [Contact and pair](../../../../crates/interface/cases/design-search.case), [Organ captions](../../../../crates/sync/src/organ/pages.rs), [two labelled readings](../../../../crates/interface/cases/design-labels.case) | Search ranking and the route from Configuration remain open. The [selection contrast](#g43) needs a shared fix. |
| A5 · Scope and authority | [Canvas operations](../../../../crates/interface/src/canvas_host/desk/tests.rs), [Sync](../../../../crates/engine/tests/file_sync_lingua.rs), [Karma](../../../../crates/engine/tests/karma_actions.rs), [Transfer](../../../../crates/engine/tests/karma_transfer_targets.rs) | Keep sensitive actions in disposable fixtures. A signed-in workspace rehearsal is separate. |

<a id="setup"></a>

### Workspace controls

<a id="isolation"></a>

**Local targets.** Check [independent copies](../../../../crates/interface/cases/design-local.case), [reopening](../../../../crates/interface/cases/design-reopen.case) and [Area isolation](../../../../crates/interface/cases/design-isolation.case) when modifying routing. A deliberate broadcast and a link within one copy have different scopes.

<a id="save"></a>

**Save the selection.** Use **Save as Custom Castle** or **Ctrl+Shift+S**. Keep the [selection test](../../../../crates/interface/cases/design-selection.case) and verify the saved members and targets when changing capture.

<a id="fiote"></a>

**Work from a thread.** The [workspace case](../../../../crates/interface/cases/fiote-workspace.case) and [restart](../../../../crates/interface/cases/fiote-workspace-reopen.case) use a scripted provider. See the [field guide](30-Direction.md) for using a real model later.

<a id="proof"></a>

### Interpreting the workspace replays

The [original replays](evidence/workspace/) captured the source and critique on one desktop. A saved value alone cannot show whether a note is readable, unobscured or in the right group. Check both the visible layout and the saved membership.

<a id="local"></a>

**Copy isolation.** The [original behavior case](evidence/workspace/behavior.case) showed one button changing both copies. The [Area case](evidence/workspace/isolation.case) also reproduced cross-delivery. Use the [current cases](#isolation) to verify local scope, save and reopen. Exercise both copies independently.

<a id="rules"></a>


## How to judge a design decision

Use the relevant row when the failure occurs. The linked numbers are the audit vocabulary. These are design judgments and checks, separate from the three declared [interface requirements](#evidence).

| Failure that motivated the rule | What the person should be able to do | Evidence to collect beside the candidate |
|---|---|---|
| [01–10](#part01) · “Pair” is required knowledge | Find a task using its everyday noun or verb. Preserve precise names, translations, slash commands and meaningful empty results. | Record the first search and wrong turn without coaching. Test the old expert route too. |
| [11–20](#part11) · A row of identical buttons conceals intent | Recognize current location, the way back and the difference between going somewhere, filtering, changing mode and doing something. Reveal rare settings when they become relevant. | Ask for a prediction before the press. Account for each displaced capability by name and check that returning retains the draft. |
| [21–30](#part21) · Outlines compete with the user's material | Read the subject first. Give the changing value, selected object or next consequential choice visual priority. Use alignment, plain type, proximity and negative space before adding containers or luminous edges. | Step back to the working zoom. Ask what is being edited and which fact changed. Check the answer with the controls idle, focused and busy. |
| [31–40](#part31) · Long empty inputs, doubled captions and unlabeled numbers | Identify each value and its unit once, visibly. Size for the legal input, precision and editing needs. Preserve comfortable targets and an exact paste path. Let an embedded task share the host's title, scrolling and errors. | In this sample 115 of 132 short numeric strings got at least 500 px. Try two identical values, a sign, a maximum, an incomplete entry and a long translation. A count alone is no verdict on a field. |
| [41–50](#part41) · One accent tries to explain everything | Distinguish resting ink, focus, current selection, warning, disabled reason and confirmation without relying on hue alone. Give the space its character through a quiet field and precise marks with a job. | Write down the semantic purpose, actual token, effective foreground and background, override scope and missing role. Read the glyphs in all four presets and one override. Reset this instance and check its neighbor. |
| [51–60](#part51) · Resize moves a learned target or panels cover the work | Keep the anchor, reading order and primary operation visible at the smallest useful width. Retain a route to details. Keep the object and its handles in view when Edit opens. | Try the one-pixel boundary, long labels, enlarged type, a moved camera, flat and spatial views where supported. Inspect overlap, clipping and return framing. Never shrink text to make a count fit. |
| [61–70](#part61) · A visible target can send input elsewhere | Trust the first press, keyboard entry and Escape. See the actual target and available actions. A busy or unavailable operation explains why and what can be done. | Test center and edges through the Stage, Tab and return focus, popup dismissal, repeat input and interruption by a manual edit. Read the receiving object's value. |
| [71–80](#part71) · Success can describe an older value | Tell a draft from a computed preview and an accepted result. Know what Cancel, Clear, undo and reopening will affect. | Edit after preview, adopt, read back, refuse and retry. A [1200 draft over a 750 result](#g72) needs a state correction before a visual polish pass. |
| [81–88](#part81) · A change of view can look like a change of fact | Identify the Record, Person, audience, unit, reference frame, source, proposed consequence and authority where each matters. Know how to stop an automation. | Ask what will move, who will see it and when. Test a refusal, a delayed reply and a different selection using safe data. |
| [89–90](#g89) · A green test can accompany an unreadable screen | Distinguish what the code promises, what the control tree reports, what the pixels show and what a person understood. | Save one decisive observation for each claim. State which layers are missing. Keep a negative example, such as the two overlapping notes. |

**What belongs in shared code.** A field builder can own a visible caption, a semantic name, its unit, error placement and the difference between visible size and hit area. A destination control can own selected state, keyboard behavior and a stable key. The Castle still owns what the person is deciding, what stays visible together and what a commit means. Extract a common behavior after checking it against two materially different tasks.

<a id="start"></a>

## How to use this review

Read examples as observations from the [reviewed builds](#evidence). The [regression record](#small-fixes) identifies fixes that landed later. Start with a feeling in the table. The numbered terms explain the mechanism, the harm, a proposed change and a check for that change. The [component index](31-Index.md) turns the same terms around. Look up a Sand, Castle or built-in control and see what to inspect there. The [evidence section](#evidence) distinguishes native observations, code, inferences and proposals.

| What you might say while using Lince | What to look for |
|---|---|
| “I can do this if someone tells me what to type.” | [Discoverability](#g01), [vocabulary mismatch](#g03), [recognition](#g05), [command search](#g08) |
| “Everything looks clickable, but I don't know where I am.” | [Navigation and commands](#g11), [current location](#g12), [mode](#g14), [visual hierarchy](#g21) |
| “It's empty and busy at the same time.” | [Space allocation](#g22), [visual noise](#g23), [empty states](#g16), [information density](#g26) |
| “The controls look like they came from different programs.” | [Component contract](#g31), [row layout](#g32), [caption ownership](#g33), [semantic color](#g41) |
| “I can't tell which number is which.” | [Visible labels](#g34), [input length](#g35), [units](#g36), [comparison](#g28) |
| “The screen jumped when I changed one thing.” | [Spatial stability](#g51), [localization](#g54), [placekeeping](#g56) |
| “I clicked it and typed, but nothing happened.” | [Hit testing](#g61), [popup anchoring](#g62), [focus](#g63), [command target](#g65) |
| “I want to edit this one note. Why am I looking at lights?” | [Object selection](#g57), [inspector relevance](#g58), [scope](#g66), [inheritance](#g46) |
| “It says Saved. What did I just save?” | [Feedback](#g71), [state model](#g72), [acknowledgement](#g74), [persistence](#g79) |
| “My result is plausible. Is it still mine?” | [Provenance](#g73), [stale output](#g75), [input validation](#g76), [reproducibility](#g90) |
| “I was only trying to look. Did I change or share something?” | [Side effects](#g67), [visibility](#g82), [authority](#g83), [automation](#g85) |
| “I hit Cancel, and now I need to start over.” | [Cancel](#g77), [undo](#g78), [recovery](#g80) |

[01 Finding an action](#part01) · [11 Understanding the controls](#part11) · [21 Why the screens look unfinished](#part21) · [31 Building a component](#part31) · [41 What the theme can and cannot express](#part41) · [51 When the environment changes](#part51) · [61 Which action reaches which object?](#part61) · [71 What does Lince actually remember?](#part71) · [81 Meaning, agency and evidence](#part81)

[Construction paths](#builders) · [Ten recovery tests](#recovery) · [Lince vocabulary](#language) · [Five usability sessions](../Design.md#journeys)

<a id="priorities"></a>

## How to prioritize findings

Use the likely consequence to prioritize a reproduced defect. A lost draft or a change to the wrong object takes priority over appearance.

| Priority | Failure | Consequence | What would establish improvement |
|---|---|---|---|
| Immediate | A different value can be adopted from the one being edited. | The screen positively confirms an ambiguous operation. | Adopt the displayed value or block the action. Read the accepted value back independently. |
| Immediate | Input can go to the wrong layer, or a command can report an inconsistent target. | The user cannot reason about the effect of the next keystroke. | The first typed character reaches Title across its whole width. A size command identifies the selected item in its outcome. |
| Immediate | Cancel, Clear and refused edits can lose input or recovery history. | The apparent escape route can cost more than the original mistake. | The candidate survives, or the destructive scope is explicit before the press and recovery is available where promised. |
| Foundational | Missing field names and weak selected text. | These make a correct action difficult to verify even with full knowledge of the product. | Identify two identical values by sight and read both a chosen option and a different focused option in every theme. |
| Foundational | Search, navigation and terminology depend on internal structure. | A first-time user cannot get to the correct action unaided. | Start with the user's noun and reach the operation with its scope intact. Preserve direct expert routes. |
| Foundational | The panels can fit the window while the work disappears. | Arrangement is a primary activity in a spatial desktop. | Edit a selected note with the note and the changed boundary visible. Restore the camera on exit. |
| Across tools | Shared composition and appearance rules leave each feature to decide basic interaction. | Fixing one screen leaves the same defect easy to recreate. | Demonstrate the same field, selection, focus, error and recovery rules in a contact form and a technical instrument, then at other widths. |

<a id="measure"></a>

## What the measurements say

In the native inspection I counted descendants of the first placed root for each Store entry. A field can be below the fold. A child placement, an overlay or a separate item can have its own tree. These figures describe the controls authored into surfaces. Visibility and the number a person needs to use depend on the task.

| Measure | Earlier trail, 12 December | Installed build, 16 December |
|---|---:|---:|
| Store placements | 136 | 136 |
| Initial width and height combinations | 64 | 64 |
| Placements at least 640 logical px wide | 104 | 104 |
| Placements taller than 740 logical px | 30 | 30 |
| Roots with at least one field | 107 | 109 |
| Field rows | 488 | 571 |
| Fields exactly 30 logical px high | 440 | 523 |
| Fields at least 500 logical px wide | 381 | 464 |
| Fields at least 80% of the root width | 409 | 492 |
| Fields initially showing only one to three digits | 103 | 132 |
| Of those, fields at least 500 logical px wide | 86 | 115 |
| Tools containing those wide, short initial values | 45 | 48 |

**“The inputs are too big” is mostly a question of width, grouping and how far they push the work down.** Of 571 fields, 523 have the same 30 px height. Making every row shorter would also shrink the fields that are already difficult to acquire. The range and editing grammar of each value should determine how much room it gets. A short starting value alone cannot establish the maximum length of an answer.

Seven roots explain the field-count difference. Constrained joint went from 1 to 20. Exact finish, Articulated pose and Structure each went from 1 to 15. Jointed body went from 0 to 14. Sensor and lamp went from 0 to 4 and Lamp action binding from 5 to 9. All 83 additional field rows were at least 500 px wide. The new rows include controller targets, teaching episodes, scene selection, motion settings and optional model sockets. They represent real capabilities. A person changing one shoulder angle should be able to tell which of these capabilities is currently involved.

[Earlier Constrained joint](frames/constrained-joint.png) · [New capture of the same placement](evidence/dec16/constrained-joint.png) · [Full component index](31-Index.md)

<a id="minimum"></a>

## What the plan means by minimalism

At rest, the most legible thing should be the work. During an operation, the target, action and consequence should be readable together. After it, the result and the way back should be easy to find. These priorities change over time. A permanent toolbar gives all three moments the same answer.

| Moment | What earns visible space | What can wait, with a named route back |
|---|---|---|
| Reading a Record | Title, body, identity when ambiguous, audience and unsaved state | Creation metadata, empty properties, extension setup |
| Entering a code | Who is being added, code, Paste or Scan, local name and confirmation | Camera index, reconnect, device administration, credits |
| Checking stock | What, how many, unit, whose quantity, when it was observed, any proposed change | Internal identifiers, evidence payloads, transport settings |
| Editing a rule | Target, condition, threshold with unit, consequence and whether it is live | Other rule types, runtime limits, old traces |
| Inspecting a world | Selected object, scale, reference frame, changed property and the visible thing it affects | Serialization, inactive devices, unrelated model controls |
| Running a study | Specimen, input revision, phase, elapsed time, units, result and a reachable Stop | Raw receipt, full arrays, optional files, replay identifiers |
| Confirming a transfer | Acting Person, counterparty, terms, quantity and unit, current obligation, missing signer or proof | Other transfers' counts, inactive route choices, global trust administration |

**A test for removing any control.** Can someone still start the task, see its consequence, undo a mistake and find the displaced command by a familiar word? If any answer is uncertain, repair that route first. Sometimes the most economical change is adding two words to an icon.

![Time Castle places the reading and its scale ahead of its controls.](frames/time-castle.png)

Time Castle already has much of the desired character. The thin marks explain the reading. The warm mark has a job. The empty arc is part of the instrument. Compare [the unfolded controls](frames/clock-controls.png), where similar weights and outlines bring back the work of sorting commands. The goal is to carry the dial's clarity into the complicated state.

<a id="part01"></a>

## 01–10 · Finding an action

<a id="g01"></a>

### 01. Discoverability

Can a person find a possible action before learning a special gesture? A fresh [workspace](frames/workspace.png) has a small corner triangle. It looks enough like a sizing handle that a person can reasonably leave it alone. The route to adding the first object begins there.

**Change and check.** Give an empty workspace one temporary, named invitation to add or find something. Let the invitation recede after first use. Ask someone to add a note with the pointer, then find the route again after the invitation disappears.

<a id="g02"></a>

### 02. Information scent

Information scent is the clue a label gives about what lies behind it. [Configuration → Contacts](frames/contact-settings.png) is an excellent clue leading to a dead end for someone holding a code. Finding the right noun actually increases confidence in the wrong path.

**Change and check.** Place a link to the real Add contact operation in the empty state. Carry the user back to Contacts after completion or cancellation. Starting in either destination should reach the same form.

<a id="g03"></a>

### 03. Vocabulary mismatch

The person knows “note”, “message” or “contact”. The system expects “Editable text”, a conversation tool, or “Organ Castle”. In the [12 December search](frames/note-route.png), “note” returned an anatomical reference because its description mentioned notes. [On 16 December](evidence/dec16/note-search.png) it returned nothing. The [description](../../../../crates/interface/src/driver/anatomy_reference/local.rs) now says “private observations”. Neither search found Editable text. This makes product-specific vocabulary a prerequisite for basic work.

**Change and check.** Index everyday verbs and nouns alongside canonical terms and translations. “Write a note” should expose Add editable text. Preserve “Editable text” for users who know it.

<a id="g04"></a>

### 04. Ambiguous names

Organ is a component library. Organ Castle manages Organs, pairing and social features. The second calls itself Organ when opened. “Discovery” can mean [public announcements](frames/organ-public.png) or [local discovery settings](frames/organ-settings.png). The cost is highest when the wrong interpretation changes who can see something.

**Change and check.** Give library, contacts, nearby access and public posts distinct visible descriptions. Keep the underlying names searchable. Ask what choosing each will expose before the person clicks.

<a id="g05"></a>

### 05. Recognition versus recall

Recognition means choosing from visible, meaningful alternatives. Recall means having to remember the operation exists and the exact route to it. The [blank Operation Sand](frames/operation.png) relies on recall until the first character. Its semantic name and hover documentation do more explanatory work than its resting state.

**Change and check.** Show one example for each supported kind of input while empty. Leave an accessible route to the full reference. Test with a keyboard before anyone has pointed at the field.

<a id="g06"></a>

### 06. Result ranking

Finding a substring and answering an intention are different problems. [Searching for Protein](frames/shop-routing.png) puts Todo before Protein Castle. [Pair](frames/pair-route.png) can match “repair”. The Store checks substrings of names and descriptions in shelf order in [edit.rs](../../../../crates/workspace/src/edit.rs).

**Change and check.** Prefer an exact tool or action name, then aliases and word matches, then incidental description matches. Make “Protein study” visibly distinct from the Record query. Test both names and partial terms.

**Ten ordinary searches.** These are the ordered results of [the native Store replay](replays/25-lookup.case) on 16 December, sorted by the vertical positions of the result buttons. The order in the control tree can differ. The last column is a design judgment.

| Input | Names in visual order, including results below the fold | What this test reveals |
|---|---|---|
| contact | Trust, Configuration | The plausible settings route omits Organ Castle. |
| pair | Organ Castle, Pick model control points, Review model refresh, Review curated place revisions, Rigged arm | The right answer competes with repairs and point pairs. |
| organ | Visibility, Organ, Organ Castle | The matching library and social tool both need clear purposes. |
| draw | Drawing Sand, Manufacturing drawing | A useful distinction to preserve between sketching and a technical drawing. |
| protein | Todo, Protein Castle, Assertion Castle, Protein study | A reference in a description outranks the tool name. The molecular study also deserves its own meaning. |
| note | No matches | A common task needs a route to Editable text or a Record. |
| task | Todo, Kanban | A positive case. Keep both the personal queue and board reachable. |
| timer | No matches | Explain related functions accurately, including the stopwatch. |
| message | No matches | Offer specific destinations for mail and conversations where supported. |
| lamp | [Inspect electronic structure precedes the four lamps](evidence/dec16/lamp-search.png) · Compare lamp behaviors, Sensor and lamp, Lamp housing, Lamp action binding | Incidental matches can displace every tool explicitly named for the subject. |

<a id="g07"></a>

### 07. Task entry versus object placement

“Add a contact” describes a result. Placing a permanent Castle describes a desktop operation. Requiring the latter as an unspoken step makes the user decide where an object belongs before they know if they need it again.

**Change and check.** Offer the task directly, reuse an appropriate open instance, and disclose any new placement. With two candidate Castles open, identify workspace and Organ before choosing. Cancel should leave the previous arrangement intelligible.

<a id="g08"></a>

### 08. Command search

A shortcut should compress a familiar task. Ctrl+K opens a palette with a precise grammar. [Plain language fails](frames/direct-palette.png) while [`/store` succeeds](frames/known-palette.png). The placed Operation and workspace palette also have separate suggestion implementations in [operation.rs](../../../../crates/files/src/operation.rs) and [palette.rs](../../../../crates/workspace/src/palette.rs).

**Change and check.** Share action names, target descriptions and aliases. Preserve slash paths and slug completion. Distinguish finding an action from executing a change. Match “add contact” without a slash, then repeat the expert route.

<a id="g09"></a>

### 09. Empty search and recovery

A blank panel below [Filter](frames/no-route.png) can mean no results, an empty catalogue, loading or a drawing failure. “Timer” is an especially good test. Time Castle has a stopwatch. Promising a countdown without verifying one would introduce a different problem.

**Change and check.** Show the query, zero matches, a way to clear it and nearby capabilities with accurate names. Try a typo, an absent capability and a device with no data.

<a id="g10"></a>

### 10. Help in context

[Instinct](frames/instinct.png) offers reading, assisted practice and import. A person blocked at a field needs the smallest explanation that moves the task forward. Moving into another large interface can cost the original context.

**Change and check.** Offer help for the focused action with a short example, a route to practice, and a return to the original caret and draft. Make the differences between reading, practicing and importing data explicit.

<a id="part11"></a>

## 11–20 · Understanding the controls

<a id="g11"></a>

### 11. Destinations and commands

A destination answers “where am I?” A command answers “what changes if I press this?” [Organ Castle](frames/organ-castle.png) lays eight destinations, Reconnect and credits into the same wrapping group. The visible grammar teaches that ten peer buttons have the same relationship to the work.

![Add contact gives the same visual treatment to eight places and two commands. The first three captions repeat.](frames/add-contact.png)

**Change and check.** Reserve the location control for places. Put connection repair by connection state and credits under information. Verify that reconnecting leaves the current page and draft intact.

<a id="g12"></a>

### 12. Current location

A useful location indicator remains identifiable after the pointer leaves. In Organ, the page can be inferred from the fields if you already recognize them. [Ontology](frames/ontology.png) gives its vocabulary section a clearer selected treatment.

**Change and check.** Name the current place, mark it persistently and expose its selected state. Move keyboard focus elsewhere. Cover the body and ask which page is open.

<a id="g13"></a>

### 13. Filters

A filter changes membership of a visible set. In [Transfer](frames/transfer-castle.png), ownership, lifecycle, counts, sorting, transport and trust actions crowd together. An empty view gives few clues about which choice restricted the set.

**Change and check.** Display active constraints and the resulting count together. Distinguish “no transfers here” from “none match these filters”. Clearing a filter should preserve the signed-in identity and unrelated choices.

<a id="g14"></a>

### 14. Modes

A mode changes the meaning of the next gesture. Editing text, selecting a Sand, drawing an Area, moving the camera and manipulating an object can all begin with the same pointer movement. [Hand Camera](frames/hand-camera.png) adds pointer and pan interpretations.

**Change and check.** Put the active mode near the pointer or selection and name a way out. Before a drag, ask what will move. Test the answer again after switching workspace or returning from a popup.

<a id="g15"></a>

### 15. Progressive disclosure

This means introducing a choice when it can affect the next decision. [Add contact](frames/add-contact.png) asks about a camera before a person pasting a code has chosen to scan. [Manage Fiote](frames/fiote-manage.png) can hide the choice of Fiote before the person has made it. These are opposite timing errors.

**Change and check.** Offer Paste, Camera and Image at the branching point. Show the device choice only when it matters. Retain the selected Fiote or keep its chooser available. Never hide a cost, audience or blocker in an optional group.

<a id="g16"></a>

### 16. Empty states

An empty state should explain what is absent and how to get started. [Todo](frames/todo.png) puts a saved Protein reference and Undo completion above an empty queue. [Frequency Castle](frames/frequency-castle.png) has ample space but sends the reader to a plus sign.

**Change and check.** Give an empty queue a writing position. Show a sample recurrence and its next occurrences. Give a filtered-out result a different explanation from a new collection.

<a id="g17"></a>

### 17. Prerequisites

A prerequisite is something the system already knows must be true. In the captured [Transfer refusal](frames/transfer-block.png), a connected Person signer is required. The empty-state invitation to create the first transfer remains. Following the product's advice leads straight back to the same refusal.

**Change and check.** State the missing signer next to creation and offer a relevant choice or setup route. Preserve browsing. Test a viewer with no signer, a signer available but unselected, and a changed signer during a draft.

<a id="g18"></a>

### 18. Affordance and signifier

An affordance is what an object lets someone do. A signifier is the perceptible clue to that possibility. [Square](frames/square.png) can be decorative or an event trigger. The absence of grid lines does little to distinguish an interactive Square. [Drawing Sand](frames/drawing-sand.png) communicates its writable area quickly.

**Change and check.** Let a decorative Square remain quiet. Give an active Square a discoverable action name, focus and press response. Test at rest, with a keyboard and in Edit where both must be selectable.

<a id="g19"></a>

### 19. Icon specificity

An icon that names a family of actions can still fail to distinguish siblings. [Protein](frames/protein-castle.png) offers similar plus signs for adding a condition and a nested group. [Calendar](frames/calendar.png) uses X for both leaving and clearing a period. A tooltip helps only after the person knows which symbol to investigate.

**Change and check.** Keep the frequent action named. Give a destructive or data-changing sibling a verb and object. Hide the tooltips and ask someone to clear the dates without closing the calendar.

<a id="g20"></a>

### 20. Navigation depth and return

Depth is the number of distinct contexts a person must hold in mind to finish and return. [Organ → Local settings](frames/organ-settings.png) embeds another navigation system. A route from Nearby into the relevant preference can expose the whole of Configuration, with another Discovery destination.

**Change and check.** Open the specific setting with an explicit return to Nearby. Preserve the full settings route for deliberate administration. Test Back, Escape and reopening after changing nothing.

<a id="part21"></a>

## 21–30 · Why the screens look unfinished

<a id="g21"></a>

### 21. Visual hierarchy

Hierarchy is the order in which the eye is invited to read. Open a [Record](frames/record-open.png). Its title, a horizontal group of commands, metadata and body compete. In a [live result](frames/live.png), empty properties can precede the one title the user is trying to verify.

**Change and check.** Give the title and first meaningful line a stable reading order. Bring a command forward when its object is active. Look at a reduced screenshot. Can someone identify the thing being worked on before reading the toolbar?

<a id="g22"></a>

### 22. Space allocation

Space has a beneficiary. In [Video Castle](frames/video-castle.png), a seek field and storage options get generous room while the future image is compressed. In [Overview](frames/overview.png), a large tile can communicate just one word. Both rules spend space without increasing understanding.

**Change and check.** Reserve the preview before fitting secondary controls. Measure the subject's visible rectangle in empty, loaded and editing states. A shorter overall panel with a smaller usable image is a regression for a viewing task.

<a id="g23"></a>

### 23. Visual noise

A border is a positive mark. Repeated high-contrast edges create a second drawing on top of the user's work. In [Protein](frames/filter.png), fields, plus signs, header controls and the menu compete for the same accent. The eye repeatedly encounters the outline of an action before its meaning.

**Change and check.** Reserve the strongest edge for focus or a decision. Let proximity and alignment group ordinary peers. Inspect the screen in grayscale, then focus a control. Both the reading order and focus transition should survive.

<a id="g24"></a>

### 24. Figure and ground

The figure is the thing being read or manipulated. The ground is what supports it. On an [editable note](frames/typed.png), the grid continues through the text. In [Relation Castle](frames/relation-castle.png), an expansive violet plane makes one small Record compete with a large colored field.

**Change and check.** Attenuate the grid behind reading surfaces and limit strong color to the relevant relationship or selection. Preserve a deliberate transparent-label option. Try a paragraph over a grid intersection and a dense graph over the same background.

<a id="g25"></a>

### 25. Proximity and grouping

The gap between a caption and its answer tells the eye that they belong together. If the gap to the following caption is equally strong, the reader has to parse every label in sequence. Repeated labels in [Add contact](frames/add-contact.png) make this particularly expensive.

**Change and check.** Group caption, value, unit and local error as one part. Test the plan's starting values of 4 px within a pair, 8 between peers and 16 between decisions. Increase text size and judge the grouping again. These are trial values.

<a id="g26"></a>

### 26. Information density

Useful density counts decisions, observations or comparable data per visible area. A screen can contain dozens of controls and very little useful density. [Transfer](frames/transfer-castle.png) repeats zero counts. [Laboratory](frames/laboratory.png) contains a large command inventory but it takes effort to find the relevant result.

**Change and check.** For an empty account, show what can be done now. For a populated one, show the obligations that need attention. For Laboratory, lead with the scope, last outcome and the next useful check. Count meaningful rows and visible results alongside controls.

<a id="g27"></a>

### 27. Alignment and rhythm

A consistent left edge, text baseline and cadence allow the eye to scan down a column without reacquiring it. [Simulation](frames/qty-case.png) moves from compact rows of three pairs to full-width stacks. Similar numerical edits require different eye movements within the same tool.

**Change and check.** Share baselines within a decision. Align values that people compare, including signs and decimal positions. Give a literal path a different measure from a bounded count. Check a list containing 0, −1, 9.75 and a long unit.

<a id="g28"></a>

### 28. Comparison

Comparison works when the changing dimension is easy to isolate. In [Compare lamp behaviors](frames/compare-lamp-behaviors.png), two vertically separated sets repeat the same verbs and similar bare inputs. The user has to remember which difference belongs to A or B and relate it to a trace below.

**Change and check.** Put the names, units, A and B values and the first differing sample in aligned positions. Keep a common time scale. At narrow width, repeat the subject and compared quantity together. Ask which variant lasts longer and which one was adopted.

<a id="g29"></a>

### 29. Typography and truncation

A smaller font is doing several jobs when it represents hints, status, units and essential constraints. Cutting a name by character count ignores the font and available space. [“Refresh an observed la…”](frames/clipped.png) loses its distinguishing noun. A wider panel can still show the shortened string.

**Change and check.** Start with the plan's 20/16/14/13 px roles for working title, content, actions and supporting text. Measure actual glyph width. Retain the distinguishing name and a keyboard-accessible full version. Test both languages and longer custom names.

<a id="g30"></a>

### 30. Restraint and character

[Time](frames/time-castle.png) and [Kamalie](frames/kamalie.png) offer useful evidence. Time's angular spacing says something about time. In the maze, the shape and position of the player and goal carry meaning. Reading a replay identifier competes with that immediate understanding.

**Change and check.** Use light to show the present, an active path, a selected body or a threshold crossing. Keep a quiet, stable horizon around the work. Turn off decorative effects. If the instrument loses its identity, the underlying shape or information hierarchy needs attention.

<a id="part31"></a>

## 31–40 · Building a component

<a id="g31"></a>

### 31. Component contract

A contract specifies what a reusable part guarantees and what its caller must supply. For example, a number editor can guarantee one name, a visible unit, a stable caret, validation and an error location. Its caller supplies meaning, range and commit policy. Today a caller can choose a helper that draws a caption or one that only names an input for the control tree.

**Change and check.** Build the same duration input inside a form, a toolbar and a user-assembled Castle. The visible name, semantic name, unit, committed value and response to invalid input should agree without three separate implementations.

<a id="g32"></a>

### 32. Row layout

A row is being asked to make information-architecture decisions. [components::parts::row](../../../../crates/components/src/parts.rs) wraps. [controls::look::row](../../../../crates/controls/src/look.rs) stays on one line and `wrap_row` wraps. [records::kit::row](../../../../crates/records/src/kit.rs) also uses a single line. Moving a toolbar between helpers can therefore change which actions a person sees.

**Change and check.** Choose layout by relationship. Independent tags may wrap. A destination group keeps the selected place visible. A verb and its subject move together. A technical expression can scroll as one selectable unit. Add one translated command and check which existing control moves.

<a id="g33"></a>

### 33. Caption ownership

The most useful paired failure in the codebase is [three answers with six captions](frames/add-contact.png) versus [a complete instrument with unnamed numbers](frames/electrothermal-feedback.png). In [Organ forms](../../../../crates/sync/src/organ/forms.rs) one layer calls `line` and then `crate::field`. [The forwarding helper](../../../../crates/sync/src/lib.rs) calls `look::field`, which also paints a label. The [scanner](../../../../crates/sync/src/organ/pages.rs) repeats that pattern.

**Change and check.** One part owns the visible label. If the parent supplies it, the editor receives that association explicitly. Verify exactly one visible label and one usable semantic name through the filled, empty and error states. Removing the low-level caption globally would break other callers.

<a id="g34"></a>

### 34. Visible labels and accessible names

A driver finding a named voltage field is evidence that the control has a name in software. It says little about the pixels beside the value. In [science_study.rs](../../../../crates/interface/src/driver/science_study.rs), the builder passes names to `look::input` without separate visible captions. Ten initial instruments expose 37 field rows this way, including an optional file path.

![Electrothermal feedback asks for both volts and seconds. Both are 5. Which would you edit?](frames/electrothermal-feedback.png)

**Change and check.** In Electrothermal feedback, identify the two fives without focusing either. Repeat after changing them to equal values again. Keep screen-reader naming and labelled units. Verify with the relevant accessibility tools before claiming assistive access.

<a id="g35"></a>

### 35. Input length and intrinsic sizing

The empty length of a field suggests how much information is expected. [Trust](frames/count-case.png) gives Maximum contacts away, a value from 1 to 6, a 500 × 30 field. [Simulation](frames/qty-case.png) gives Amount 150 × 21, but Quantity and Hours after start 976 × 30 each. Both compact and expansive defaults already exist.

**Change and check.** Size a bounded number for its widest legal formatted value, sign, caret, padding and focus treatment. Preserve a comfortable hit area. Try the minimum, maximum and a temporarily incomplete value. A path or formula should still be wide enough to inspect and copy.

<a id="g36"></a>

### 36. Units and input grammar

A grammar is the form an answer must take. “0.5” needs a quantity, a unit and sometimes a reference point. [Structure](frames/position-refusal.png) asks for a door center relative to a wall. [Steady heat flow](frames/steady-heat-flow.png) accepts a boundary condition such as `fixed 400`. A number and a sentence require different editing support.

**Change and check.** Show the legal choice, value and unit in the same reading unit. State the origin and direction for positions. Keep an exact-text path for compound expressions. Test negatives, localized decimal punctuation, paste and an intermediate trailing decimal separator.

<a id="g37"></a>

### 37. Choice versus free text

A field with two valid directions asks someone to memorize spelling, capitalization and legal variants. [Simulation assumptions](frames/qty-case.png) mix direction, titles, time offsets and references. Each looks equally open-ended.

**Change and check.** Offer named alternatives for a closed set, completion for references and free text where arbitrary input really is valid. Preserve the original serialized value. Keyboard users should be able to see the current choice, change it and cancel without guessing a spelling.

<a id="g38"></a>

### 38. Direct manipulation and exact entry

A spatial dimension is easiest to understand on the object and easiest to reproduce as a number. [Dimensioned solid](frames/dimensioned-solid.png) already gives six parameters distinct, compact names. The missing link is identifying the edge, hole or wall affected by each one.

**Change and check.** Focusing Bore diameter should mark the bore. Editing the bore should reveal its exact value and unit. A pointer drag and typed value should produce the same proposal. Preserve an alternative to dragging for every precise operation.

<a id="g39"></a>

### 39. Structured input and lossless paste

A JSON editor can be the right tool for an expert importing a case. It is a poor sole explanation of which object to change. In [model refresh](frames/revision-repaired.png), the caption does explain “null for fixed”. The user still has to translate “keep this post here” into `{"post":null}`, matching the old ID and spelling valid JSON.

**Change and check.** Offer a named decision for each unmatched placement and keep the exact payload available. Round-trip an example with optional fields, comments where supported and values the structured editor does not understand. Refuse lossy conversion visibly.

<a id="g40"></a>

### 40. Composition and reuse

A Castle assembled from good parts can still be a poor whole. [IDE](frames/ide-castle.png) inherits the explorer's initial administrative controls. [Organ settings](frames/organ-settings.png) inherits another application's navigation. A nested component can bring along a second title, route, empty state and scroll boundary.

**Change and check.** Give a host a way to embed the relevant task and declare who owns title, selection, primary command, scrolling and errors. Replace a hatch width with a path, then replace explicit Apply with a live edit. The host should adapt the structure without losing the identity of the edited object.

<a id="part41"></a>

## 41–50 · What the theme can and cannot express

<a id="g41"></a>

### 41. Design token

A token is a named decision used by multiple parts. A semantic token states a purpose, such as text on a selected row. The [token declaration](../../../../crates/presentation-models/src/tokens.rs) defines 40 choices, 19 RGBA values and 21 numbers. Here is the full vocabulary grouped by the decisions it can express.

| Purpose | Existing identifiers | What remains difficult to express independently |
|---|---|---|
| Surfaces and meaning | `Surface`, `Ink`, `Accent`, `Warning`, `Error`, `SandBackground`, `SandBorder`, `SandInk`, `TableGrid` | Resting edge, subtle secondary ink, selected ink, selected fill and focus on selection |
| Canvas and editing | `CanvasBackground`, `CanvasGrid`, `CanvasPattern`, `GridSpacing`, `GridThickness`, `Connections`, `ConnectionFill`, `ControlsCornerColor`, `ControlsCornerTransparency` | Distinct local treatment behind prose, world guides and selection handles |
| Geometry and spacing | `Width`, `Height`, `Roundness`, `BorderWidth`, `Spacing`, `Padding`, `ControlRoundness`, `ControlBorder`, `PanelWidth`, `CustomizationWidth`, `TooltipWidth`, `TooltipRoundness` | Caption gap versus group gap, hit area versus drawn edge, space needed by subject |
| Type and symbols | `FontSize`, `IconSize`, `IconPadding` | A portable hierarchy for titles, working values, prose, metadata and changing digits |
| Clock | `ClockTrack`, `ClockEvent`, `ClockOverlap`, `ClockPresent`, `ClockMuted`, `ClockRangeWidth`, `ClockLabelGap` | This family already distinguishes visual roles by their meaning in the instrument. |

**Change and check.** Add a role when two uses of one choice must vary independently. First try a derived color or layout rule. Avoid exposing dozens of new sliders to solve a composition problem.

<a id="g42"></a>

### 42. Token aliasing

Aliasing means different names resolve to the same value. In [controls](../../../../crates/controls/src/look.rs), MUTED uses Ink, SELECTED and BORDER use Accent, and PANEL and SURFACE use Surface. [Components](../../../../crates/components/src/look.rs) also maps FIELD and RAISED to the surface slot. In Dark, the preset canvas, surface and Sand background start at `#121214`. This is a combination of shared references and equal defaults, which behave differently when customized.

**Change and check.** Change Accent alone. The caret and relevant active marks can change together. An untouched field, every divider and a selected row's text should not all be forced to depend on that decision.

<a id="g43"></a>

### 43. Contrast pair

Readability belongs to a foreground and its actual background together. [Dropdown rows](../../../../crates/controls/src/dropdown.rs) can fill the chosen row with SELECTED while continuing to draw the text with INK. The four native captures below were reproduced pixel-for-pixel on the installed build.

| Selected Protein option | Ink | Selected fill | Approximate contrast | Driver pixels at 3 to 1 | Pixels at 3 to 1 in the 90 × 20 text sample |
|---|---|---|---:|---:|---:|
| [Lince Dark](frames/dark-theme.png) | `#F8FAFC` | `#6366F1` | 4.27 to 1 | 573 | 167 |
| [Lince Light](frames/light-theme.png) | `#121214` | `#3730A3` | 1.88 to 1 | 337 | 0 |
| [Moss](frames/moss-theme.png) | `#E0E8CE` | `#95C77D` | 1.55 to 1 | 385 | 0 |
| [Comfy Pink](frames/pink-theme.png) | `#603F33` | `#C12D68` | 1.70 to 1 | 563 | 0 |

**Change and check.** Choose selected foreground and fill together or use a slim marker on the normal reading surface. The shared helper's own stated goal is 3 to 1. Chapter 02 proposes 4.5 to 1 for ordinary text as a stronger release target. Check the actual rendered pair after overrides, transparency and focus. None of these four default selected pairs reaches the proposed stronger target.

![The selected stripe in Light makes Text contains harder to read than the alternatives.](frames/light-theme.png)

<a id="g44"></a>

### 44. Focus, hover and selection

Focus answers where the next keystroke goes. Selection answers which value is in force. Hover answers what the pointer is over. In the [large-text menu](frames/big-filter.png) Kind can have keyboard focus while Text contains remains chosen. Collapsing these into one highlight destroys information.

**Change and check.** Give selection a persistent mark and focus a separate outline with space around it. Hover can be quieter. Begin with a 2 px ring and a 2 px gap as a trial. Put focus on a different row, move the pointer to a third, press Escape, and verify both the value and return focus.

<a id="g45"></a>

### 45. Surface hierarchy and occlusion

A transient popup has a real reason to show a boundary. It covers something else. An ordinary section can often use a heading and space. The same heavy edge at both levels makes a borrowed panel feel like another window and a real floating window hard to locate.

**Change and check.** Use one elevation cue at the occluding boundary. Place [Matches](frames/first-press.png) over a dense form and over a world surface. Its edge, anchor, active row and dismissal route must be legible in both. A shadow cannot correct wrong geometry.

<a id="g46"></a>

### 46. Inheritance and overrides

Inheritance is where a value comes from when the current object does not supply one. In `ThemeSettings::resolve` the order is individual override, type override, global override, then preset or defaults. Workspace canvas colors have their own scope. The six style kinds are Square, Text, EditableText, Record, TimeCastle and Fiote. A Store shelf is a different classification.

**Change and check.** In the [two-note example](frames/override-order.png), the individually yellow note remains yellow when the type turns red. That precedence works. Show the origin next to the value, a way to inherit again and which other items a broader change reaches. Test the same override after moving the note.

<a id="g47"></a>

### 47. Density versus scale

[Theme scaling](../../../../crates/content/src/theme.rs) uses spacing 8, padding 8 and type 16 as reference values. Changing a multiplier preserves differences in local base values. Moss starts at 9/10/16 and Comfy Pink at 10/12/17. Multiply a stack of individually reasonable gaps and the first useful field moves below the fold.

**Change and check.** Treat compactness as a layout decision. Protect readable values and hit areas while reducing duplicate rows and unrelated decisions. Test compact spacing with large type and generous padding with normal type.

<a id="g48"></a>

### 48. Button anatomy

[The controls helper](../../../../crates/controls/src/look.rs) uses a 30 px minimum height with 8 × 5 padding. [The components helper](../../../../crates/components/src/parts.rs) computes vertical padding from a target line height. [The Records kit](../../../../crates/records/src/kit.rs) can use a box with a child label and a separate semantic name. Similar pixels at one size conceal different responses to scaling.

**Change and check.** Share minimum hit geometry, baseline, pressed state, focus treatment and accessible naming. Keep a plain label implementation and a compound implementation where useful. Compare the same caption at two sizes and with an icon.

<a id="g49"></a>

### 49. Feedback beyond color

A red edge does not tell someone whether their input is incomplete, outside its range or in conflict with a saved revision. A bright fill does not explain why a choice is unavailable. [Estimate validation](frames/bad-time.png) preserves the text and gives a useful reason, but the reason is distant from the value.

**Change and check.** Attach the reason and recovery to the input, retain it after focus moves, and expose the relationship semantically. Mark the pending and accepted states in words. Remove hue and try the correction again.

<a id="g50"></a>

### 50. Appearance as a property of the object

The theme vocabulary splits panel surfaces from Sand surfaces. A change to Sand background may leave a panel driven by Surface unchanged. A text Sand can intentionally be transparent. An object that looks like one rectangle can be made from multiple paint sources.

**Change and check.** Highlight the affected region while selecting the property, and show its effective source. Distinguish “this panel”, “this note”, “all editable text” and “workspace canvas”. Preview each on a real sample, then reverse just that scope.

<a id="part51"></a>

## 51–60 · When the environment changes

<a id="g51"></a>

### 51. Spatial stability

People learn where things are relative to other things. At [364 px wide](evidence/dec16/contact-364.png), Add contact starts at (262, 42) within Organ Castle. At [363 px](evidence/dec16/contact-363.png), it starts at (10, 78). A one-pixel resize moves a learned destination 252 px left and 36 down. The output stays 730 × 690, the Castle stays 540 high, and “Luna” survives. The displacement is real even though data is intact.

**Change and check.** Reserve a predictable position for the current place and its primary action. Let the remaining destinations use a labelled list when they no longer fit. Drag slowly through this width in both directions, watching the current page, insertion point and pointer target.

<a id="g52"></a>

### 52. Overflow policy

Wrapping is a layout algorithm. It cannot tell a person which commands vanished, which are still on the same page, or whether the last row belongs to the next section. Hiding every excess button in a menu can produce the opposite failure. Scan can disappear just when somebody needs it.

**Change and check.** Decide by function. Related toggles move as a group. Long destination lists show the current choice and a visible way to open the list. Repeated low-risk options can move into a named secondary menu. A blocker, Stop, a changed audience and the action required to finish stay reachable. Compare [Dark](frames/add-contact.png) and [Pink](frames/pink-organ.png) while halfway through pairing.

<a id="g53"></a>

### 53. Minimum and preferred size

A preferred size gives a component room to breathe on placement. A minimum size expresses the smallest arrangement in which its task still works. A view onto a large world can be small. A long strip of seven separate items can be legitimately wide. Resizing the computer window only tests clipping if the item itself stays fixed.

**Change and check.** Give each family a useful small state. For a map, keep the point and scale. For a form, keep the current decision and a route to the next one. For Kanban, show a legible lane with the current item and adjacent destinations. Test at the same output with a resized root, then with the same root on a smaller output. Record both sizes.

<a id="g54"></a>

### 54. Localization

Translation changes the shape of a task. In a 520 × 540 Todo the 95 px [Show ids](frames/br-task-en.png) becomes a 236 px [Mostrar identificadores](frames/br-task.png). Undo moves from y 104 to 142. The task list falls from 222 to 184 px high. A diagnostic option has spent 38 px of the working list. [After completion](frames/br-after.png), the empty state and Saved appear in English. [Undo works](frames/br-return.png).

**Change and check.** Translate whole journeys, including errors, confirmation and reversal. Give technical identifiers a stable, secondary route. Switch language while the task is selected. Preserve the selected task, reading position and route to undo. Also check the [mixed Edit panel](frames/br-edit.png).

<a id="g55"></a>

### 55. Text enlargement

At 332 × 540 in Dark, the connection sentence ends at y 224. About 41% of the object is spent before the form. At [text size 24](frames/large-type.png) five rows and a three-line status end at 351. The first field begins 199 px into the scrolling content. The figure 199 is local to that content. The field misses the first view. In [Protein](frames/big-filter.png) the closed control grows to 41 high while open rows remain 32.

**Change and check.** Let line metrics set row height. Reconsider which controls are present before shrinking type. At the enlarged size, find the first input, read the chosen condition, change it by keyboard and reach the bottom action without a clipped label or hidden caret.

<a id="g56"></a>

### 56. Placekeeping

Changing an option can move the option, its neighbors, the scroll origin and the focus independently. Expanding a form halfway down a long inspector requires the person to find the same subject again. In [the parts list](frames/many-parts.png), navigating past a page can itself require scrolling to discover the page controls.

**Change and check.** Remember the stable item and field, cursor selection and position relative to the visible edge. On collapse, restore focus to the trigger. If the subject was removed, select a meaningful neighbor and name the change. Try opening advanced settings, changing a value, backing out and reopening.

<a id="g57"></a>

### 57. Object selection

Editing in a spatial environment involves several possible subjects. A click can select the placed item, a control inside it, a Record it represents or the world behind it. In the [note example](frames/which-layer.png) the first question is which part is being changed. “Editable text 1” tells less than “Night shift” plus the object type.

**Change and check.** Highlight the affected geometry and show the human name in the inspector. Make a second step into a child explicit and reversible. Start at the glyph, the empty margin and the edge. Compare selected identity, highlighted bounds and the object named by the next command.

<a id="g58"></a>

### 58. Inspector relevance

A builder asking for text wrap can pass universal properties for unrelated concerns. The measured scroll positions in [the note](frames/text-way.png) are approximately 1,607 for Name, 2,129 for Sand settings, 2,360 for text and 2,502 for wrapping. The outside measures 248 × 184. [Free text placement](frames/inner-width.png) gives 216 × 152 with 16 px insets. [A different inspection](frames/inspect-entry.png) reports a live TextInput of 214 × 26. These values measure different objects.

**Change and check.** Start with the selected note's content and wrapping. Name the dimension being edited, show its bounds and expose the parent relationship on demand. Keep body, interaction, lighting and advanced component settings searchable. Compare which box changes when setting text width and then item width.

<a id="g59"></a>

### 59. Usable work area

A panel can stay perfectly within the usable screen and still leave no practical space for the work. With Edit at 420 on the left and Item controls at 300 with a 12 px right inset, the horizontal opening is the output width minus 732. Vertical controls and camera position can further constrain it.

| Output width | Free width | Consequence for a 248 px note |
|---:|---:|---|
| [800](frames/which-layer.png) | 68 | At most 27% of its width is available in the gap. |
| [944](frames/width-budget.png) | 212 | Moving the camera alone cannot fit it at this scale. |
| 980 | 248 | Arithmetic minimum with a perfectly placed note, before handles or margin. |
| [1,240](frames/width-relief.png) | 508 | The captured note and both ends of its sentence fit. |

![The workspace with both panels open. The 68 px gap is narrower than the selected note.](frames/which-layer.png)

**Change and check.** Respect the Edit panel's required top-left bounds. Reuse the available inspector space or temporarily replace a secondary panel. If the camera moves, restore it. Measure visibility of the active edge and the text while editing, including the area that can actually receive pointer events.

<a id="g60"></a>

### 60. Semantic zoom

Semantic zoom changes what is represented when there is too little room to read the full object. Scaling every control down makes the user's objects into illegible drawings. [Overview](frames/overview.png) and the transition from a globe to a room present two distinct needs for recognizable landmarks across scales.

**Change and check.** Try three distances. At a distance identify the collection, location and any issue demanding attention. Closer, identify an object by its own content. Up close, reveal its editable details. Follow one selection through all three and return by keyboard. Preserve coordinate system, orientation and current time where relevant. This is a proposal to test.

<a id="part61"></a>

## 61–70 · Which action reaches which object?

<a id="g61"></a>

### 61. Hit testing

Hit testing determines who receives an event at a point. In a 560 × 680 Record Castle on a 740 × 850 output, Title is 536 × 40. In two fresh trials, a one-pixel gesture to the right begins at y 17. At [x 359](evidence/dec16/title-359.png) Title ends empty and loses focus after “Night”. At [x 360](evidence/dec16/title-360.png) it keeps both text and focus. These coordinates are relative to the control. The discontinuity corresponds to the initial 360-wide popup.

![The initial Matches list overlaps the region where the user begins an edit.](frames/first-press.png)

**Change and check.** Make the visible editing region and its event region agree. Sweep both sides of this boundary with a click, drag and touch where supported. Check the receiving object and text after the very first keystroke. Verify list selection separately. A single test at the center cannot establish that the whole field works.

<a id="g62"></a>

### 62. Popup anchoring

[Record creation](../../../../crates/records/src/create.rs) requests a list below the input. The [initial view](frames/first-press.png) has a 360 × 280 list across the entry region. [After Escape and typing](frames/direct-recovery.png) the 536 × 280 list sits below it. Two opening paths produce different relationships between the same objects. The request for placement is only one stage of that process.

**Change and check.** Resolve the anchor against the final laid-out input on first open and after scroll, movement and resize. Flip to the side with room or shorten the list. Never intercept the source field. Exercise every edge and a second level of popups. Verify that the first pointer event cannot activate the layer behind a dismissed popup.

<a id="g63"></a>

### 63. Focus and return focus

[Typing immediately](frames/direct-key.png) filters for Night shift. [Clicking first](frames/direct-lost.png) can leave Title empty. Autocomplete therefore appears reliable to someone who already knows how to operate it. The keyboard route masks a defect encountered by someone deliberately choosing the field.

**Change and check.** Draw a distinct focus indicator. Opening suggestions can keep typing in the source field while arrow keys move the highlighted result. Escape restores the invoking field and caret. Tab leaves in reading order. Try this with a filled field and a selection halfway through a word.

<a id="g64"></a>

### 64. Keyboard priority

A desktop has multiple plausible owners for Enter, Escape, arrows, Delete and typing. Enter can open the first Record match, act on a task, or apply an Operation to a quantity. A hidden assumption about priority can mutate personal data while the person is trying to navigate.

**Change and check.** Show the current binding next to the selected result when the consequence might surprise. Let an active editor handle text keys. Route cancellation to the innermost active layer first. Exercise Enter with zero, one and two matches, then Escape through suggestions, editor and workspace. Test an input method composing text before binding Enter.

<a id="g65"></a>

### 65. Command target

[Organ Castle](frames/size-refused.png) reports “Unpinned · Fixed depth”, yet Width − produces a pinned-item refusal. [A note](frames/size-again.png) and Width + reproduce the mismatch. [The layout resolver](../../../../crates/stage/src/shell/tiling/steps.rs) considers keyboard focus before sole selection. This supplies a hypothesis to trace. It does not establish which object received these two commands.

**Change and check.** Capture the selected identity, focused control, resolved item and its actual pin state on dispatch. Derive the label, enabled state, mutation and refusal from that same target. Focus a panel button while a different item is selected, then repeat with a truly pinned item. The refusal should name the affected object and a remedy.

<a id="g66"></a>

### 66. Scope

Scope is the set of things an action will change. A note's characters, the box holding them, the defaults for future notes and the appearance of all existing notes can be reachable from the same editing session. [The two-note trial](frames/target-theme.png) proves a precise change to one item is already possible.

A saved [two-Sand interaction](#local) makes the distinction concrete. The label can be independent while the event still changes every target with the same name.

**Change and check.** Keep the scope in the action's wording whenever a mistake could spread. Preview affected instances, including those off camera. Apply a property to one note, all notes of that kind, and the workspace. Inspect the second note after each step.

<a id="g67"></a>

### 67. Side effects

[Operation](frames/operation.png) looks like a terse place to find something. Completing a Record reference with Tab and pressing Enter can set its quantity to zero. In a life system that quantity might encode an outstanding action. A quick way to find a Record and a quick way to change its state have very different consequences.

**Change and check.** Before execution, show the named Record, effective verb and old and new quantity with the relevant unit. Offer an explicit open action alongside it. Preserve direct typed commands for experienced use. Ask a first-time user to look up the Record without changing it, then deliberately perform and reverse the operation.

<a id="g68"></a>

### 68. Reset scope

[Customization](../../../../crates/workspace/src/customization.rs) has a broad reset that keeps the selected scheme while clearing multiple families of overrides, including individual items and canvas changes. A Reset next to a property and one next to a preset can therefore differ enormously in cost.

**Change and check.** Use distinct verbs such as “Use inherited text color” and “Clear appearance overrides”. Show the categories and number of affected objects before the broad reset. Offer a reversible preview. Try with a private item override, a type change and a separate canvas change. Check everything that was meant to survive.

<a id="g69"></a>

### 69. Pending work and repeated presses

A button that responds immediately can start something that finishes later. Import, Send, Sync, Run and live component editing need an intermediate state. Without it, a second press might look like the only way to learn whether the first press registered. This is a risk to test. I have no evidence of a duplicate transfer.

**Change and check.** Show the pending operation on its subject. Keep unrelated work available. Coalesce duplicate presses for the same request or distinguish separate intentional requests. Interrupt a run, switch workspaces, return and retry. Count actual operations and make a late answer unable to overwrite a newer result.

<a id="g70"></a>

### 70. Capability and availability

[Part text](frames/inspect-draft.png) accepts “Relief shift”. In the installed build [Apply](frames/inspect-failure.png) then reports editing unavailable and the draft is gone. The checkout has a newer [canvas inspector](../../../../crates/interface/src/canvas_host/inspector.rs), [scene connection](../../../../crates/interface/src/scene_doc/network.rs) and [detached fallback](../../../../crates/workspace/src/component.rs). It can wait for a canvas receipt. The installed failure is a regression test for the newer paths.

**Change and check.** Explain missing capability before inviting an edit. If availability changes after typing, preserve the draft for retry or copy where safe. Exercise successful acknowledgement, refusal, timeout and detached mode. Confirm the live part actually changes on success and that sensitive values remain excluded.

<a id="part71"></a>

## 71–80 · What does Lince actually remember?

<a id="g71"></a>

### 71. Feedback

Feedback should resolve the uncertainty created by a particular action. [Finishing a task](frames/br-after.png) and [undoing completion](frames/br-return.png) both say Saved. The task disappears and reappears correctly. The same word confirms opposite changes, and it does not identify the task.

**Change and check.** Use the smallest sufficient response. For a visible toggle, a change on the object may suffice. When a row vanishes, name it, say what happened and retain Undo. For a background operation, give an inspectable history. Ask what happened after someone looks away during the change.

<a id="g72"></a>

### 72. State model

A text box holds wording a person is still composing. The program may also have a parsed candidate, a calculated preview and an accepted value. All four can legitimately differ. When they are drawn as one decision, users must learn a hidden order of button presses.

[Compare lamp behaviors](../../../../crates/interface/src/driver/compare_behaviors.rs) keeps separate input strings, draft variants, optional traces and configuration. Preview reads the edited strings on its own side. Adopt uses the parsed variant already held in the draft. Discard resets the draft and removes the trace while the editor strings can remain unchanged.

| Step in [the replay](replays/28-verify-adopt.case) | Editor A | Parsed A | Accepted A in this session | What a user can conclude |
|---|---:|---:|---:|---|
| Start | 250 | 250 | 250 | A and B begin at 250 and 550 ms. |
| Type 750, Preview A, Adopt A | 750 | 750 | 750 | The first acceptance agrees. |
| Type 1200 without Preview | 1200 | 750 | 750 | A new candidate exists only in the field. |
| [Adopt A again](evidence/dec16/lamp-adopt.png) | 1200 | 750 | 750 | The same positive message can be read as acceptance of 1200. |
| [Discard, Preview B](evidence/dec16/lamp-readback.png) | 1200 | 750 | 750 | The comparison reports A 750 and B 550. This checks the accepted pair indirectly within this session. |

**Change and check.** Decide whether Adopt accepts the current valid input or a particular reviewed revision. The first must read the current candidate. The second must make a changed candidate ineligible until reviewed again. Run the table without inserting a helpful Preview. Check the receipt and reopen independently.

![Lamp A's field shows 1200 while the comparison obtained through B reports 750.](evidence/dec16/lamp-readback.png)

<a id="g73"></a>

### 73. Provenance

Provenance tells the reader which object, inputs and moment produced a result. A precise matrix, trace, rendered region or stock total can appear more trustworthy than its connection to the current draft warrants. In [the registration result](frames/scale-matrix.png), long decimal expansions dominate the evidence needed to judge alignment.

**Change and check.** Show the source and revision, relevant units and a concise reason to trust or question the result. Let someone inspect or copy the exact matrix. Change one source point. The original fit should remain attributable to the old points even if the new computation fails.

<a id="g74"></a>

### 74. Acknowledgement

A click is local. A valid candidate, an accepted change, a saved Record, delivery to another Cell and confirmation by another Person are different events. “Adopted Lamp A” in the example could be literally true about the program's draft and still mislead about the visible value.

**Change and check.** Derive a message from the receiver's result. Include the subject and decisive value, such as “Lamp A now uses 750 ms”. Use pending when receipt is outstanding. Simulate refusal, cancellation and an older response arriving after a newer one. Assert that each visible claim agrees with the state it names.

<a id="g75"></a>

### 75. Stale output

Stale means the inputs under which a result was produced have changed. [Steady heat flow](frames/solver-old.png) leaves a 400 K result and 200 W beside a new 600 K boundary. Solving the revised example yields 600 W. [Laminate layup](frames/layup-stale.png) can show six plies under zero requested stacks. The earlier result is valuable reference data.

**Change and check.** Mark the last successful run with its input summary as soon as an influential input diverges. Show what changed. Prevent exporting an old result as the current one. Edit a value, restore the previous equivalent value, run an invalid case, then a valid one. Confirm the label follows the true dependency.

<a id="g76"></a>

### 76. Input validation

A useful error identifies the exact value, what it should be, where to fix it and what survived. [“Invalid mesh”](frames/solver-bad.png) after typing “oops” into Axial cells asks the person to diagnose the solver. [Structure](frames/position-refusal.png) supplies a much better clue with the permissible range −1.55 to 1.55 m.

**Change and check.** Put a local error beside Axial cells with the rejected text available for editing and the expected kind of number. Preserve a labelled previous result. Allow intermediate typing such as a leading minus. Press Run with two independent errors. Make both discoverable and take focus to the first.

<a id="g77"></a>

### 77. Cancel, discard and clear

Cancel usually closes the latest operation. Discard names a loss of edits. Clear names an object that will be emptied. In [Replace a place region](frames/region-pending.png), Cancel preview also [clears the candidate products](frames/region-clear.png) to `[]`. A second preview needs the products again. The preview and the material used to make it have different value to their author.

**Change and check.** Cancel the preview while retaining the input. Name a separate “Clear candidate products” action if needed. Paste an expensive candidate, preview, cancel, correct one entry and preview again without recovering the original from elsewhere.

<a id="g78"></a>

### 78. Undo and checkpoints

Undo should name which history it walks. [Cell garden](frames/garden-before.png) can undo a normal Step from generation 1 with 61 live cells to generation 0 with 53. [Clear followed by Undo](frames/garden-clear.png) reports nothing to undo. [Reset](frames/garden-reset.png) returns to an empty seed. Clear has changed the baseline and the recovery history.

![Clear leaves an empty seed. The user can reach Undo, yet the previous seed cannot be restored from this history.](frames/garden-clear.png)

**Change and check.** Offer a checkpoint for replacing a seed or explicitly name the irreversible change before it happens. Preserve quick stepping. Compare ordinary Step → Undo, Clear → Undo, Reset and reload. In [place replacement](frames/region-restore.png), the fresh commit and undo path already demonstrates a useful checkpoint.

<a id="g79"></a>

### 79. Persistence

“Still visible”, “accepted by the running model”, “restored on reopen”, “on disk after a restart” and “present on a different device” require different evidence. [Reopening an assembly](evidence/dec16/hinge-reopen.png) can give a current angle of 90° beside a 45° editor. A preserved target can be useful. Its meaning is unresolved unless the two angles are named.

**Change and check.** Label “Current shoulder” and “Next target” if both are intentional. Offer to copy the current value into the draft. Close just the editor, reopen the assembly, restart in an isolated profile and read the same object. Record which level succeeded. Reopening the panel alone cannot establish durability.

<a id="g80"></a>

### 80. Recovery

The point of an error message is to make the next attempt succeed. [An invalid appearance link](frames/repair-start.png) can be [repaired](frames/repair-success.png), yet the field still contains `dim`. [Preview again](frames/repair-loss.png) and the error returns. The repair changed the parsed binding to `lit` while leaving the editor capable of replacing it immediately.

**Change and check.** Repair the editable source as well as the derived state, or offer a visible proposed diff if automatic replacement would erase work. Immediately repeat the exact operation that failed. Then change an unrelated field and retry. A recovery that relies on avoiding a particular button is incomplete.

<a id="part81"></a>

## 81–90 · Meaning, agency and evidence

<a id="g81"></a>

### 81. Data and presentation

The same Record can appear as a query result, a card in an Area, a task and a node in a relation view. [Changing presentation](frames/spawn.png) creates another object on the canvas. [Undo presentation](frames/undo-a.png) removes the Area while the Record survives. This is an important property to preserve.

**Change and check.** Use distinct commands for hiding a presentation, removing a Record from a collection and deleting the underlying Record. Show identity and affected views where a mistake would propagate. Rename a Record from one view and find it in another. Remove the presentation and verify the Record remains searchable.

<a id="g82"></a>

### 82. Visibility and audience

[Visibility](frames/visibility.png) explains inclusions and exclusions, then asks someone to combine data kind, Record and Organ mentally. A rule editor alone leaves the most important question unanswered at the point of action. Can this specific person see this particular thing, and by what rule?

**Change and check.** Offer a concrete preview for a chosen reader, with the deciding rule and the consequence of the pending change. Include attached data and restricted location details in the check. Try overlapping rules with two prepared identities. Never expose hidden content to the reader while explaining a denial.

<a id="g83"></a>

### 83. Identity, trust and authority

A connected Cell, membership of an Organ, evidence about someone and authority to sign a Transfer are separate facts. [Trust](frames/trust.png) puts examination and disclosure in the same column. [Transfer](frames/transfer-block.png) can accept the first attempt to create before explaining that a Person signer is required.

**Change and check.** Identify who is acting, the context, who will receive anything and what is authorized. Separate reviewing evidence from sending it. Show the missing signer and a route to resolve it at New transfer. Test the route with no signer, the wrong prepared identity and a valid prepared signer.

<a id="g84"></a>

### 84. Synchronization, publication and exchange

Opening a local file, refreshing a source, offering a workspace, publishing a copy and agreeing to a Transfer imply different relationships to the original and the other participant. [Sync](frames/sync-castle.png) starts at folders. [Activity](frames/sync-log.png) is distant. [Transfer](frames/transfer-castle.png) gives empty status totals enough weight to compete with the next obligation.

**Change and check.** Before action show source, direction, destination, whether future edits propagate and what can be reversed. After action show the last confirmed state and any remaining obligation. Ask who has a copy, what happens on another edit and whether someone has promised anything. Use isolated fixtures.

<a id="g85"></a>

### 85. Automation and causality

[Karma](frames/karma-castle.png) says the service is running in the Cell. That does not tell a user whether a particular rule is enabled, its condition currently holds, it already fired or a resulting action was confirmed. [Frequency](frames/frequency-castle.png) starts one step earlier with a time pattern. A rule triggered at the wrong local time can be correct according to a schedule the user never understood.

**Change and check.** Explain the next occurrence in the current zone and the last evaluation in human terms. Trace condition, observed value, threshold, proposed consequence, approval if relevant and resulting Fact. Pause a prepared rule and verify what happens to queued work and future evaluations. Inspect why it did nothing as easily as why it fired.

<a id="g86"></a>

### 86. Quantity, stock and commitments

A Record's negative quantity can express a Need, a positive quantity a Contribution and zero neither. In [Todo](frames/task-added.png), −1 can describe an outstanding task. A promise to contribute three units, three units observed on hand, and three units moved are distinct statements. A shared numeric editor cannot supply the missing semantics.

**Change and check.** Name the quantity, sign convention, unit, owner and effective time in context. Separate current stock, promised movement and confirmed change. Keep raw values inspectable. Use a prepared example of five units on hand and two promised. Ask what is physically present before and after confirmation. Never infer a physical stock change from a proposal alone.

<a id="g87"></a>

### 87. Reference frames and live devices

[Topology](frames/topology.png) exposes position and orientation as values a person must relate to a scene. [Physical Workspace](frames/physical-workspace.png) can report Connected and zero projector windows beside empty device and surface arrays. A functioning connection says little about what will actually move or light up.

**Change and check.** Identify the coordinate frame, unit, orientation and selected body, sensor or surface. Keep actual readings, simulated observations and requested targets distinguishable. Show the selected axis on the object. Before any live action identify the real destination and a reachable stop control. Verify first with a simulated device and a disconnected one.

<a id="g88"></a>

### 88. Delegation and human control

[Fiote](frames/fiote-castle.png) begins with names and a conversation. [Manage Fiote](frames/fiote-manage.png) can ask for a selection after the list disappears. [A blank request](frames/fiote-empty.png) gives an opportunity to check whether sending is possible. Choosing a conversation, configuring a provider, inspecting the outgoing request and authorizing changes are different decisions.

**Change and check.** Start ordinary edits [from the current conversation](#fiote). Retain the selected Fiote through management and back. Show model choices in provider setup and new thread creation. Show recipients, supplied context and permitted actions in the conversation. Make Stop and the pending proposal reachable. Show a proposed Record edit, reject it, and check that the Record did not change. Test without sending personal information or credentials.

<a id="g89"></a>

### 89. Semantic and visual verification

A named control in the software tree proves it was described. Pixels inside its rectangle prove something was drawn. Neither alone proves the intended words were readable. The [driver](../../../../crates/interface/src/driver/run.rs) checks paint within control bounds. The Light row passes with 337 qualifying pixels. The visible stripe itself contributes zero at the threshold. The adjacent pale row alone can supply all 337. A check that includes this margin can succeed without a single readable letter.

**Change and check.** Verify identity, text, role, value, state and focus order. Inspect the pixels where glyphs should be, then attempt selection and read back the value. Use the actual accessibility bridge and assistive tools separately. Finally ask a person to identify the choice without the control tree or a hint. Each test can fail independently.

<a id="g90"></a>

### 90. Reproducibility and usability

A repeatable driver sequence is strong evidence for a specified input and state. It cannot tell how often a user encounters the problem or whether the new wording makes sense. The earlier [Area overlap](frames/area-interference.png) and [clear path](frames/area-clear.png) show different outcomes. Treat the obstruction as intermittent until its state and cause are isolated.

**Change and check.** Record build, fixture, viewport, component size, camera, input method, language, scheme, text size, focus and exact event order. Compare geometry and outcomes. Then run the task with someone who has not seen the route. Count false starts, requests for help and unintended effects as well as elapsed time.

<a id="builders"></a>

## Where to look when a new Castle inherits the problem

A developer can do the locally reasonable thing, use the shared helper and still get a poor result. The helper often knows the maximum number of characters yet knows little about what a value means. The following implementations are a useful place to intervene. The names are relative to `crates`.

| Construction path | What the code already does | Where the user pays for a missing decision |
|---|---|---|
| [controls/src/look.rs](../../../../crates/controls/src/look.rs) | Provides both an editor and a field with a caption. Several border and state roles use Accent. | The caller has to know whether it already supplied a visible caption. A user changing Accent inherits decisions about outlines and selected rows. |
| [components/src/parts.rs](../../../../crates/components/src/parts.rs) and [records/src/kit.rs](../../../../crates/records/src/kit.rs) | Offer convenient buttons and rows with different layout rules. | The person adding a command can cause an existing verb to move or be cut off without changing that verb's code. |
| [interface/src/place_form.rs](../../../../crates/interface/src/place_form.rs) | Builds fields down the parent with the same 8,192-character limit, then a wrapping action row and result. Keeps accepted data separate. | The same construction can present a path, a geometric tolerance and a set of control points. The active source and actual changed region need a representation of their own. |
| [interface/src/lab_form.rs](../../../../crates/interface/src/lab_form.rs) | Puts each caption and editor in a row. A reducer can refuse a candidate while retaining the accepted document. A function can restore field values from that document. | A long caption competes with its answer. A saved document surviving a refusal is useful only if the user can tell what is still applied. |
| [interface/src/driver/science_study.rs](../../../../crates/interface/src/driver/science_study.rs) | Uses the shared captioned field. | Keep the two equal readings distinguishable. Verify the name, unit and value remain readable together with longer labels. |
| [interface/src/specialist_study.rs](../../../../crates/interface/src/specialist_study.rs) | Takes inline JSON up to 65,536 characters or a file. A nonempty file path selects the file route. Cancellation protects against late answers. | Editing the visible inline text can leave the selected source unchanged. Mark the active source before Run and the actual source on the result. |
| [interface/src/driver/specialist_study.rs](../../../../crates/interface/src/driver/specialist_study.rs) | A different implementation with the same filename uses source, parameter string and subdivisions. | The user must assign a unit and meaning to individual positions in the string. Keep the exact form for paste and provide named edits for the parameters. |
| [workspace/src/tabs.rs](../../../../crates/workspace/src/tabs.rs) | Reserves room for the shown member of a compact group and offers More tabs. | This is a useful precedent for a selected destination that remains visible. Test its tradeoffs before applying the same pattern to Organ. |
| [workspace/src/confirm.rs](../../../../crates/workspace/src/confirm.rs) | Gives Cancel initial focus, explains that Records survive and distinguishes program windows from canvas items. | This is a useful precedent for naming destructive scope. Apply the same precision to resetting appearance and replacing a seed. |

**Who decides what.** The domain supplies the subject, range, unit, source, allowed action, effect and persistence. The control supplies a visible and semantic name, edit behavior, focus, validity and recovery. The enclosing surface supplies order, grouping, available room and a route to the next action. The theme supplies tested visual roles. If a row layout has to guess which of eight actions is safe to hide, the missing information belongs to the enclosing surface.

**A practical composition test.** Put one hatch width, its current preview and Apply into 520 logical pixels. With 12 px insets there are 496 left. A 144 px name, 8 px gap, 96 px value, 32 px unit, 8 px gap and 208 px preview consume exactly 496, leaving no space for Apply on that line. The plan puts Apply under the value with the draft state. At 360 px it puts the 336 px preview above the field. When the measured name grows, move the name above its own value and keep the unit attached. Then change the number to a path, translate it, remove the preview and use live editing. The result should adapt without duplicating captions or leaving a redundant Apply. See [chapter 03](03-Controls.lingua).

**What still needs a moving test.** A still image cannot establish latency, continuity of camera movement, a missed release during a drag, accidental wheel changes or tolerance of motion. Try dragging a handle while the panel reflows, tracking a fast object, interrupting an automatic camera adjustment and returning focus after a popup. Check the pointer stays attached to the same thing. Compare with automatic movement disabled. Record event timing before attributing a failure to rendering speed.

<a id="recovery"></a>

## Ten ways to check a tool after something goes wrong

These exercises come from [chapter 29](29-Recovery.lingua). The scripts and the December 16 rerun let a reviewer attempt the same next step. In each case read both the editable value and the result. A good error message in one place can be erased by success in another.

| Tool and replay | What to do and what happened | What a repair should make possible |
|---|---|---|
| [Measured registration](replays/29-align.case) | Obtain [2 m per unit](frames/scale-matrix.png). Type a scale of zero. The fit remains until Register reports an invalid scale. Restore 2. | Distinguish an estimated scale from a requested scale. Show the old fit's status, the invalid field and the independent check before the matrix. |
| [Review model refresh](replays/29-repair-model.case) | Review pairs door with arch and flags post. [Adopt repeats the same report](frames/revision-rejected.png). [An explicit repair](frames/revision-repaired.png) using `{"post":null}` leads to a fixed placement. | Identify the unresolved post and offer “Keep post fixed”. Confirm which revision was adopted. Retain the raw mapping for bulk repair. |
| [Replace a place region](replays/29-region.case) | Preview shows three products and eight clipped faces. Cancel clears the products. Preview again requests products before committing. [A separate fresh commit and undo](replays/29-restore-region.case) works. | Cancel a preview and adjust the original products. Undo a committed change against its own checkpoint. Distinguish the two histories. |
| [Laminate layup](replays/29-plies.case) | Two stacks give six plies and 4 mm. [Zero still shows six](frames/layup-stale.png) until regeneration. The refusal mentions dimensions and 1–4096 plies. One stack gives three. | Identify Repeated stacks as the offending input. Keep the previous thickness labelled by the stack count that generated it. |
| [Steady heat flow](replays/29-temp.case) | Edit fixed 400 to fixed 600. [200 W remains](frames/solver-old.png) until Solve gives 600 W. “oops” in Axial cells yields “invalid mesh”. Four cells recover. | Associate each result with its boundary and mesh. Identify the single invalid cell-count field and preserve the useful comparison. |
| [Periodic crystal cell](replays/29-crystal.case) | [Reject occupancy 1.3](frames/cell-reject.png). Preview succeeds with [the applied O1 occupancy of 0.5](frames/cell-old.png). The rejected proposal is still visible. | Allow preview of the applied structure, explicitly label it and keep the local error available until the next valid edit. |
| [Constrained joint](replays/29-repeat-hinge.case) | Pose to the upper limit and reopen. [Current 90°, field 45°](evidence/dec16/hinge-reopen.png). Pressing Pose moves to 45°. | Predict the next motion before pressing. Show current and target on the same axis. Preserve a deliberate target separately. |
| [Structure](replays/29-repeat-door.case) | Move to 0.5 m, then try 99. The refusal gives a precise range. [Reopen replaces it](evidence/dec16/door-reopen.png) but leaves 99. Move fails again. Zero succeeds. | Explain which position reopened. Keep −1.55 to 1.55 m and the local error with the proposed target. Avoid obscuring either with a global success. |
| [Laminar channel flow](replays/29-pipe.case) | A study at 32 works. Enter 3 where 4–128 is printed. [The refusal offers several possible causes](frames/channel-range.png). Running with 16 succeeds. | Validate that integer first. Reserve source-revision diagnostics for actual source problems. Preserve the last valid run's resolution. |
| [Cell garden](replays/29-garden.case) | Compare [ordinary Undo](replays/29-undo-seed.case) with Clear → Undo → Reset. [The latter loses the seed](frames/garden-reset.png) and reports an internally consistent empty state. | Recover the previous seed or explicitly choose to replace it. State which history a reset will use. |

<a id="language"></a>

## What the Lince words mean at the point of use

The definitions below condense the [Lince handbook](../../Lince.lingua). The questions in the last column are the design obligation that comes with using each word. A user should be able to answer the question without memorizing this vocabulary.

| Word | Working meaning | What the interface owes the user |
|---|---|---|
| Cell | One running Lince. | Which running instance am I controlling? |
| Organ | A context for shared data and people, including one's own devices. | Which context contains this action? Who is participating? |
| Person | The identity on whose behalf an action can be taken. | Who acts and can this identity sign here? |
| Record | A persistent subject with a title, description, quantity and optional additional meaning. | Which underlying thing will change in every view? |
| Slug and UID | A convenient nickname and a durable identifier used to refer to an object. | Can I choose by a familiar name and verify identity when names collide? |
| Need and Contribution | Meanings expressed through negative and positive quantities. Zero represents neither. | What does this number count? Does changing it change an obligation? |
| Fact | Evidence of a confirmed change. | What happened, when, and to which quantity? |
| Assertion and relation | A concept applied to a Record. A relation also names another Record. | What is being said about this item and what does it point to? |
| Vocabulary and Ontology | Concepts come from a named vocabulary. Ontology helps examine meanings and their relationships. | Which meaning did I select when two names look alike? |
| Workspace, camera and selection | The arrangement, the viewpoint and the current subject. | Am I moving the world view, moving an item or changing its contents? |
| Sand and Castle | A piece of the interface and a composition of pieces. Store shelves can differ from the suffix in a product name. | Can I place this, edit inside it, reuse it or inspect its parts? |
| Protein | A way to select live data accessible to the user. A molecular Protein study is a different tool. | Which data, what filter and how many matches? |
| Area of influence | A spatial region with behavior or presentation effects. It can host results from a Protein. | Which boundary matters? What changes when something enters or leaves? |
| Frequency and Cadence | Recurring time patterns used by other features. | When is the next occurrence in my time zone? |
| Karma | Automation connecting a condition, a threshold and a consequence. | Why did this run, how do I pause it and what actually changed? |
| Fiote | Lince's agent environment for working with models, threads, context and proposed actions. | What information will it receive and what has it been allowed to do? |
| Sync and Transfer | Tools for exchanging or updating sources and for structured commitments between parties, respectively. | Is this a copy, a live relationship, a promise, or a confirmed change? |
| Simulation | A scenario for exploring behavior and outcomes. | Am I looking at an example, a hypothetical future using current data, or a live operation? |

<a id="evidence"></a>

## Evidence and limits

- [Original review](Design.lingua) and [screenshots](frames/) from 12 December 2026, revision `d9b8115ba42c`.
- [Catalogue captures](evidence/dec16/) and [replays](replays/) from 16 December, installed revision `6b62be13b975`. Counts use the 136 first placements. Rust references describe the checkout at `ff833aa55`. Some replays measure a known failure. A successful replay alone says nothing about acceptance.
- [Workspace evidence](#proof) from 17 December. See the [signed-in trial](../Design.md#acceptance) for the human and model checks.

- **Counting method.** For each Store placement count field and button rows under its first placed root in the driver tree, including scroll content. Width and height are logical layout dimensions. A short numeric value here means the entire initial string matched one to three ASCII digits. There are 1,405 button rows, 18 roots with at least 20, and seven with at least 40. Laboratory contributes 158. A root with no controls can still contain or coordinate other placements, as in Kanban. Counts measure implementation choices, never user effort directly.
- **Color method.** Contrast uses linearized sRGB relative luminance with 0.05 added to the lighter and darker values before dividing. The [chapter 02](02-Tokens.lingua) pixel check samples x 120–209 for 20 rows beginning at y 233 in Dark and Light, 273 in Moss and 316 in Pink. It estimates the dominant fill with channels rounded down in steps of eight. The four new screenshots match the archived images exactly. The sampled counts concern these crops and are separate from the nominal color ratios.
- **Limits.** No participant study, assistive-technology certification, remote delivery, live equipment, physical calibration, production transfer, persistent restart guarantee or exhaustive theme and composition test is claimed. The register covers the 136 Store entries and 48 built-in surfaces in the existing catalogue. A proposed test for a source-only surface is not an observed defect. The critical judgments are open to correction by a better observation.

### Regression matrix

| Vary one dimension first | Inspect | Then combine |
|---|---|---|
| Fresh placement, 332, 363, 364, 392 and 520 wide where applicable | Anchor, selected destination, first useful control, visible status, final action | Organ with large text and translated labels |
| 360 × 640 with 40 px reserved, 800 × 740, 944 wide, 1,240 wide, 1,600 × 900 | Root size versus output, working area, top edge, bottom controls, pointer reach | Both editing surfaces, a selected 248 px note and a popup |
| Lince Dark, Lince Light, Moss and Comfy Pink, then custom overrides | Foreground pair, chosen state, keyboard ring, error, edge, grid | Focus on one item while another is selected |
| English and Brazilian Portuguese, text sizes 16 and 24 | Truncation, units, empty and completion states, translated actions and return | Complete, undo, then switch language mid-draft |
| Mouse, keyboard, touch where available, zoom and multiple layers | First press, hit boundary, focus order, Escape, drag alternative | Popup at a viewport edge, behind and in front of a live Area |
| Empty, one, many, filtered, invalid, pending, refused, stale, recovered | Hidden prerequisite, retained values, current result and actual recipient | Delay an answer, change selection, retry and reopen |

**Working routes worth keeping.** Ctrl+K → `/store` → Enter opens the Store. Filter for `contact` or `pair` to find Organ Castle. In Record Castle, typing directly into the initially focused Title or dismissing the initial popup with Escape bypasses the obstructed first click in the fixture. In Protein, dismissing the second condition menu restores its focus. In Todo, Undo completion can restore the named task and quantity. These are controls for comparison during a redesign.

<a id="alpha"></a>

## Alphabetical lookup

**A** · [Acknowledgement](#g74) · [Affordance and signifier](#g18) · [Alignment and rhythm](#g27) · [Ambiguous names](#g04) · [Appearance as a property of the object](#g50) · [Automation and causality](#g85)

**B** · [Button anatomy](#g48)

**C** · [Cancel, discard and clear](#g77) · [Capability and availability](#g70) · [Caption ownership](#g33) · [Choice versus free text](#g37) · [Command search](#g08) · [Command target](#g65) · [Comparison](#g28) · [Component contract](#g31) · [Composition and reuse](#g40) · [Contrast pair](#g43) · [Current location](#g12)

**D** · [Data and presentation](#g81) · [Delegation and human control](#g88) · [Density versus scale](#g47) · [Design token](#g41) · [Destinations and commands](#g11) · [Direct manipulation and exact entry](#g38) · [Discoverability](#g01)

**E** · [Empty search and recovery](#g09) · [Empty states](#g16)

**F** · [Feedback](#g71) · [Feedback beyond color](#g49) · [Figure and ground](#g24) · [Filters](#g13) · [Focus and return focus](#g63) · [Focus, hover and selection](#g44)

**H** · [Help in context](#g10) · [Hit testing](#g61)

**I** · [Icon specificity](#g19) · [Identity, trust and authority](#g83) · [Information density](#g26) · [Information scent](#g02) · [Inheritance and overrides](#g46) · [Input length and intrinsic sizing](#g35) · [Input validation](#g76) · [Inspector relevance](#g58)

**K** · [Keyboard priority](#g64)

**L** · [Localization](#g54)

**M** · [Minimum and preferred size](#g53) · [Modes](#g14)

**N** · [Navigation depth and return](#g20)

**O** · [Object selection](#g57) · [Overflow policy](#g52)

**P** · [Pending work and repeated presses](#g69) · [Persistence](#g79) · [Placekeeping](#g56) · [Popup anchoring](#g62) · [Prerequisites](#g17) · [Progressive disclosure](#g15) · [Provenance](#g73) · [Proximity and grouping](#g25)

**Q** · [Quantity, stock and commitments](#g86)

**R** · [Recognition versus recall](#g05) · [Recovery](#g80) · [Reference frames and live devices](#g87) · [Reproducibility and usability](#g90) · [Reset scope](#g68) · [Restraint and character](#g30) · [Result ranking](#g06) · [Row layout](#g32)

**S** · [Scope](#g66) · [Semantic and visual verification](#g89) · [Semantic zoom](#g60) · [Side effects](#g67) · [Space allocation](#g22) · [Spatial stability](#g51) · [Stale output](#g75) · [State model](#g72) · [Structured input and lossless paste](#g39) · [Surface hierarchy and occlusion](#g45) · [Synchronization, publication and exchange](#g84)

**T** · [Task entry versus object placement](#g07) · [Text enlargement](#g55) · [Token aliasing](#g42) · [Typography and truncation](#g29)

**U** · [Undo and checkpoints](#g78) · [Units and input grammar](#g36) · [Usable work area](#g59)

**V** · [Visibility and audience](#g82) · [Visible labels and accessible names](#g34) · [Visual hierarchy](#g21) · [Visual noise](#g23) · [Vocabulary mismatch](#g03)

[Return to symptoms](#start) · [Review a component](31-Index.md) · [Read the plan](../README.md)
