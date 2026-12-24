# Lince by component

[Design system](Design-System.md) · [Critical glossary](Review.md#start) · [Work order](../README.md) · [Fiote field guide](30-Direction.md) · [Priorities](Review.md#priorities) · [Measurements](Review.md#measure) · [Recovery tests](Review.md#recovery) · [Evidence](Review.md#evidence)

Use Find with the exact name, or choose a family below. Each row gives one specific problem or design risk, a change to try and the term that explains it. Follow the term for its definition, evidence and a way to test the change.

**Use the index in two passes.** First follow a [shared control](#c36) through its callers. Check the [regression record](Review.md#small-fixes) and current implementation before treating an old screenshot as an open defect. Record the common rule, the affected components, any exceptions and the smallest failing test in the [design system guide](Design-System.md#adoption).

Later, bring the remaining questions about grouping, order and emphasis into a [composition session](../Design.md#in-lince). Use the [Organ pilot](../Design.md#pilot) and [handoff](../Design.md#handoff) to keep the evidence and the decision together.

**What the numbers mean.** The 19 Sands and 117 Castles use their Store shelves, even when the suffix in the name suggests otherwise. Size is the initial root in logical pixels. The next two counts are field and button rows in the first placed root, including scroll content on the installed build. They exclude separate placements. For example, Kanban’s seven lanes have controls of their own even though its board root reads 0 / 0. Built-ins depend on their host and are listed without size counts.

**What the links establish.** A linked name opens a native image. A picture can show a starting state while the critique describes a later interaction. Images under `frames` come from the earlier review. Seven updated Store images are marked “16 Dec”. The other built-in images come from the native capture archive, sometimes showing the host around the control. Rust is an entry point, which can be a registration or routing file. “Check in app” marks the 24 built-ins without a linked picture. Those are source or control-tree review questions. No live session, delivery or device behavior is inferred from them.

**Store** · [Organ, people and configuration](#c01) · [Workspace objects](#c04) · [Basic Sands and composition](#c05) · [Records and live data](#c06) · [Planning and automation](#c07) · [Access, sharing and exchange](#c08) · [Files, tools and Fiote](#c09) · [Media and play](#c10) · [World and simulation](#c11) · [Capture and registration](#c12) · [Place editing](#c13) · [Laboratory and examples](#c14) · [Fabrication](#c15) · [Instruments](#c16) · [Models](#c17) · [Molecules and specimens](#c18) · [Experiments](#c19) · [Material studies](#c20) · [Motion and flow](#c21) · [Mechanisms](#c22) · [Circuits and behaviors](#c23)

**Built in** · [Workspace](#c32) · [Edit](#c33) · [Selection](#c34) · [Communication](#c35) · [Shared controls](#c36) · [Park](#c37)

<a id="c01"></a>

## Organ, people and configuration

[Chapter 01 · Organ](01-Organ.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Configuration](frames/configuration.png) · Sand · [Rust](../../../../crates/interface/src/spaces/components.rs) | 520 × 540 · 2 / 11 | The Contacts page is a plausible dead end for adding a person. Link an empty contact list to the actual pairing route. Return users to that list with the new entry selected after pairing. | [20 Navigation depth and return](Review.md#g20) |
| [Organ](frames/organ.png) · Sand · [Rust](../../../../crates/interface/src/store.rs) | 520 × 540 · 4 / 9 | The library manages packages, permissions to reuse and local components under the same short name as the people context. Lead with the object being managed. Check that finding a shared component never requires trying two unrelated Organ windows. | [04 Ambiguous names](Review.md#g04) |
| [Organ Castle](frames/organ-castle.png) · Castle · [Rust](../../../../crates/interface/src/sync.rs) | 520 × 540 · 5 / 26 | Eight places, Reconnect and credits wrap as peers. Keep the corrected single captions. Scan can still fall below the visible area. Keep current destination, code and entry method visible. Use the [pilot](../Design.md#pilot) to check the 363/364 boundary and retain the draft on return. | [11 Destinations and commands](Review.md#g11) |

<a id="c04"></a>

## Workspace objects

[Chapter 04 · Workspace](04-Workspace.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Operation](frames/operation.png) · Sand · [Rust](../../../../crates/interface/src/store.rs) | 520 × 40 · 1 / 0 | The blank strip depends on a remembered grammar. Show an example when empty and the proposed quantity change on name completion. Verify that opening the Record is a separate deliberate action. | [67 Side effects](Review.md#g67) |
| [Overview](frames/overview.png) · Sand · [Rust](../../../../crates/interface/src/sands.rs) | 248 × 184 · 0 / 1 | A full tile labelled Overview promises spatial information and supplies a single word. Show a recognizable miniature with the current viewport or make the launcher smaller. Keep the arrow, Enter and Escape instructions in the opened view. | [60 Semantic zoom](Review.md#g60) |

<a id="c05"></a>

## Basic Sands and composition

[Chapter 05 · Sands](05-Sands.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Composition](frames/composition.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 1000 × 900 · 0 / 0 | A 1,000 × 900 composition begins with an instruction to look elsewhere for parts. Give the empty group a way to add the first part in place. Show whether the group fits its contents or the contents fill it. | [53 Minimum and preferred size](Review.md#g53) |
| [Custom Castles](frames/custom-castles.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 520 × 540 · 1 / 3 | Keep the [original lost selection](Review.md#proof) as a regression example. [Save from the selection](Review.md#save) with the library absent, pinned or unpinned. Show extra members before writing. Verify both the data references and [interaction targets](Review.md#isolation) on Add. | [66 Scope](Review.md#g66) |
| [Editable text](frames/editable-text.png) · Sand · [Rust](../../../../crates/interface/src/sands.rs) | 248 × 184 · 1 / 0 | A broad purple edge, tight inset and grid compete with the caret. [Two notes can overlap](Review.md#proof) and pass both text checks. Show the line at rest and its editable bounds on selection. Keep wrap and text width reachable without moving past lighting controls. | [58 Inspector relevance](Review.md#g58) |
| [Image Sand](frames/image-sand.png) · Sand · [Rust](../../../../crates/interface/src/sands.rs) | 520 × 420 · 0 / 1 | Choose an image is a good first action, preceded by formats and storage semantics. Put that action on the future image surface. Explain that the image is display-only before a user expects a new Record. | [21 Visual hierarchy](Review.md#g21) |
| [Link Sand](frames/link-sand.png) · Sand · [Rust](../../../../crates/interface/src/sands.rs) | 460 × 150 · 1 / 1 | An uncaptioned empty line gets its meaning from Open in browser. Label the address, show the resolved destination and explain an invalid address locally. Verify keyboard access without accidentally launching while editing. | [34 Visible labels and accessible names](Review.md#g34) |
| [Plain text](frames/plain-text.png) · Sand · [Rust](../../../../crates/interface/src/sands.rs) | 248 × 184 · 0 / 0 | The sample words read as content while the invisible selection continues far below them. Give newly placed text a clear editing route and reveal its bounds in Edit. Check the saved content after leaving the sample untouched. | [57 Object selection](Review.md#g57) |
| [Square](frames/square.png) · Sand · [Rust](../../../../crates/interface/src/sands.rs) | 248 × 184 · 0 / 0 | A blank Square is hard to see in Dark. Keep decoration quiet. For an active Square show its name, focus and effect. A [named toggle crosses an Area](Review.md#local). [Pick a local target](Review.md#isolation) and preview deliberate broadcasts. | [18 Affordance and signifier](Review.md#g18) |

<a id="c06"></a>

## Records and live data

[Chapter 06 · Records](06-Records.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Assertion Castle](frames/assertion-castle.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 900 × 680 · 0 / 3 | A numbered assertion row and renumbering instructions require understanding the implementation before moving a statement. Show the selected assertion and resulting order. Offer an equivalent keyboard move and check persisted order after reopen. | [38 Direct manipulation and exact entry](Review.md#g38) |
| [Dropdown Sand](frames/dropdown-sand.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 660 × 640 · 2 / 5 | A placed Dropdown can begin as nearly the same schema administration screen as Extension Editor. Show the actual choice preview with an explicit configure route. Distinguish saving the available options from changing this Record's answer. | [04 Ambiguous names](Review.md#g04) |
| [Extension Editor](frames/extension-editor.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 660 × 640 · 2 / 5 | A Record reference, schema search and creation share a start. Ask whether the person is editing an existing Record's data or defining a reusable schema. Identify what each save changes after switching modes. | [07 Task entry versus object placement](Review.md#g07) |
| [Ontology](frames/ontology.png) · Sand · [Rust](../../../../crates/interface/src/store.rs) | 520 × 540 · 2 / 23 | The selected Vocabulary state is unusually clear. Looking up a meaning then competes with administration. Keep the chosen concept and its source visible when inspecting aliases or deciding between same-name terms. | [12 Current location](Review.md#g12) |
| [Protein Castle](frames/protein-castle.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 720 × 680 · 3 / 24 | A useful query/result split is weakened by several similar icons, low-contrast selection and scroll after a second condition. Keep condition and group creation distinct. Run a query and inspect one actual match before choosing how to display it. | [43 Contrast pair](Review.md#g43) |
| [Record Castle](frames/record-castle.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 560 × 680 · 8 / 7 | Protect the [Title boundary fix](Review.md#small-fixes) when Matches appears. Separate opening a match from creating a new Record. Keep estimate errors adjacent to the text the user needs to correct. | [61 Hit testing](Review.md#g61) |
| [Relation Castle](frames/relation-castle.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 1200 × 1200 · 0 / 4 | A large saturated plane dominates a single Local Lince node. Let relation direction, actual node identity and selection set the contrast. Verify that a second node and its connecting edge are immediately distinguishable. | [24 Figure and ground](Review.md#g24) |

<a id="c07"></a>

## Planning and automation

[Chapter 07 · Planning](07-Planning.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Calendar](frames/calendar.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 840 × 680 · 0 / 43 | Two adjacent X marks can dismiss the calendar or clear the period. Give the selected range its own clear action. Check that removing an end date retains the start and leaves the calendar accessible. | [19 Icon specificity](Review.md#g19) |
| [Demeter Castle](frames/demeter-castle.png) · Castle · [Rust](../../../../crates/interface/src/demeter.rs) | 720 × 820 · 14 / 19 | The progression from requirements through food prices to acquisition is understandable. Dates, currency, reference measurements and targets all ask for attention at once. Summarize defaults and show the effect of one changed requirement on results. | [15 Progressive disclosure](Review.md#g15) |
| [Frequency Castle](frames/frequency-castle.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 940 × 700 · 1 / 1 | The plus sign carries the burden of explaining recurrence. Offer a named starting action and show the next few occurrences in local time. Check a schedule across a change of date or time zone. | [16 Empty states](Review.md#g16) |
| [Kanban](frames/kanban.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 4760 × 720 · 0 / 0 | At 1,400 × 800 the board starts around WIP and Review. At 0.28 zoom all headings fit at the expense of control legibility. Indicate earlier and later lanes and a fitted overview. Keep actual cards and moves legible in the working lane. | [60 Semantic zoom](Review.md#g60) |
| [Karma Castle](frames/karma-castle.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 980 × 620 · 1 / 9 | A running service and an empty table do not explain which rules can act. Lead with one readable condition, current reading, threshold and proposed consequence. Show what would happen before enabling and where to pause it. | [85 Automation and causality](Review.md#g85) |
| [Time Castle](frames/time-castle.png) · Sand · [Rust](../../../../crates/interface/src/store.rs) | 420 × 420 · 0 / 1 | The dial communicates current time with one colored mark. Opening controls replaces that hierarchy with competing mode, source, style and pointer controls. Keep the reading visible while changing an alarm or schedule source. | [30 Restraint and character](Review.md#g30) |
| [Todo](frames/todo.png) · Sand · [Rust](../../../../crates/interface/src/store.rs) | 520 × 540 · 2 / 7 | A new queue leads with a Protein reference and existing-task actions. Start at the writing position. Keep immediate completion and working Undo. Name the task and restored quantity in the response, including in Portuguese. | [71 Feedback](Review.md#g71) |

<a id="c08"></a>

## Access, sharing and exchange

[Chapter 08 · Access](08-Access.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Access Control](frames/access-control.png) · Sand · [Rust](../../../../crates/interface/src/sync.rs) | 520 × 540 · 4 / 5 | Users and Roles share emphasis with Refresh. A zero count, empty instruction and new-user form repeat the same situation. Start with the selected kind and an explicit creation action. Check that inspecting an empty list never looks like enrollment. | [17 Prerequisites](Review.md#g17) |
| [Location](frames/location.png) · Castle · [Rust](../../../../crates/interface/src/sync.rs) | 780 × 660 · 3 / 3 | Three broad references ask for Record, acting Person and a private location before showing a place. Resolve their names, display the location at the intended precision and preview which details a recipient would be allowed to see. | [82 Visibility and audience](Review.md#g82) |
| [Sync Castle](frames/sync-castle.png) · Castle · [Rust](../../../../crates/interface/src/sync.rs) | 520 × 540 · 22 / 61 | Folder sync and Sources occupy the first view. File exchange, workspace publication, plugins and activity require a long search below it. Keep active source, direction, last result and a direct route to unresolved activity together. | [84 Synchronization, publication and exchange](Review.md#g84) |
| [Transfer Castle](frames/transfer-castle.png) · Castle · [Rust](../../../../crates/interface/src/sync.rs) | 1140 × 820 · 1 / 14 | Empty counts dominate while the missing signer appears only after attempting creation. Show acting Person, missing prerequisite and next obligation together. Keep proposal, agreement and confirmed movement distinguishable on a populated case. | [17 Prerequisites](Review.md#g17) |
| [Trust](frames/trust.png) · Sand · [Rust](../../../../crates/interface/src/store.rs) | 520 × 540 · 38 / 70 | Reading retained evidence, clearing a result and disclosing information share a long column. Put subject, acting Person and recipient at each consequential action. Give the 1–6 hop limit proportionate width and keep room for the evidence itself. | [83 Identity, trust and authority](Review.md#g83) |
| [Visibility](frames/visibility.png) · Sand · [Rust](../../../../crates/interface/src/spaces/components.rs) | 520 × 540 · 0 / 12 | The general inclusion rule is clear. Its consequence for one reader is laborious to calculate. Let the author choose a Record and Person and see the deciding rule before saving an exception. | [82 Visibility and audience](Review.md#g82) |

<a id="c09"></a>

## Files, tools and Fiote

[Chapter 09 · Tools](09-Tools.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Command Castle](frames/command-castle.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 620 × 640 · 0 / 0 | Finding an existing command and authoring a script share an editor. Tell the user which existing match Enter opens, what Create saves and how execution is invoked. Test with a duplicate title and an unsaved script. | [64 Keyboard priority](Review.md#g64) |
| [Document Viewer Castle](frames/document-viewer-castle.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 760 × 880 · 2 / 9 | A bright empty page overwhelms a quiet path and Open action. Give the opening action the future document's position. Preserve the compact page number and show page versus chapter controls only when meaningful. | [21 Visual hierarchy](Review.md#g21) |
| [File Explorer Castle](frames/file-explorer-castle.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 560 × 700 · 1 / 11 | Choose, Open folder, Files, Back and Up appear before there is a selected root. Establish a location first. Then distinguish navigating into a folder, choosing it for a caller and opening a file. | [04 Ambiguous names](Review.md#g04) |
| [Fiote Castle](frames/fiote-castle.png) · Castle · [Rust](../../../../crates/interface/src/fiote.rs) | 880 × 660 · 0 / 0 | The capture predates the thread redesign. In the [later session](../Design.md#acceptance), preserve a hand edit, save the sketch and test both copies. Keep device and account checks in [Fiote](../Fiote.md). | [88 Delegation and human control](Review.md#g88) |
| [IDE Castle](frames/ide-castle.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 1120 × 800 · 1 / 31 | A 1,120 px initial editor can start clipped at 1,080. It repeats a full explorer and mixes firmware examples with daily editing. Leave filename, unsaved state and editor visible when narrowing. Keep examples deliberately accessible. | [40 Composition and reuse](Review.md#g40) |
| [Instinct](frames/instinct.png) · Castle · [Rust](../../../../crates/interface/src/store.rs) | 720 × 520 · 1 / 92 | Search, article navigation, practice modes and import compete with the first sentence of help. Open the relevant paragraph from the blocked field and preserve the route back. Check whether following a lesson changes practice or live data. | [10 Help in context](Review.md#g10) |
| [Terminal](frames/terminal.png) · Sand · [Rust](../../../../crates/interface/src/terminal.rs) | 820 × 540 · 0 / 7 | The empty black terminal suggests a writable shell while Open shell and Close sit together. Make the session state explicit at the prompt. Confirm where the first pasted line will go before offering Paste. | [70 Capability and availability](Review.md#g70) |

<a id="c10"></a>

## Media and play

[Chapter 10 · Media](10-Media.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Drawing Sand](frames/drawing-sand.png) · Castle · [Rust](../../../../crates/interface/src/spaces/components.rs) | 680 × 610 · 0 / 19 | The drawing area invites a stroke. Color names rendered in the same ink and text-only line weights waste the chance to show the selected brush. Show stroke samples with names and an independent selection mark. | [18 Affordance and signifier](Review.md#g18) |
| [Freedoom](frames/freedoom.png) · Sand · [Rust](../../../../crates/interface/src/spaces/components.rs) | 520 × 540 · 0 / 4 | The idle game surface gives Start, Pause, Stop and credits similar prominence. Show the available starting action and how to leave captured input. Check that returning focus to the desktop is predictable after pause. | [14 Modes](Review.md#g14) |
| [Hand Camera](frames/hand-camera.png) · Castle · [Rust](../../../../crates/interface/src/media/hand.rs) | 640 × 470 · 0 / 9 | A vocabulary of gestures precedes seeing the tracked hand. Begin with camera state and a target. Demonstrate the current pointer or pan gesture on that target and make disabling capture reachable without the gesture. | [14 Modes](Review.md#g14) |
| [Kamalie](frames/kamalie.png) · Castle · [Rust](../../../../crates/interface/src/driver/kamalie.rs) | 400 × 430 · 0 / 2 | The goal and player are distinguishable by both shape and color. Replay details compete with the small maze. Keep movement, restart and the immediate outcome visible. Make the exact run identity available for a replay. | [30 Restraint and character](Review.md#g30) |
| [Local media test](frames/local-media-test.png) · Sand · [Rust](../../../../crates/interface/src/media.rs) | 680 × 740 · 0 / 15 | Stop microphone, camera, screen and shared audio all appear before a source runs. Associate each source with its actual state and permission. Test stopping one while another is active and preserving a visible capture indicator. | [70 Capability and availability](Review.md#g70) |
| [Recorder Castle](frames/recorder-castle.png) · Castle · [Rust](../../../../crates/interface/src/media.rs) | 680 × 800 · 2 / 4 | An empty take asks for a name while recording, preview effects and stopping playback look equally relevant. Keep source, elapsed time, live state and Stop beside the take. Defer naming to the first moment it is needed. | [69 Pending work and repeated presses](Review.md#g69) |
| [Video Castle](frames/video-castle.png) · Sand · [Rust](../../../../crates/interface/src/media.rs) | 520 × 540 · 3 / 9 | Playback and a wide zero-second seek field precede the chosen source. Lead with the media or its source chooser. Make time editable on the playback scale and keep connection details with network playback. | [15 Progressive disclosure](Review.md#g15) |

<a id="c11"></a>

## World and simulation

[Chapter 11 · World](11-World.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Find an offline city place](frames/find-an-offline-city-place.png) · Castle · [Rust](../../../../crates/interface/src/city_revisit.rs) | 680 × 600 · 14 / 12 | A simple place query sits among indexing, extent, cache and route settings. Search the available region first. On failure distinguish a missing place from unavailable offline coverage and give a route to extend it. | [07 Task entry versus object placement](Review.md#g07) |
| [Map](frames/map.png) · Castle · [Rust](../../../../crates/interface/src/spaces/components.rs) | 900 × 680 · 0 / 22 | The map silhouette is useful. Three rows of commands mix finding a place, measuring, navigating and using live location. Keep one current tool and its exit by the map. Verify that measuring cannot silently change tracked location. | [14 Modes](Review.md#g14) |
| [Physical Workspace](frames/physical-workspace.png) · Castle · [Rust](../../../../crates/interface/src/canvas_host/physical.rs) | 660 × 680 · 7 / 22 | Empty calibration arrays and Connected can coexist with zero projector windows. List recognized devices, mapped surfaces and any active output separately. Verify the intended surface with a reversible test pattern before calibration. | [87 Reference frames and live devices](Review.md#g87) |
| [Shader Castle](frames/shader-castle.png) · Castle · [Rust](../../../../crates/interface/src/spaces/components.rs) | 920 × 900 · 2 / 3 | The source Organ identifier and Record slug are separated by most of the surface. Group source context, selected Record and material preview. Change the Organ and verify that the previous Record is still valid before applying. | [25 Proximity and grouping](Review.md#g25) |
| [Simulation Castle](frames/simulation-castle.png) · Castle · [Rust](../../../../crates/interface/src/spaces/components.rs) | 1000 × 800 · 24 / 62 | Scenarios, live database input, seed, save destinations and raw source precede a first result. Show the scenario, horizon and hypothetical change first. Align the small Amount and much wider Quantity by meaning and unit. Mark any live data boundary. | [86 Quantity, stock and commitments](Review.md#g86) |
| [Topology](frames/topology.png) · Castle · [Rust](../../../../crates/interface/src/canvas_host/topology.rs) | 720 × 760 · 20 / 17 | Scene history and import controls precede the object. Position, quaternion and lighting strings require a mental reconstruction of the room. Tie the active frame and orientation to the selected object and retain exact numeric entry. | [87 Reference frames and live devices](Review.md#g87) |
| [Travel from globe to room](frames/travel-from-globe-to-room.png) · Castle · [Rust](../../../../crates/interface/src/globe_place.rs) | 750 × 600 · 4 / 6 | Coordinates, time, a room document and projection parameters precede the transition itself. Track one recognizable landmark across globe and room scales. Show which frame currently interprets movement and preserve a return point. | [60 Semantic zoom](Review.md#g60) |

<a id="c12"></a>

## Capture and registration

[Chapter 12 · Captures](12-Captures.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Drape a registered terrain image](frames/drape-a-registered-terrain-image.png) · Castle · [Rust](../../../../crates/interface/src/terrain_drape.rs) | 680 × 600 · 7 / 5 | An affine transform and control points are two ways to position one image. Make the active method explicit and display the footprint. Change methods and check that old points do not silently override the new transform. | [37 Choice versus free text](Review.md#g37) |
| [Measured registration](frames/measured-registration.png) · Castle · [Rust](../../../../crates/interface/src/measured_registration.rs) | 680 × 600 · 5 / 1 | Lowercase and uppercase coordinates plus uncertainty are easy to swap in a delimiter string. Pair the source and destination columns. Show the physical scale, residual and independent check before the rotation matrix. | [73 Provenance](Review.md#g73) |
| [Pick model control points](frames/pick-model-control-points.png) · Castle · [Rust](../../../../crates/interface/src/control_picker.rs) | 760 × 880 · 6 / 4 | Fit and independent check pairs are requested ahead of the model surface. Number the picked locations on the loaded model, distinguish their roles and highlight the matching row from either side. Preserve numeric correction. | [38 Direct manipulation and exact entry](Review.md#g38) |
| [Reconstruct changing geometry](frames/reconstruct-changing-geometry.png) · Castle · [Rust](../../../../crates/interface/src/depth_changes.rs) | 780 × 620 · 2 / 4 | The photographic form resembles an offline reconstruction even when a run can involve live cameras. Identify the source mode, affected devices and active capture first. Test that cancelling releases any acquired session. | [87 Reference frames and live devices](Review.md#g87) |
| [Reconstruct supplied photographs](frames/reconstruct-supplied-photographs.png) · Castle · [Rust](../../../../crates/interface/src/photo_reconstruction.rs) | 780 × 620 · 2 / 4 | A manifest, candidate path and geometry worker hide whether the source pair is right. Show thumbnails with coverage, source count and proposed output. Let a failed match point back to the responsible images. | [73 Provenance](Review.md#g73) |
| [Refresh an observed layer](frames/refresh-an-observed-layer.png) · Castle · [Rust](../../../../crates/interface/src/periodic_observation.rs) | 680 × 720 · 6 / 4 | A schedule expressed as a count of 1,440 gives little sense of freshness. Show the time of the latest successful layer, next refresh and end condition. Check the visible state after a missed update and after Stop. | [85 Automation and causality](Review.md#g85) |
| [Review a regenerated scene](frames/review-a-regenerated-scene.png) · Castle · [Rust](../../../../crates/interface/src/generated_review.rs) | 680 × 600 · 7 / 4 | Previous, regenerated, locally edited and accepted package paths look like peers. Mark three inputs and one destination. Present each conflict against the local change and confirm which files remain intact. | [66 Scope](Review.md#g66) |
| [Review model refresh](frames/review-model-refresh.png) · Castle · [Rust](../../../../crates/interface/src/import_review.rs) | 680 × 600 · 6 / 2 | Comparing element arrays and typing a null repair makes an unmatched placement look like punctuation. Give door, arch and post visible dispositions. Reattempt adoption with the post unresolved and show its exact blocker. | [80 Recovery](Review.md#g80) |
| [Watch for a named event](frames/watch-for-a-named-event.png) · Castle · [Rust](../../../../crates/interface/src/named_feed_event.rs) | 680 × 600 · 8 / 3 | A camera list, zone predicate and timing triple make the author serialize a sentence. Draw the monitored region on the source, name the event and preview the timing. Check what remains armed after leaving the scene. | [85 Automation and causality](Review.md#g85) |

<a id="c13"></a>

## Place editing

[Chapter 13 · Places](13-Places.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Bake protected mesh detail](frames/bake-protected-mesh-detail.png) · Castle · [Rust](../../../../crates/interface/src/mesh_bake.rs) | 680 × 600 · 6 / 4 | Triangle fraction, error limit and protected mount indices are different constraints. Mark protected vertices on the mesh. Vary simplification and check whether the chosen mount and error limit survived. | [38 Direct manipulation and exact entry](Review.md#g38) |
| [Compose a local place](frames/compose-a-local-place.png) · Castle · [Rust](../../../../crates/interface/src/compose_local.rs) | 680 × 600 · 4 / 4 | Blank input can select the bundled yard while a destination and building ID suggest starting from scratch. Name the initial scene and distinguish an example, a new composition and a reviewed revision before saving. | [16 Empty states](Review.md#g16) |
| [Move a place fragment](frames/move-a-place-fragment.png) · Castle · [Rust](../../../../crates/interface/src/place_fragment.rs) | 680 × 600 · 6 / 6 | An origin and a selection box share syntax. A shared instance and an editable copy can look identical when placed. Show original and destination and predict which will follow a subsequent edit to the source. | [66 Scope](Review.md#g66) |
| [Publish a public place copy](frames/publish-a-public-place-copy.png) · Castle · [Rust](../../../../crates/interface/src/visitor_copy.rs) | 680 × 600 · 4 / 2 | Host and visitor paths make publication resemble conversion. Offer a visitor preview with the excluded details and destination named. Check a private annotation and whether subsequent local edits affect the public copy. | [82 Visibility and audience](Review.md#g82) |
| [Replace a place region](frames/replace-a-place-region.png) · Castle · [Rust](../../../../crates/interface/src/region_review.rs) | 680 × 600 · 8 / 4 | Serialized product lists give unchanged geometry as much weight as new seams. Mark the boundary, clipped faces and support probes. Cancel a preview and check that its difficult-to-recreate candidate is still editable. | [77 Cancel, discard and clear](Review.md#g77) |
| [Review curated place revisions](frames/review-curated-place-revisions.png) · Castle · [Rust](../../../../crates/interface/src/curated_revision.rs) | 680 × 600 · 6 / 4 | Two manifests bury a small change in an attachment. Lead with the two revision names and changed attachments. Select a difference and locate the affected object in both versions. | [28 Comparison](Review.md#g28) |
| [Walk a composed place](frames/walk-a-composed-place.png) · Castle · [Rust](../../../../crates/interface/src/composed_walk.rs) | 680 × 600 · 4 / 2 | Layers, boxes and coordinates require imagining support under the feet. Show the current foot position, clearance and blocking layer on the route. Check whether a failed step explains what obstructed it. | [87 Reference frames and live devices](Review.md#g87) |

<a id="c14"></a>

## Laboratory and examples

[Chapter 14 · Laboratory](14-Laboratory.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Block of clay](frames/block-of-clay.png) · Castle · [Rust](../../../../crates/interface/src/driver/clay.rs) | 560 × 820 · 0 / 6 | The cursor on the clay already teaches brush size. A second mesh and dense report compete with the first stroke. Show the affected patch and expose comparative geometry when a check is requested. | [38 Direct manipulation and exact entry](Review.md#g38) |
| [Cave overhang](frames/cave-overhang.png) · Castle · [Rust](../../../../crates/interface/src/driver/cave.rs) | 600 × 820 · 0 / 7 | The passage diagram makes clearance visible. A long report mixes motion and geometry revisions with the actual obstruction. Mark the limiting point in the section and link the rejected step to it. | [21 Visual hierarchy](Review.md#g21) |
| [Cell garden](frames/cell-garden.png) · Castle · [Rust](../../../../crates/interface/src/driver/garden.rs) | 600 × 920 · 0 / 13 | The small bright seed is legible. Clear has a much larger consequence than adjacent experiment controls. Show which seed and history will remain. Compare a reversible generation step with replacing the baseline. | [78 Undo and checkpoints](Review.md#g78) |
| [Domains](frames/domains.png) · Castle · [Rust](../../../../crates/interface/src/driver/domains.rs) | 470 × 410 · 0 / 14 | Tall model descriptions drift out of alignment with short domain and port entries. Group each domain with its law and limits across the full row. Test identification after scrolling into a multiline description. | [27 Alignment and rhythm](Review.md#g27) |
| [Laboratory](frames/laboratory.png) · Castle · [Rust](../../../../crates/interface/src/driver/panel.rs) | 640 × 720 · 2 / 158 | Plan a [Design system view](Design-System.md#laboratory) that exercises production controls with sample data. Opening an example should reveal its first useful control. Keep the current example identifiable while comparing states. | [52 Overflow policy](Review.md#g52) |
| [Resting stone](frames/resting-stone.png) · Castle · [Rust](../../../../crates/interface/src/driver/stone.rs) | 560 × 680 · 0 / 4 | Carve and Shave are physical edits. Sending a late proxy tests a different consequence. Isolate the test and show what changed underneath the stone and why it moved or stayed still. | [85 Automation and causality](Review.md#g85) |
| [Workspace measurements](frames/workspace-measurements.png) · Castle · [Rust](../../../../crates/interface/src/driver/workflow_record.rs) | 760 × 820 · 15 / 8 | A profile questionnaire and several run temperatures precede the benchmark result. Associate each result with its workload, scale and cold or warm condition. Keep the comparison and Stop accessible while it runs. | [73 Provenance](Review.md#g73) |

<a id="c15"></a>

## Fabrication

[Chapter 15 · Fabrication](15-Fabrication.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [CAD-bound hatch](frames/cad-bound-hatch.png) · Castle · [Rust](../../../../crates/interface/src/driver/bound_hatch.rs) | 640 × 560 · 2 / 7 | Previewing a width, saving a source, opening the hatch and removing a binding have different lifetimes. Show the bound part and pending dimension. Verify which change Undo affects after a source edit and a motion. | [78 Undo and checkpoints](Review.md#g78) |
| [Dimensioned solid](frames/dimensioned-solid.png) · Castle · [Rust](../../../../crates/interface/src/driver/bracket_editor.rs) | 780 × 820 · 14 / 18 | Six compact named fields show that small, legible numeric editing already exists. Eighteen button rows compete with them. Highlight the relevant edge or bore and separate geometry operations from deliberate failure tests. | [38 Direct manipulation and exact entry](Review.md#g38) |
| [Editable hatch](frames/editable-hatch.png) · Castle · [Rust](../../../../crates/interface/src/driver/object_hatch.rs) | 640 × 1000 · 9 / 15 | Hold duration, frame dimensions and timing parameters all occupy broad rows. Put rail and opening dimensions on the hatch, and period and capture instant on a timeline. Verify the unit of 500 before changing it. | [25 Proximity and grouping](Review.md#g25) |
| [Laminate layup](frames/laminate-layup.png) · Castle · [Rust](../../../../crates/interface/src/driver/laminate.rs) | 640 × 560 · 3 / 1 | Names, materials, thicknesses and angles are packed into a string. Present ordered plies with aligned values and a linked section. Keep bulk paste. Make the old stack count obvious if regeneration is pending. | [39 Structured input and lossless paste](Review.md#g39) |
| [Manufacturing drawing](frames/manufacturing-drawing.png) · Castle · [Rust](../../../../crates/interface/src/driver/shop_drawing.rs) | 640 × 560 · 4 / 7 | A revision, endpoints and unequal deviations compete on the first line. Put the revision with the drawing and the tolerances at both ends of the dimension. Check which endpoint an edited deviation applies to. | [36 Units and input grammar](Review.md#g36) |
| [Sheet-metal pattern](frames/sheet-metal-pattern.png) · Castle · [Rust](../../../../crates/interface/src/driver/sheet_pattern.rs) | 640 × 560 · 4 / 2 | Tangent lengths and bend information require a mental join. Number bends on the folded and flat views. Select a radius, edit it and trace the resulting change to the corresponding section of the pattern. | [38 Direct manipulation and exact entry](Review.md#g38) |
| [Surveyed corridor](frames/surveyed-corridor.png) · Castle · [Rust](../../../../crates/interface/src/driver/corridor.rs) | 640 × 560 · 5 / 3 | Seven values including curvature, grade and width share one line. Omit a middle value and the rest can be misread. Mark start and end on a profile, name the changing rates and locate an invalid entry without retyping the survey. | [39 Structured input and lossless paste](Review.md#g39) |

<a id="c16"></a>

## Instruments

[Chapter 16 · Instruments](16-Instruments.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Coaxial electric field](frames/coaxial-electric-field.png) · Castle · [Rust](../../../../crates/interface/src/driver/coax_field.rs) | 640 × 560 · 5 / 2 | Two bare radii conceal their shared center and order. Draw the section with inner and outer dimensions. Try an outer radius smaller than the inner one and point to the affected pair. | [38 Direct manipulation and exact entry](Review.md#g38) |
| [Decay inventory](frames/decay-inventory.png) · Castle · [Rust](../../../../crates/interface/src/driver/decay_inventory.rs) | 640 × 560 · 3 / 2 | The 8.02 can look like part of the half-life table. Label elapsed days and distinguish reference constants from elapsed time. Compare the starting inventory and result at a chosen time. | [36 Units and input grammar](Review.md#g36) |
| [Electrothermal feedback](frames/electrothermal-feedback.png) · Castle · [Rust](../../../../crates/interface/src/driver/thermistor.rs) | 640 × 560 · 5 / 2 | Keep the [two labelled readings](../../../../crates/interface/cases/design-labels.case) distinct at larger type sizes. Ask someone to change only duration and locate its effect on the new trace. | [34 Visible labels and accessible names](Review.md#g34) |
| [LED characteristic](frames/led-characteristic.png) · Castle · [Rust](../../../../crates/interface/src/driver/led_curve.rs) | 640 × 560 · 2 / 2 | Values 1.8 and 300 alone do not say voltage and temperature. Show terminal voltage and kelvin beside the inputs. Keep the operating point distinguishable from the calculated output on the curve. | [34 Visible labels and accessible names](Review.md#g34) |
| [Oxide growth](frames/oxide-growth.png) · Castle · [Rust](../../../../crates/interface/src/driver/film_growth.rs) | 640 × 560 · 5 / 2 | The process and layer identify what is being worked on. Initial thickness, hours and steps have different jobs beneath them. Group by subject, physical duration and numerical resolution. Change one and inspect the labelled result. | [25 Proximity and grouping](Review.md#g25) |
| [Photon transmission in water](frames/photon-transmission-in-water.png) · Castle · [Rust](../../../../crates/interface/src/driver/water_photons.rs) | 640 × 560 · 4 / 2 | Energy and thickness compete with 65,536 histories and seed 17. Show the physical result with its uncertainty and keep the exact sampling settings retrievable. Reproduce the run without having to rediscover the seed. | [73 Provenance](Review.md#g73) |
| [Power and heat response](frames/power-and-heat-response.png) · Castle · [Rust](../../../../crates/interface/src/driver/heat_response.rs) | 640 × 560 · 3 / 2 | Power step, elapsed duration and number of intervals share the same visual form. Put the step and end time on a common axis. Verify that changing output sampling leaves the requested duration legible. | [28 Comparison](Review.md#g28) |
| [Routed trace resistance](frames/routed-trace-resistance.png) · Castle · [Rust](../../../../crates/interface/src/driver/trace_resistance.rs) | 640 × 560 · 4 / 2 | The first 4 identifies a route while the following numbers are measurements. Name the selected copper route and highlight it. Put thickness in micrometres alongside its value and separate the supply and load. | [36 Units and input grammar](Review.md#g36) |

<a id="c17"></a>

## Models

[Chapter 17 · Models](17-Models.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Orbital dynamics](frames/orbital-dynamics.png) · Castle · [Rust](../../../../crates/interface/src/driver/orbit.rs) | 640 × 560 · 3 / 2 | Eccentricity 0.3, half a period and 32 initial steps per orbit are hard to distinguish. Show the path and traveled fraction and keep integration resolution separately named. Select an endpoint and recover its time. | [38 Direct manipulation and exact entry](Review.md#g38) |
| [Oriented elastic properties](frames/oriented-elastic-properties.png) · Castle · [Rust](../../../../crates/interface/src/driver/crystal_tensor.rs) | 640 × 560 · 4 / 2 | A packed stiffness description obscures the directional effect of rotation. Keep source revision and axes fixed beside the specimen. Rotate once and compare the same measured direction before and after. | [28 Comparison](Review.md#g28) |
| [Periodic crystal cell](frames/periodic-crystal-cell.png) · Castle · [Rust](../../../../crates/interface/src/driver/crystal_cell.rs) | 640 × 560 · 6 / 5 | Fractional position, lattice geometry and repeats all look like triples. Separate them and name the applied site. Reject 1.3 occupancy, then preview. Make the applied 0.5 and outstanding error simultaneously understandable. | [72 State model](Review.md#g72) |
| [Planetary ephemeris](frames/planetary-ephemeris.png) · Castle · [Rust](../../../../crates/interface/src/driver/planet_position.rs) | 640 × 560 · 3 / 2 | TDB, zero and an optional file hide the reference epoch. Present the interpreted instant, time scale and origin together. Keep exact microseconds from J2000 noon available and mark the active source when a file is loaded. | [87 Reference frames and live devices](Review.md#g87) |
| [Steady heat flow](frames/steady-heat-flow.png) · Castle · [Rust](../../../../crates/interface/src/driver/steady_heat.rs) | 640 × 560 · 5 / 1 | Boundary phrases and slab properties hide what is fixed and on which side. Put the left and right conditions on the slab. Keep old power labelled with the previous boundary until a successful solve. | [75 Stale output](Review.md#g75) |
| [Thermal history](frames/thermal-history.png) · Castle · [Rust](../../../../crates/interface/src/driver/heat_history.rs) | 640 × 560 · 4 / 4 | Apply / reset merges an input change with a possible loss of elapsed history. Name the time to which the model will return and separate staging new conditions from restarting. Try a mid-run edit. | [68 Reset scope](Review.md#g68) |
| [Thermal model transition](frames/thermal-model-transition.png) · Castle · [Rust](../../../../crates/interface/src/driver/thermal_fidelity.rs) | 640 × 560 · 1 / 4 | Switching between spatial and lumped representations depends on remembering which one is active. Name both and compare the relevant state before and after transition. Explain what detail the conversion drops. | [28 Comparison](Review.md#g28) |

<a id="c18"></a>

## Molecules and specimens

[Chapter 18 · Molecules](18-Molecules.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Compare a reaction observable](frames/compare-a-reaction-observable.png) · Castle · [Rust](../../../../crates/interface/src/reaction_crossing.rs) | 760 × 760 · 2 / 2 | The two half-widths sit apart from the quantities they qualify. Pair each uncertainty with its value, units and reference. Change one and verify which comparison interval moves. | [25 Proximity and grouping](Review.md#g25) |
| [Inspect electronic structure](frames/inspect-electronic-structure.png) · Castle · [Rust](../../../../crates/interface/src/hydrogen_orbital.rs) | 760 × 760 · 2 / 2 | Nuclei and separation share a document with method, citation and reference units. Distinguish the editable experiment from its reference. On comparison, show whether the reference is still applicable. | [73 Provenance](Review.md#g73) |
| [Macromolecular specimen](frames/macromolecular-specimen.png) · Castle · [Rust](../../../../crates/interface/src/driver/specimen_root.rs) | 640 × 560 · 2 / 31 | A residue note can be started among file and synthetic-test controls. Keep the selected chain, residue and position next to the text. Change residues mid-draft and verify which one would receive the note. | [57 Object selection](Review.md#g57) |
| [Minimize a molecular specimen](frames/minimize-a-molecular-specimen.png) · Castle · [Rust](../../../../crates/interface/src/lj_minimum.rs) | 760 × 760 · 2 / 2 | Two position arrays, tolerance and iteration cap obscure a simple inter-site distance. Show both sites and separation. Keep convergence settings accessible and distinguish termination at the cap from meeting the tolerance. | [39 Structured input and lossless paste](Review.md#g39) |
| [Observe molecular motion](frames/observe-molecular-motion.png) · Castle · [Rust](../../../../crates/interface/src/lj_motion.rs) | 760 × 760 · 2 / 2 | The seed is buried among density, temperature, step and count. Show physical duration, time step and seed with the run. Reopen a comparison and check which controls must be identical to repeat it. | [90 Reproducibility and usability](Review.md#g90) |
| [Protein study](frames/protein-study.png) · Castle · [Rust](../../../../crates/interface/src/driver/study.rs) | 720 × 1040 · 2 / 20 | The Protein query and molecular study share the search word. Lead this one with specimen and cutoff comparison. Keep replicas, observer rights and worker controls tied to their specific effects on the result. | [04 Ambiguous names](Review.md#g04) |
| [Score an imported conformation](frames/score-an-imported-conformation.png) · Castle · [Rust](../../../../crates/interface/src/conformation_score.rs) | 760 × 760 · 2 / 2 | The beginning of a serialized prediction cannot verify that the right chain was imported. Resolve the file, chain, residue range and missing coordinates before scoring. Change the selection and mark the old score accordingly. | [57 Object selection](Review.md#g57) |

<a id="c19"></a>

## Experiments

[Chapter 19 · Experiments](19-Experiments.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Compare multiphase transport](frames/compare-multiphase-transport.png) · Castle · [Rust](../../../../crates/interface/src/phase_exchange.rs) | 760 × 760 · 2 / 2 | Two phases, their amounts and the interface are buried together in nested input. Give each phase a name and quantities. Display the direction and amount crossing the interface and verify totals before and after. | [25 Proximity and grouping](Review.md#g25) |
| [Inspect a chemical time course](frames/inspect-a-chemical-time-course.png) · Castle · [Rust](../../../../crates/interface/src/robertson.rs) | 760 × 760 · 2 / 2 | Comparison times 0.4, 4 and 40 seconds are relegated to prose while tolerances dominate the form. Make those instants column headings. Show the reference and computed amount at each and retain solver details. | [28 Comparison](Review.md#g28) |
| [Inspect chemical equilibrium](frames/inspect-chemical-equilibrium.png) · Castle · [Rust](../../../../crates/interface/src/oxygen_equilibrium.rs) | 760 × 760 · 2 / 2 | An atmospheric range and a pressure input expressed in pascals need an explicit conversion. Keep one visible editing unit and show the equivalent. Verify which input wins when a file and inline example both have content. | [36 Units and input grammar](Review.md#g36) |
| [Observe spruce growth](frames/observe-spruce-growth.png) · Castle · [Rust](../../../../crates/interface/src/spruce_growth.rs) | 760 × 760 · 2 / 2 | Treatment, held-out tree and day are small choices inside JSON and an alternative path. Show which source will run. For an invalid inline example, point to the expected treatment before reporting a study identifier. | [76 Input validation](Review.md#g76) |

<a id="c20"></a>

## Material studies

[Chapter 20 · Studies](20-Studies.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Cohesive opening](frames/cohesive-opening.png) · Castle · [Rust](../../../../crates/interface/src/driver/cohesive_opening.rs) | 680 × 400 · 3 / 2 | Gap in millimetres and optional prior maximum in metres coexist in the same field. Use one display unit or an explicit conversion. Enter the same physical distance in both positions and verify the interpreted lengths. | [36 Units and input grammar](Review.md#g36) |
| [Corridor settlement](frames/corridor-settlement.png) · Castle · [Rust](../../../../crates/interface/src/driver/soil_settlement.rs) | 680 × 400 · 3 / 2 | Station and thickness are both lengths with different referents. Point to the station on the corridor and the layer in section. Keep their units visible while changing either and checking settlement at the selected point. | [87 Reference frames and live devices](Review.md#g87) |
| [Coupled thermoelastic bar](frames/coupled-thermoelastic-bar.png) · Castle · [Rust](../../../../crates/interface/src/driver/thermoelastic_step.rs) | 680 × 400 · 3 / 2 | Final stress shares a caption with tolerance, iteration bound and a deliberate interruption. Separate the loading target from numerical controls. Show whether a run stopped deliberately or failed to converge. | [15 Progressive disclosure](Review.md#g15) |
| [Press and release a coupon](frames/press-and-release-a-coupon.png) · Castle · [Rust](../../../../crates/interface/src/driver/coupon_press.rs) | 680 × 400 · 3 / 2 | Three sample dimensions run straight into shortening and hold time. Distinguish the coupon geometry from the test sequence. Put the proposed change on the specimen and show whether the run is pressing, holding or releasing. | [25 Proximity and grouping](Review.md#g25) |
| [Relaxation cycle](frames/relaxation-cycle.png) · Castle · [Rust](../../../../crates/interface/src/driver/relaxation_cycle.rs) | 680 × 400 · 3 / 2 | Two ordinary parameters share a prompt with optional restart JSON. Introduce restart from a saved cycle and identify the state it restores. Begin a fresh cycle without requiring the reader to parse the recovery format. | [15 Progressive disclosure](Review.md#g15) |
| [Thermal bar expansion](frames/thermal-bar-expansion.png) · Castle · [Rust](../../../../crates/interface/src/driver/thermal_expansion.rs) | 680 × 400 · 3 / 2 | Two 300s and two 1s in a positional sequence force recall of which quantity each controls. Label reference and operating temperatures independently. Ask someone to change only the reference without reading a schema. | [34 Visible labels and accessible names](Review.md#g34) |

<a id="c21"></a>

## Motion and flow

[Chapter 21 · Motion](21-Motion.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Acoustic duct response](frames/acoustic-duct-response.png) · Castle · [Rust](../../../../crates/interface/src/driver/acoustic_duct.rs) | 680 × 400 · 3 / 2 | Receiver position and phase both look like small fractions. Locate the receiver along the duct and phase on the waveform. Keep the tolerance verdict visible when the numerical report exceeds the available height. | [28 Comparison](Review.md#g28) |
| [Attached strand vibration](frames/attached-strand-vibration.png) · Castle · [Rust](../../../../crates/interface/src/driver/strand_vibration.rs) | 680 × 400 · 3 / 2 | The same 0.1 denotes length and tension while the smallest value controls amplitude. Keep units by each number. Mark the resting line and state the display magnification so drawn motion can be interpreted. | [36 Units and input grammar](Review.md#g36) |
| [Forward hinge motion](frames/forward-hinge-motion.png) · Castle · [Rust](../../../../crates/interface/src/driver/forward_hinge.rs) | 680 × 400 · 3 / 2 | Inertia, stiffness, angle and phase flatten into one string. Show the angle and orientation on the hinge. Keep mechanical properties available while scrubbing a time at which the motion changes direction. | [38 Direct manipulation and exact entry](Review.md#g38) |
| [Isometric cable force](frames/isometric-cable-force.png) · Castle · [Rust](../../../../crates/interface/src/driver/isometric_force.rs) | 680 × 400 · 3 / 5 | Observation and revocation controls can precede a shareable result. Explain that a run is required, then name the particular result and intended reader. Verify what an observer can see after revocation in a test context. | [17 Prerequisites](Review.md#g17) |
| [Laminar channel flow](frames/laminar-channel-flow.png) · Castle · [Rust](../../../../crates/interface/src/driver/laminar_channel.rs) | 680 × 400 · 3 / 2 | Subdivisions has a precise 4–128 range but entering 3 yields several possible causes. Mark that field directly and keep the last valid resolution visible. Show the channel gap on a section and restore with 16. | [76 Input validation](Review.md#g76) |
| [Synthetic tissue relaxation](frames/synthetic-tissue-relaxation.png) · Castle · [Rust](../../../../crates/interface/src/driver/tissue_relaxation.rs) | 680 × 400 · 3 / 2 | The synthetic nature of the study can be lost if only the output travels elsewhere. Keep the model designation, traction, length, time and uncertainty with the result. Inspect a copied result without the original title. | [73 Provenance](Review.md#g73) |

<a id="c22"></a>

## Mechanisms

[Chapter 22 · Mechanisms](22-Mechanisms.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Annotated arm reference](frames/annotated-arm-reference.png) · Castle · [Rust](../../../../crates/interface/src/driver/anatomy_reference/local.rs) | 740 × 780 · 5 / 17 | A source path and attribution precede the target of a private observation. Start at the bundled or chosen arm. Show the selected structure beside the note and check whether switching structures preserves the draft and attribution. | [57 Object selection](Review.md#g57) |
| [Articulated pose](evidence/dec16/articulated-pose.png) · Castle · 16 Dec · [Rust](../../../../crates/interface/src/driver/articulated.rs) | 760 × 640 · 15 / 23 | Preset supported and unreachable cases hide the intent to reach a point. Connect the chosen tip to its proposed target. Show reach constraints and preserve the last valid pose when the solver refuses. | [38 Direct manipulation and exact entry](Review.md#g38) |
| [Constrained joint](evidence/dec16/constrained-joint.png) · Castle · 16 Dec · [Rust](../../../../crates/interface/src/driver/joint.rs) | 720 × 620 · 20 / 42 | An upper-limit pose can reopen at 90° beside a 45° field. Mark actual and requested angle on the permitted arc. Keep deliberate overconstraint tests and optional scene controllers outside the normal posing sequence. | [79 Persistence](Review.md#g79) |
| [Exact finish](evidence/dec16/exact-finish.png) · Castle · 16 Dec · [Rust](../../../../crates/interface/src/driver/finish.rs) | 760 × 600 · 15 / 20 | A special command for an invalid fillet presents a test case like routine modeling. Select the edge and show legal radius and last valid result. Preserve deliberate failure cases in a named check route. | [76 Input validation](Review.md#g76) |
| [Jointed body](evidence/dec16/jointed-body.png) · Castle · 16 Dec · [Rust](../../../../crates/interface/src/driver/rigid.rs) | 780 × 640 · 14 / 24 | Step explores motion while Keep pose can alter the assembly. Place playback and time together, and make the saved destination explicit. Verify which pose survives reopening and how to restore the prior one. | [74 Acknowledgement](Review.md#g74) |
| [Movement clip](frames/movement-clip.png) · Castle · [Rust](../../../../crates/interface/src/driver/motion.rs) | 700 × 1000 · 0 / 12 | Occurrences and the sampled curve provide strong evidence, while short play increments and retargeting refer to different time and distance scales. Link both clocks with one cursor. Identify which occurrence and target will be changed. | [87 Reference frames and live devices](Review.md#g87) |
| [Rigged arm](frames/rigged-arm.png) · Castle · [Rust](../../../../crates/interface/src/driver/rig.rs) | 640 × 1000 · 0 / 18 | An edited topology can leave a plausible older deformation visible. Show which bind and mesh revision produced the picture. Mark the stale relationship and offer a repair without discarding weights silently. | [75 Stale output](Review.md#g75) |
| [Structure](evidence/dec16/structure.png) · Castle · 16 Dec · [Rust](../../../../crates/interface/src/driver/structure.rs) | 820 × 640 · 15 / 18 | A door offset is relative to the wall center. Show the origin across plan, section and elevation. Preserve the invalid 99 m diagnosis through reopen and distinguish the current opening from its next requested position. | [87 Reference frames and live devices](Review.md#g87) |

<a id="c23"></a>

## Circuits and behaviors

[Chapter 23 · Circuits](23-Circuits.lingua)

| Surface and evidence | Size · fields / buttons | What needs attention and how to check it | Glossary |
|---|---|---|---|
| [Compare lamp behaviors](frames/compare-lamp-behaviors.png) · Castle · [Rust](../../../../crates/interface/src/driver/compare_behaviors.rs) | 760 × 600 · 4 / 8 | Protect the [750 to 1200 ms correction](../../../../crates/interface/cases/design-lamps.case) through [reopen](../../../../crates/interface/cases/design-lamps-reopen.case). Can someone distinguish draft, preview and accepted values on each side? | [72 State model](Review.md#g72) |
| [Lamp action binding](evidence/dec16/lamp-action-binding.png) · Castle · 16 Dec · [Rust](../../../../crates/interface/src/driver/action_binding.rs) | 700 × 500 · 9 / 11 | Mapping a key and maximum flux, invoking a normalized level, delegating to Fiote and running a controller are different powers. Separate configuration, a one-time action and ongoing control. Test cancellation with an existing mapping. | [88 Delegation and human control](Review.md#g88) |
| [Lamp housing](frames/lamp-housing.png) · Castle · [Rust](../../../../crates/interface/src/driver/sensor_lamp/housing.rs) | 510 × 420 · 2 / 7 | Constant flux and a placement ID describe two different drivers of the lens. Allow choosing the sensor on the canvas and show the link. On loss of the source, distinguish the last reading from an active constant. | [57 Object selection](Review.md#g57) |
| [Motor and rigid load](frames/motor-and-rigid-load.png) · Castle · [Rust](../../../../crates/interface/src/driver/motor_bench.rs) | 580 × 425 · 1 / 6 | Several time increments and resets divide a single timeline. Mark the active clock, current opposing torque and which state a reset affects. Check single-step versus running and retaining the configured load. | [14 Modes](Review.md#g14) |
| [Reusable electrical subcircuit](frames/reusable-electrical-subcircuit.png) · Castle · [Rust](../../../../crates/interface/src/driver/filter_bench.rs) | 610 × 490 · 5 / 2 | Resistance, capacitance, temperature, light and duty mix shared and local inputs before running two placements. Show what both inherit and what differs. Trace a shared change to both results and a local change to one. | [28 Comparison](Review.md#g28) |
| [Sensor and lamp](evidence/dec16/sensor-and-lamp.png) · Castle · 16 Dec · [Rust](../../../../crates/interface/src/driver/sensor_lamp.rs) | 720 × 480 · 4 / 10 | Connect or disconnect does not predict the next action. A disconnect message replaces the useful lens reading. Preserve a timestamped last measurement, mark live state and identify whether the controller or the user drives the input. | [71 Feedback](Review.md#g71) |
| [Simulated firmware devices](frames/simulated-firmware-devices.png) · Castle · [Rust](../../../../crates/interface/src/driver/firmware_mcu.rs) | 830 × 640 · 3 / 11 | Reset and power-cycle have different RAM consequences hidden in prose. State what memory each retains at the button. Compare a known memory value before and after each operation on a prepared device. | [68 Reset scope](Review.md#g68) |

<a id="c32"></a>

## Workspace · built in

| Surface and evidence | What needs attention and how to check it | Glossary |
|---|---|---|
| Command refused · Check in app · [Rust](../../../../crates/workspace/src/refused.rs) | A refusal can disappear automatically near the bottom of the screen. Test whether the person can locate the failed command and recover its reason after the message times out. Keep a correctable fault on its target. | [80 Recovery](Review.md#g80) |
| Compact group tabs · Check in app · [Rust](../../../../crates/workspace/src/tabs.rs) | The strip deliberately retains the active member and sends others to More tabs. Stress long translated names and rapid resizing. Preserve selected identity and keyboard access when a tab crosses that boundary. | [52 Overflow policy](Review.md#g52) |
| [Delete canvas items](directions/native/captures/delete-0.webp) · [Rust](../../../../crates/workspace/src/confirm.rs) | The confirmation correctly says Records are kept. Preserve that sentence and the safe Cancel focus. Clarify which local contents disappear and whether selected program windows will close. Verify that Undo restores the promised scope. | [81 Data and presentation](Review.md#g81) |
| [Operation palette](frames/known-palette.png) · [Rust](../../../../crates/workspace/src/palette.rs) | The palette reveals a useful index after a slash. Contact and organ fail the intuitive route in the reviewed case. Let names find actions, retain explicit syntax and show the consequence of Enter before executing. | [08 Command search](Review.md#g08) |
| [Relation view](frames/shared-space.png) · [Rust](../../../../crates/interface/src/records.rs) | A relation view and the panel configuring its live source can compete for the same space. Identify active query, result and view settings. Exercise the intermittent overlap with a second populated Area before changing layering globally. | [81 Data and presentation](Review.md#g81) |
| [Show controls](frames/workspace.png) · [Rust](../../../../crates/workspace/src/toolbar.rs) | The 22 px corner can read as a resize affordance. Give an empty workspace a temporary named entry point. Check reach by pointer and keyboard after the cue recedes and when the corner is hard to distinguish from the canvas. | [01 Discoverability](Review.md#g01) |
| [Tooltip](frames/toolbar.png) · [Rust](../../../../crates/workspace/src/tooltip.rs) | A tooltip can decode the brush after discovery but cannot explain the unopened strip. Check equivalent help on focus and an alternative on touch. Keep the hint clear of the control it describes. | [10 Help in context](Review.md#g10) |
| Tutorial · Check in app · [Rust](../../../../crates/workspace/src/tutorial.rs) | Can the lesson card cover the highlighted target, especially with Edit at top left? Check the required step at narrow width. Preserve practice progress and a clear way to leave without confusing the practice workspace with a personal one. | [59 Usable work area](Review.md#g59) |
| [Workspace controls](frames/toolbar.png) · [Rust](../../../../crates/workspace/src/toolbar.rs) | A brush, focus, tiling, dimension and floor controls share a narrow strip. Keep active modes distinct from one-time commands. Find Edit without hover and predict whether a click changes the camera or the item. | [19 Icon specificity](Review.md#g19) |
| [Workspace overview](frames/overview-open.png) · [Rust](../../../../crates/workspace/src/overview.rs) | Keyboard instructions are compact and useful. Tiny repeated item shapes make similar workspaces difficult to distinguish. Retain recognizable content landmarks and current viewport, then compare focus after selecting and cancelling. | [60 Semantic zoom](Review.md#g60) |
| Workspace switcher · Check in app · [Rust](../../../../crates/workspace/src/switcher.rs) | The most-recently-used order can reorder the familiar workspace list. Test two similar names, modifier release and cancellation. Distinguish the prospective target from the currently shown workspace until the switch is committed. | [56 Placekeeping](Review.md#g56) |

<a id="c33"></a>

## Edit · built in

| Surface and evidence | What needs attention and how to check it | Glossary |
|---|---|---|
| [Areas of influence](directions/native/captures/edit-7.webp) · [Rust](../../../../crates/workspace/src/edit.rs) | Show the affected objects and a way out of drawing. Isolation currently [allows the named toggle through](Review.md#local). Show which effects can cross the outline. [Test a click from each side](Review.md#isolation). | [16 Empty states](Review.md#g16) |
| [Customization](directions/native/captures/edit-2.webp) · [Rust](../../../../crates/workspace/src/edit.rs) | Workspace, canvas and interface groups many scopes under one route. Show the owner of each effective color. Before Reset, preview precisely which personal, type and canvas overrides would disappear. | [46 Inheritance and overrides](Review.md#g46) |
| [Edit panel](frames/editing.png) · [Rust](../../../../crates/workspace/src/edit.rs) | The default General page exposes engine settings early. Preserve the required left edge, usable height and reachable lower controls. Put creation and the selected subject within reach and measure visible work beside the panel. | [59 Usable work area](Review.md#g59) |
| [Information](directions/native/captures/edit-4.webp) · [Rust](../../../../crates/workspace/src/edit.rs) | Laboratory, activity, update and sync diagnostics compete even when there is no incident. Lead with any outstanding problem and its source. Give normal operation a short state and preserve a route to the complete history. | [21 Visual hierarchy](Review.md#g21) |
| [Licenses and credits](directions/native/captures/edit-8.webp) · [Rust](../../../../crates/workspace/src/edit.rs) | The long dependency list is valuable when looking for a specific attribution. Preserve direct access by tool and name. Check that reaching an entry and returning leaves the user's prior editing context intact. | [08 Command search](Review.md#g08) |
| [Park](directions/native/captures/edit-6.webp) · [Rust](../../../../crates/workspace/src/edit.rs) | Park's session and sharing page points elsewhere for desktop configuration. Name the boundary in both routes. Verify a user can locate the running capture, its destination and Stop before navigating away. | [04 Ambiguous names](Review.md#g04) |
| [Park desktop](directions/native/captures/desktop-7.webp) · [Rust](../../../../crates/desktop-settings/src/lib.rs) | Desktop preferences are under Customization while session controls are under Park. Show the current section and a route to the related live setting. Verify Back restores the section and unsaved values. | [20 Navigation depth and return](Review.md#g20) |
| [Sand store](frames/shop.png) · [Rust](../../../../crates/workspace/src/edit.rs) | Tiny previews, dimensions and clipped names leave little space for the distinguishing noun. Test note, timer, contact, pair and Protein against actual results. Separate a task shortcut, exact name, alias and incidental substring. | [06 Result ranking](Review.md#g06) |
| [Shortcuts](directions/native/captures/edit-5.webp) · [Rust](../../../../crates/workspace/src/edit.rs) | A binding can be drafted, saved or currently active in a particular scope. Show these differences beside the command and identify any conflict. Test a shortcut from an editor and the workspace before and after reload. | [64 Keyboard priority](Review.md#g64) |
| [Workspaces](directions/native/captures/edit-3.webp) · [Rust](../../../../crates/workspace/src/edit.rs) | Workspace creation, per-workspace removal and trash retention occupy one page. Identify the active space and where its contents go before removal. Check whether similarly named workspaces can be distinguished and restored. | [66 Scope](Review.md#g66) |

<a id="c34"></a>

## Selection · built in

| Surface and evidence | What needs attention and how to check it | Glossary |
|---|---|---|
| Area of influence · Check in app · [Rust](../../../../crates/workspace/src/areas/page.rs) | The page can follow canvas selection or a chosen list entry. Switch between two overlapping Areas while editing a force. Check the named target, affected Records, reach and retained invalid value before applying. | [65 Command target](Review.md#g65) |
| [Item actions](directions/native/captures/selection-0.webp) · [Rust](../../../../crates/workspace/src/item/bar.rs) | Stack order, appearance, layout, pinning and removal share one action inventory. Name the target and actual pin state. Offer [Save as Custom Castle](Review.md#save) on the selection. Check the subject after focus moves. | [65 Command target](Review.md#g65) |
| [Item controls](directions/native/captures/selection-0.webp) · [Rust](../../../../crates/workspace/src/item/controls.rs) | A note's wrapping is buried beneath general properties. Keep the selected name, relevant properties and affected boundary together. Recheck the conditional Behavior page in the checkout for wrapping and draft retention. | [58 Inspector relevance](Review.md#g58) |
| Layout · Check in app · [Rust](../../../../crates/workspace/src/layout_panel.rs) | Fixed sizing and content-fit rules coexist with unavailable container features. Can a user determine which axis is editable and which corner stays put? Keep a refused size in the field and explain whether a parent controls it. | [53 Minimum and preferred size](Review.md#g53) |
| [Native component](directions/native/captures/selection-1.webp) · [Rust](../../../../crates/workspace/src/component.rs) | On the installed path a writable Part text can fail at Apply and lose the draft. Check that the newer attached path awaits the right receipt, and that detached or refused edits preserve recoverable non-sensitive input. | [70 Capability and availability](Review.md#g70) |
| [Record properties](directions/native/captures/properties-0.webp) · [Rust](../../../../crates/workspace/src/item/properties.rs) | A raw Record UID appears beside selection properties. Resolve to a human name and distinguish attaching a Record, editing its data and changing only the item. Check the outcome for a link that is no longer available. | [81 Data and presentation](Review.md#g81) |

<a id="c35"></a>

## Communication · built in

| Surface and evidence | What needs attention and how to check it | Glossary |
|---|---|---|
| Call · Check in app · [Rust](../../../../crates/boards/src/communication.rs) | Can a participant distinguish joining a thread, joining a call and sharing a screen? Verify the active recipients and capture surface before sharing and keep mute, stop sharing and leave reachable in the live state. | [82 Visibility and audience](Review.md#g82) |
| Notification toasts · Check in app · [Rust](../../../../crates/boards/src/notifications.rs) | Do repeated messages pile up over a working control or hide an earlier failure? Exercise a burst, a repeated notice and a refusal. Make important outcomes recoverable from the panel and avoid stealing focus. | [69 Pending work and repeated presses](Review.md#g69) |
| [Notifications](directions/native/captures/notices-0.webp) · [Rust](../../../../crates/boards/src/notifications.rs) | A corner bell shares space with hidden workspace controls. Check discovery on first arrival and the meaning of its badge after repeated notices. Preserve access to the log when the transient message is gone. | [01 Discoverability](Review.md#g01) |
| [Notifications panel](directions/native/captures/notices-0.webp) · [Rust](../../../../crates/boards/src/notifications.rs) | The empty panel has little context. In a populated case make occurrence count, source and last time distinguishable. Verify that deleting a notice and dismissing a toast have the expected separate effects. | [71 Feedback](Review.md#g71) |

<a id="c36"></a>

## Shared controls · built in

| Surface and evidence | What needs attention and how to check it | Glossary |
|---|---|---|
| Colour picker · Check in app · [Rust](../../../../crates/controls/src/colour.rs) | Can a user tell the chosen alpha value from the composited color on the canvas? Compare swatch, hex, channels and actual selected text. Test a partially entered hex value and cancellation with an inherited color. | [43 Contrast pair](Review.md#g43) |
| [Condition dropdown](frames/filter.png) · [Rust](../../../../crates/controls/src/dropdown.rs) | [First shared fix](Design-System.md#selection) · Text contains may remain selected while Kind holds focus. Show both states on all themes. Confirm actual glyph contrast, second-condition return focus, enlarged option rows and selection by keyboard. | [44 Focus, hover and selection](Review.md#g44) |
| Date picker · Check in app · [Rust](../../../../crates/boards/src/date_picker.rs) | The 360 × 400 month popup can meet a viewport edge and edits either end of a period. Test the source field, chosen endpoint, clear versus dismiss and focus restoration above and below the anchor. | [62 Popup anchoring](Review.md#g62) |
| Popover · Check in app · [Rust](../../../../crates/controls/src/popup.rs) | A popup lives in its own screen layer. Exercise two nested pickers while moving the source and resizing the viewport. Check paint order, pointer ownership, dismissal without click-through and return to the opening control. | [62 Popup anchoring](Review.md#g62) |
| Question · Check in app · [Rust](../../../../crates/controls/src/question.rs) | One button per option and a clear action can expand dramatically for long questions. Test required versus optional, one versus several answers and a backend format refusal. Retain the rest of the answers and locate the failed question. | [76 Input validation](Review.md#g76) |
| Schedule · Check in app · [Rust](../../../../crates/controls/src/schedule.rs) | Can the person distinguish all-day from a precise instant and select the intended occurrence of a repeated local time? Show the zone, offset and interpreted time. Reopen in another zone and compare the stored instant. | [36 Units and input grammar](Review.md#g36) |
| Slider · Check in app · [Rust](../../../../crates/controls/src/slider.rs) | The stepped slider accepts arrows, Page keys, endpoints and wheel input. Test whether scrolling a surrounding panel changes the value accidentally. Keep the exact step, unit, value and keyboard focus legible. | [38 Direct manipulation and exact entry](Review.md#g38) |

<a id="c37"></a>

## Park · built in

| Surface and evidence | What needs attention and how to check it | Glossary |
|---|---|---|
| Application opening rules · Check in app · [Rust](../../../../crates/desktop-settings/src/model.rs) | How many applications will a rule match? Show matched identity, scope, priority and predicted destination before activation. Test a second similar application and find the Record holding the rule. | [66 Scope](Review.md#g66) |
| Desktop gestures · Check in app · [Rust](../../../../crates/desktop-settings/src/model.rs) | Can a gesture be mistaken for moving a world object while desktop gestures are enabled? Demonstrate the active gesture, sensitivity and escape route. Check an equivalent keyboard action. | [14 Modes](Review.md#g14) |
| Displays · Check in app · [Rust](../../../../crates/desktop-settings/src/model.rs) | Identify, Test, Preview and Keep imply different commitments. Can someone predict when an arrangement becomes permanent and how to revert? Simulate a lost display and ensure the recovery control is visible on a remaining one. | [77 Cancel, discard and clear](Review.md#g77) |
| External programs · Check in app · [Rust](../../../../crates/desktop-settings/src/model.rs) | Do brightness and other system actions reveal which program, literal arguments and working directory will be used? Distinguish saving a command from running it. Check an empty command and a missing executable. | [67 Side effects](Review.md#g67) |
| Keyboard · Check in app · [Rust](../../../../crates/desktop-settings/src/model.rs) | Can someone predict the keyboard effect from XKB layout, variants and options? Provide an interpreted sample, unit-labelled repeat controls and a safe typing test before changing the active input method. | [36 Units and input grammar](Review.md#g36) |
| Overview transfers · Check in app · [Rust](../../../../crates/desktop-settings/src/model.rs) | Rearranging an item and hovering a real file over a workspace have distinct effects. Show a prospective destination and delay before switching. Verify cancellation at the edge and during automatic scrolling. | [69 Pending work and repeated presses](Review.md#g69) |
| Pointer and touchpad · Check in app · [Rust](../../../../crates/desktop-settings/src/model.rs) | Device default is different from explicitly off. Check the effective value and device scope for natural scrolling and tapping. Switch devices and distinguish inherited behavior from an override. | [46 Inheritance and overrides](Review.md#g46) |
| Session programs · Check in app · [Rust](../../../../crates/desktop-settings/src/model.rs) | Can someone distinguish the launcher, terminal and automatic session-start program? Name the trigger and next effective session. Verify that editing the draft never starts a process and that a cleared command is visibly inactive. | [85 Automation and causality](Review.md#g85) |
| Touch and tablets · Check in app · [Rust](../../../../crates/desktop-settings/src/model.rs) | Is the physical tablet identifiable among similar vendor and product IDs? Highlight the selected device and mapped output. Verify reconnecting does not silently retarget a pending calibration. | [57 Object selection](Review.md#g57) |
| Window focus · Check in app · [Rust](../../../../crates/desktop-settings/src/model.rs) | Click focus, pointer-following and pointer movement after keyboard navigation can interact. Offer a reversible sample. Check where typing will land after switching windows without moving the pointer. | [63 Focus and return focus](Review.md#g63) |

[Return to the glossary](Review.md#alpha) · [Check the plan](../README.md) · [Earlier Store index](31-Index.lingua)
