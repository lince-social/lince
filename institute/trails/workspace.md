# Workspace

Lince ships **nine specialist workspaces and one editable tour**. Open **Sand store**, search for **Showoff.sandbox** and use the **eye** for a temporary visit or **copy with a plus** to keep a private copy. Start with the broken porch light and follow the repair through all nine stops.

[Bundled guides](../../crates/interface/workspaces/README.md) · [Shelf](#shelf) · [Release checks](#release-checks) · [Workspace Store](#store) · [67 workflows](#workflow-index) · [Earth in Rust](#scale-native) · [Browser demo](../facade/index.html)

The [Workspace overview](Lince.lingua#r_GNVCVJB3R7NY0ZXW6QHSZTYFSQ) describes how workspaces fit into Lince. The shelf links to shipped examples and their plans. The workflow index tracks each proposal as a whole. A checked item records a completed step. A shipped example can still have open extensions or checks.

<a id="shelf"></a>

## The shelf

Choose a preset for its guide and captures. **Plan** opens the tasks below. The last column uses the original workflow numbers.

| Preset | First action and result | Two ways to go deeper | Workflows |
| --- | --- | --- | --- |
| 1 · [Earth](../../crates/interface/workspaces/Earth.sandbox/README.md) · [Plan](#preset-scale) | Fly to the 1 mm mark and return after a detour to the Sun | Change reference frames and orbits · Edit destinations and local landmarks | 02, 10, 11, 35 |
| 2 · [Geist](../../crates/interface/workspaces/Geist.sandbox/README.md) · [Plan](#preset-geist) | Teach a pendulum, then test it against the rule | Change the environment · Decide when to abstain | 24–28, 55 |
| 3 · [Ailuros](../../crates/interface/workspaces/Ailuros.sandbox/README.md) · [Plan](#preset-ailuros) | Fix one wire and watch the pin, scope and lamp agree | Route the board · Repair a rover | 03, 12–23 |
| 4 · [Village](../../crates/interface/workspaces/Village.sandbox/README.md) · [Plan](#preset-village) | Widen a door on a plan and walk through it | Register a site survey · Build across a valley | 04–09, 64, 65 |
| 5 · [Matter](../../crates/interface/workspaces/Matter.sandbox/README.md) · [Plan](#preset-matter) | Rotate a crystal and measure the change in a beam | Explore particles and reactions · Test heat, flow and failure | 29–34 |
| 6 · [Motion](../../crates/interface/workspaces/Motion.sandbox/README.md) · [Plan](#preset-motion) | Scrub a lynx jump and inspect paw contact | Test the rig · Try the gravity arcade | 36–42 |
| 7 · [Studio](../../crates/interface/workspaces/Studio.sandbox/README.md) · [Plan](#preset-studio) | Bind a control and reuse it as a Castle | Test a recorded Fiote patch · Calibrate a simulated projected table | 43–48 |
| 8 · [Desk](../../crates/interface/workspaces/Desk.sandbox/README.md) · [Plan](#preset-desk) | Change a repair Record and watch the Protein query update | Teach a lesson · Reconcile two simulated devices | 49–53, 62, 67 |
| 9 · [Commons](../../crates/interface/workspaces/Commons.sandbox/README.md) · [Plan](#commons) | Delay a ship and find the first blocked shift | Trace one lamp through industry · Recover an international order | 54, 56–61, 63, 66 |
| +1 · [Showoff](../../crates/interface/workspaces/Showoff.sandbox/README.md) · [Plan](#workflow-01) | Restore the dark porch light in one continuous tour | Take over any step · Review any specialist example | 01 |

[Concept sketches](workspaces/sketches/Nine.png) · [Showoff](workspaces/sketches/Showoff.png) · [Commons](workspaces/sketches/Commons.png)

<a id="release-checks"></a>

## What ships together

- [x] **First working chain.** Earth, Geist and Ailuros remain independent. The Commons forecast uses the B43 electrical check from Ailuros. Delay a shipment, qualify a substitute and reconcile a partial receipt.
- [x] **The setting.** Change the Village entrance, compare Matter bracket orientations and send the Motion visitor through the sensor. Try a missed approach and a second successful replay.
- [x] **The handoff.** Test the two Studio switches and close the Desk request with evidence in Showoff. Skip ahead with sample inputs or restart the repair.
- [x] **Desktop checks.** [Run the shelf tests](../../crates/interface/verification/workspaces/verify.py) for import, reopening, independent copies and the Laboratory handoff.
- [ ] **Each release.** Follow the [shared checks](#first-minute) for independent imports, offline use, failure, undo, redo, reopening, keyboard navigation and the desktop case. Keep sample inputs available without hardware or a live account.

Choose by what you want to do. Each preset gives one feature a place to learn it deeply, then reuses other tools where they help. A pendulum can swing in a Village house. Teach and compare its controller in Geist. Show a delivery on the Earth map. Negotiate it in Commons.

<a id="first-minute"></a>

### What the first minute should feel like

- [ ] Start at the object that needs attention. Offer one action next to it and show the changed object and a measurable result together. Let the user explore immediately. Reveal two optional paths after the first result.
- [ ] Keep the guide small, dismissible and keyboard accessible. Provide a motion-free jump, a readable alternative to a moving trace and **Return to my view**. Preserve selection, time and unfinished edits across detours. Make **Reset exercise** local to the example.
- [ ] Give each first action a matching failure and a reversible fix. On a second try, let the learner swap a part, setting, source or rule. The result must follow the change. Keep the examples usable independently of the other eight packages.

### Ship one working path at a time

Include the sample data, units, credits, a preview of the actual exercise and a guide in every package. Before opening the factory view, check that Ailuros and Commons agree on the board revision, unit and lot identifiers.

- [x] Link the tour to Earth, Geist and Ailuros. Use the Ailuros B43 qualification check in Commons and trace one installed board and a different spare.
- [x] Use the Village entrance test, Matter bracket calculation and Motion visitor in Showoff. The repair runs without importing any other preset.
- [x] Test the Studio switches, save evidence in Desk and reconcile the practice receipt in Commons. Offer a separate review of the specialist package at each stop.
- [ ] Extend the [independent copy tests](../../crates/interface/verification/workspaces/verify.py) to inspect every internal reference and restart with both imports open at once. Check that credentials, device access, real messages and private Records stay out of the exercise.
- [ ] Expand the current desktop cases to cover keyboard navigation, narrow windows, reduced motion and interruption during calculations across the shelf. Refresh the [guides and previews](../../crates/interface/workspaces/README.md) when an exercise changes.

<a id="store"></a>

## Workspace Store and shared presets

Find an entire working example beside Sands and Castles. Choose a Lince preset, save your own, browse a contact’s collection or opt into the world catalog. Make a private copy to change it, or visit a live workspace with its host’s permission.

- [ ] [Extend local discovery in the Sand store](#local). The desktop build discovers presets under `crates/interface/workspaces/`. Search by name or activity. Use **Sync Castle → Review a workspace folder** for a local package. Runtime catalog updates and saved personal sources remain open.
- [ ] [Search Lince, Mine, Contacts and optional World listings](#catalog). Let people share a revision, create an editable private copy or request a live visit.
- [ ] [Test discovery, sharing and reopening](#store-checks). Try offline use, changing listings, withdrawn access and independent copies.

<a id="local"></a>

### Showoff and local presets

- [x] Expose all ten bundled Workspaces through the [Sand store](../../crates/workspace/src/edit.rs) and [review flow](../../crates/interface/src/workspace/config/import.rs). Search by name or description. Choose **Create private copy** to import the example.
- [x] [Search all ten activities](../../crates/interface/verification/workspaces/shelf.case) using the same Store field. Cancel each review and find a Square from the original canvas under **In this workspace**.
- [ ] The [desktop build](../../crates/interface/build.rs) includes definitions from `crates/interface/workspaces/`. Add runtime discovery of new .sandbox folders there and include the complete folders with installed Lince for offline use. Preserve the bundled catalog when the directory is missing.
- [ ] Add **Mine** for saved custom presets and user-selected folders. Let people save a workspace as a template, edit it, duplicate it and remove a source. Keep automatic checkpoints and private workspaces out of the catalog.
- [ ] Use [Lingua workspace definitions](../../crates/nucleus/examples/Workspace.lingua) and [named template inputs](../../crates/nucleus/src/canvas/declaration/project/template.rs). Describe the title, one-line activity, tags, author, revision, preview, dependencies, size and credits. Check that files stay inside their package and that missing components or assets are explained before opening.
- [ ] Reuse the [setup preview](../../crates/interface/src/workspace/config/import.rs) to review local Records, Proteins and applications before creating a [private copy](../../crates/nucleus/src/canvas/declaration/copy.rs). Give it fresh identities, preserve internal links and keep rules, physics and devices inactive until started. Browsing must never run setup or launch an app.
- [x] Ship [01 · Showoff, an interactive tour of Lince](#workflow-01) as the introductory preset. [Laboratory](../../crates/interface/cases/showoff-directions.case) includes the same tour alongside the original playground.

<a id="catalog"></a>

### Search across contacts and the world

- [ ] Show **Lince**, **Mine**, **Contacts** and optional **World** together, with filters for source, individual contact, topic and offline availability. Search titles, descriptions, tags and creators as people type. Show the origin and whether each result is a template or a hosted visit.
- [ ] Index local additions, changes and removals without rebuilding Lince. Show local matches immediately, refresh remote pages independently and ignore replies for old searches. Deduplicate by publisher, identity and revision. Keep different authors’ same-titled workspaces distinct.
- [ ] Extend the [catalog Record flow](../../crates/sync/src/workspace/catalog.rs) so a creator can preview, share with selected contacts, publish a revision and withdraw a listing. Show exactly what travels. Exclude private bindings, credentials, grants, file paths, chat history and unselected Records. Review text and screenshots for personal details.
- [ ] Browse allowed listings from **each contact’s Organ** without pasting a Record UID. Reuse the contact checks, paging and origin verification in [Sand and Castle package discovery](../../crates/engine/src/sand_packages.rs). Show only authorized metadata and recheck access and revision when opening.
- [ ] Support sharing complete presets. The [current catalog](../../crates/engine/src/workspace_sync/catalog.rs) accepts one template Record up to 256 KiB. Extend it to reference the exact revision of each part, 3D model, sample and project file. Fetch and verify those files on demand.
- [ ] Give [both listing targets](../../crates/engine/src/workspace_sync/catalog.rs) distinct actions. **Create private copy** fetches and verifies a portable template. **Visit** requests access from the live host under its current permissions. Handle missing assets, changed versions and revoked invitations without leaving a half-created workspace.
- [ ] Keep a copy editable after its source goes offline. Offer a reviewed update or a separate copy when a new version appears. Withdrawing a listing removes it from discovery and leaves existing copies and the original workspace intact.
- [ ] Make **World** an optional later source. Let authors choose which listings to publish publicly and readers choose whether to search [public directories](../../crates/engine/src/social/discovery_sources.rs). Show origins, limit queries and support blocking, reporting and withdrawal. Keep contact-only listings out of public results.

<a id="store-checks"></a>

### How we know it works

- [ ] On a fresh offline Cell, find Showoff from both entry points. Add a second preset on disk, find it by activity, rename it and remove it while the Store is open. Break one file and check that the rest stay searchable.
- [ ] With World off, verify that local and contact search work without contacting a public directory. Opt in, publish one example publicly, find it from an unrelated Cell and withdraw it. Verify that the same author’s private and contact-only listings never appear.
- [ ] Save a custom preset, share it with one of two contacts and verify what each sees. Publish another workspace under the same title. Exercise both copy and visit, disconnect one source, revoke access during preview and withdraw the listing. Extend the [existing catalog tests](../../crates/engine/tests/workspace_sync/presentation.rs).
- [ ] For each of the nine presets and Showoff, ship a small editable example, a clear first action, a visible expected result, a failure to provoke and a way to reset just the example. Provide sample input or replay for hardware, network and model-dependent steps. Label simulated and live inputs.
- [ ] Add a repeatable [desktop case](../../crates/interface/cases/showoff.case) that opens the preset through the Store, makes the key change, checks the result and reopens the saved copy. Check off the workspace once another person can reproduce the workflow and keep their own version.

<a id="preset-scale"></a>

## Earth — From the cosmic web to a millimetre

The [Earth sandbox](../../crates/interface/workspaces/Earth.sandbox/README.md) opens at Stonehenge. The globe uses NASA photography and can stream mapped streets, imagery and elevations. The astronomy tour uses illustrative orbital phases and a separate model of the studio at Redenção.

**Planned first action.** Reveal destinations and the scale ruler in the top-right Earth component. Fly from the cosmic web to Porto Alegre, walk through the door and inspect the 40 mm ball. Save a view on the middle inlay, visit the Sun and return.

- [ ] **Change the frame.** Enter an assembly from its supporting table and select a screw from inside. Return to the same seat. Separately load a dated orbit exercise, vary initial velocity and overlay both runs at equal time. Label the assumptions for each.
- [ ] **Take a place offline.** Visit a hosted district, pin an authorized route and disconnect. Raise one terrain sample, save a bookmark and accept a newer street layer while keeping that edit.
- [ ] **Check the result.** Move the house while a bookmark is attached to the table. Check that the view follows its frame and a 1 mm mark still measures 1 mm. Undo and reopen. Repeat with a floating structure and no ground plane.

**Showoff.** Find the repair request on Earth and save the front-door view. The same navigation can follow a Commons shipment into a receiving bay.

### Related workflows

- [02 · Earth — From the Observable Universe to a Millimetre](#workflow-02)
- [10 · Take a shared city offline](#workflow-10)
- [11 · Step inside a machine](#workflow-11)
- [35 · Change a planet’s orbit](#workflow-35)

[Back to the shelf](#shelf)

<a id="preset-geist"></a>

## Geist.sandbox — Teach an object to respond

**Available.** Start with the [Geist studio](../../crates/interface/workspaces/Geist.sandbox/README.md). Place the simulation above the transport controls, comparison beside it and a notebook just outside the opening view.

**First action.** Start the written rule, record a teacher and fit one epoch. Test at 45 degrees. Compare the rule, the learner and free swing at the same timestamp. Report the observed result even when the rule wins.

- [ ] **Change a condition.** Push the chair on tile and timber, reverse the gust on the clock and take away the rain in the tank. Predict which choice changes. Compare the traces from the same initial state.
- [ ] **Decide when to act.** Rehearse a bell strike with too little time left. Connect a recorded Signal to an editable dashboard and inspect the proposed response. Disconnect it and verify stale input stops driving the lamp.
- [ ] **Check the result.** Swap controllers, keep one, reopen and undo. Compare both runs at −45 degrees with the teacher data unchanged. Verify another private copy has no saved training session.

**Showoff.** Replay the same visitor with the lamp rule enabled and disabled. Inspect the moment the desired brightness changes.

### Related workflows

- [24 · Teach Geist to swing a pendulum](#workflow-24)
- [25 · Can a chair catch itself?](#workflow-25)
- [26 · Keep a clock running in a gust](#workflow-26)
- [27 · Pump now or wait for rain?](#workflow-27)
- [28 · Ring one bell without touching its neighbor](#workflow-28)
- [55 · Build a sensor dashboard that acts](#workflow-55)

[Back to the shelf](#shelf)

<a id="preset-ailuros"></a>

## Ailuros.sandbox — From sensor to repairable machine

**Available.** Open the [Ailuros workbench](../../crates/interface/workspaces/Ailuros.sandbox/README.md) for a simulated sensor, a powered lamp, a scope and a repair log. The board, folded cover and rover use the same saved setup.

**First action.** Pass a target. The gate rises but the lamp draws no current. Move the return jumper and watch the lamp draw 49.90 mA. Unplug the supply, restore it and double the load resistance. [See the measured pulse](../../crates/interface/workspaces/Ailuros.sandbox/Preview.png).

- [x] **Make the board.** Rip up DRIVE, route the top trace, via and bottom trace, and clear a bridge across the supply rails. Try I²C, AVR, logic, audio, AC and RF in Instruments. Open an Ailuros Project beside the bench for component design and the 256-lamp room.
- [x] **Build a machine.** Change the flange and bend radius. Check J2 clearance, open the pattern or length drawing and inspect the rover stopping test with cargo, slip or sensor delay. Compare wheel travel and winding losses.
- [x] **Check the result.** Swap U1 for a driver with the wrong pinout. Export the fault for diagnosis, import a second copy and restore the driver. Recheck the circuit and cover before issuing the repair kit. Freeform tools such as the hatch and schematic editor work on separate copies.

**Showoff.** Repair the porch jumper. Send the compatible driver definition and evidence to Commons as an editable example of a qualified part.

### Related workflows

- [03 · Electronics lab, from loose parts to a simulated circuit](#workflow-03)
- [12 · From pencil sketch to working hatch](#workflow-12)
- [13 · Fold a case around a board](#workflow-13)
- [14 · Make a component from a datasheet](#workflow-14)
- [15 · From breadboard to PCB fabrication](#workflow-15)
- [16 · Write firmware and watch the pins](#workflow-16)
- [17 · Listen to an electronic filter](#workflow-17)
- [18 · Find the missing radio signal](#workflow-18)
- [19 · A room of 256 blinking lamps](#workflow-19)
- [20 · Follow a bit through a processor](#workflow-20)
- [21 · Drive a motor until it heats up](#workflow-21)
- [22 · Steer a two-wheel robot](#workflow-22)
- [23 · Build a machine another workshop can repair](#workflow-23)

[Back to the shelf](#shelf)

<a id="preset-village"></a>

## Village.sandbox — Build a place you can enter

**Available.** Open [Village.sandbox](../../crates/interface/workspaces/Village.sandbox/README.md) to compare the plan and eye-level route through the same opening. The visitor needs 760 mm. The first opening measures 600 mm. A survey and a valley crossing are on separate tabs.

**First action.** Choose **Walk through**, then **Widen door** and walk again. Move the opening and try the old route. Line up with the new entrance to restart the clock. In Valley, move the riverbank and apply a recorded Fiote refit.

- [ ] **Bring in the site.** Register supplied photographs against measurements, check a separate point, fill a floor gap and compare a later depth capture. Accept the moved chair while preserving the handmade shelf and its attached panel.
- [ ] **Build a crossing.** Compare sun, runoff, earthworks and tree use. Carve a passage, test the overhang, then choose a road and bridge alignment. Generate work quantities and inspect which rooms stall after a late truck.
- [ ] **Check the result.** Remove a support in a simulation and watch the crossing. Discard the simulation and verify both the original structure and the work ledger. Reopen the edited house and walk the route again.

**Showoff.** Follow the porch fixture from the plan to the wall. Reposition the entrance and check the visitor can still reach it.

### Related workflows

- [04 · Model a 3D house with Geist inside](#workflow-04)
- [05 · Turn photographs into a walkable room](#workflow-05)
- [06 · Watch a room change through its cameras](#workflow-06)
- [07 · Plan a home on a wooded hillside](#workflow-07)
- [08 · Cross a valley by road and bridge](#workflow-08)
- [09 · Carve a cave that stays walkable](#workflow-09)
- [64 · Ask Fiote for a village and rebuild just the watermill](#workflow-64)
- [65 · Run a construction site from the 3D model](#workflow-65)

[Back to the shelf](#shelf)

<a id="preset-matter"></a>

## Matter.sandbox — From a crystal to a bending beam

**Available.** Open [Matter.sandbox](../../crates/interface/workspaces/Matter.sandbox/README.md) for a crystal and a cantilever. Pin the reference displacement before changing the orientation. Try the reaction, the heated layers and the air duct separately.

**First action.** At 10 N, rotate the crystal 45°. Compare the deflection with the 0° beam. Double the load to see why the comparison is no longer matched. Repeat with the isotropic control.

- [ ] **Inside a sample.** Inspect an orbital, relax a small molecule and compare predicted motion with a protein specimen. Follow a tracer through a reaction or phase change. Show where the material went and report the balance.
- [ ] **Under stress.** Reorder laminate layers, heat and release a test piece, inspect damage and compare cooling histories. Try a duct at equal flow and listen for its resonance. Keep photon, decay and thermal studies available as individual reference experiments.
- [ ] **Check the result.** Restore the first orientation to recover the original deflection. Repeat with an isotropic reference. Deliberately change the load in only one run and flag the unmatched comparison. Keep model limits and units visible.

**Showoff.** Test two mounting brackets under one load and pin the chosen result beside the lamp.

### Related workflows

- [29 · From a crystal cell to a bending beam](#workflow-29)
- [30 · Heat, bend and break a sample](#workflow-30)
- [31 · From an atom to a moving molecule](#workflow-31)
- [32 · Design a quieter air duct](#workflow-32)
- [33 · Where did the molecules go?](#workflow-33)
- [34 · Trace radiation, decay and heat](#workflow-34)

[Back to the shelf](#shelf)

<a id="preset-motion"></a>

## Motion.sandbox — Bring the winter lynx to life

**Available.** Open [Motion.sandbox](../../crates/interface/workspaces/Motion.sandbox/README.md) at the apex of a winter lynx jump. The scrubber, trajectory and foot markers follow the same rig. Try the two rule grids and the gravity arcade after the jump.

**First action.** Slow a jump, scrub the landing and move the log. Compare the contact frames with the paw trajectory. Change the light to inspect the coat.

- [ ] **Build a performance.** Pose a skeleton, repair an elbow weight and blend idle into walking. Compare an arm and a crane reaching one target. Add cloth or strands, draw a motif and use a recording to drive color and sound.
- [ ] **Make a playground.** Grow two cell gardens from one seed. Throw an object between Areas with different gravity and clocks. Enter and leave an arcade cabinet. Check that the next key controls exactly one target.
- [ ] **Check the result.** Break a shader edit, retain the last working appearance and repair it. Rewind a boundary crossing. Verify one sound per forward entry and no extra action on a paused seek. Save the clip and reopen at the marked frame.

**Showoff.** Move the lynx across the porch sensor, then shift the path outside its reach. Verify that the event follows the path.

### Related workflows

- [36 · Bring the winter lynx to life](#workflow-36)
- [37 · Rig a character and walk in its shoes](#workflow-37)
- [38 · Compare a human arm with a crane](#workflow-38)
- [39 · Grow a garden from a handful of cells](#workflow-39)
- [40 · Paint a sculpture with light and sound](#workflow-40)
- [41 · Build a gravity playground](#workflow-41)
- [42 · Open a walk-in arcade](#workflow-42)

[Back to the shelf](#shelf)

<a id="preset-studio"></a>

## Studio.sandbox — Make a reusable tool

**Available.** Open [Studio.sandbox](../../crates/interface/workspaces/Studio.sandbox/README.md) with an unbound switch and a lamp. Try the recorded Fiote request or test tracking loss with a simulated hand on a projected table.

**First action.** Choose **Bind lamp**, change the theme, save the Castle and place two copies. Toggle one, then check the receiving lamp. **Place on canvas** places a fresh, editable set of controls.

- [ ] **Build with Fiote.** Generate a small app from a prepared thread, review one edit and run a test from the terminal. Pass a fault to another agent, inspect permissions and revoke the folder. Offer the IDE, file tools, Laboratory, event inspection and resource measurements alongside the project.
- [ ] **Move between surfaces.** Edit layout in Lingua, reconcile a conflict, tile a Park window and mount the control inside a room. Calibrate a projected table or replay a hand trace. Return to the flat canvas with the selection intact.
- [ ] **Check the result.** Change theme and width, navigate by keyboard and interrupt a drag by covering the camera. Verify release, Undo and independent copies after restarting. Share a revision and preserve the recipient’s local target.

**Showoff.** Make the porch switch reusable. Add a second instance that controls the streetlight independently.

### Related workflows

- [43 · Turn a desk into a 3D studio](#workflow-43)
- [44 · Project Lince onto a real table](#workflow-44)
- [45 · Ask Fiote to build an app on the canvas](#workflow-45)
- [46 · Fix a bug with two Fiotes](#workflow-46)
- [47 · Design a Castle and share it](#workflow-47)
- [48 · Edit a workspace as a document](#workflow-48)

[Back to the shelf](#shelf)

<a id="preset-desk"></a>

## Desk.sandbox — From reading to a finished project

**Available.** Open [Desk.sandbox](../../crates/interface/workspaces/Desk.sandbox/README.md) for a private task and a porch fixture. A Protein query reads the relationship from a Lingua snapshot. The reader, weekly schedule and recovery trial share the same bench.

**First action.** Choose **Set repair** to add the task to the open result. Mark it done and undo that change. In Week, repeat a completion on device B and verify there is still only one 15-minute log.

- [ ] **Learn and teach.** Read a supplied document, follow an Ontology term across languages and turn a passage into an assessment. Return to the page after a restart. Give a learner a private electronics repair challenge and reopen their revised Trail.
- [ ] **Plan the week.** Turn a recurring Need into a Karma rule and Frequency, preview reminders and log work. Move a task through a filtered Area. Sync approved files, reconcile an offline change and rehearse backup recovery.
- [ ] **Check the result.** Switch devices over midnight. Count one completion, one work log and the next reminder. Compare the exported Lingua with the same Record after recovery. Distinguish a layout undo from a change to the underlying task.

**Showoff.** Close the repair after a successful visitor test. Check the receipt, open repair count and 15-minute visit in Evidence.

### Related workflows

- [49 · Explore a live graph in Relation Sand](#workflow-49)
- [50 · Turn a reading trail into a course](#workflow-50)
- [51 · Share one map in several languages](#workflow-51)
- [52 · Run a project from one set of Records](#workflow-52)
- [53 · Build a daily rhythm with Karma](#workflow-53)
- [62 · Take your work from laptop to desktop](#workflow-62)
- [67 · Teach electronics in a shared workshop](#workflow-67)

[Back to the shelf](#shelf)

<a id="commons"></a>

## Commons.sandbox — Can we deliver 120 streetlights?

A buyer in Porto Alegre needs **120 working streetlights by day 12**. Driver boards are at sea, copper has become cable, and a foundry has supplied the housings. On day 1, delay the vessel by eight days. The forecast drops from 120 to 40. Select **Why 40?** and follow the missing boards from the receiving bay back across the ocean.

[![Desktop forecast after delaying TW80](../../crates/interface/workspaces/Commons.sandbox/Preview.png)](../../crates/interface/workspaces/Commons.sandbox/README.md)

### What stays on screen

Use one editable order across the map, factory and component views. The left side follows the selection. The right side answers one question. The bottom clock scrubs the same forecast throughout. Start with only the overseas route expanded.

```text
COMMONS   /   PO-120        Practice · forecast        Day 12 deadline
┌──────────────────────────────────────────┬───────────────────────────┐
│  WORLD   ›   Canoas   ›   Receiving      │  Why only 40?             │
│                                          │                           │
│  Kaohsiung ──── TW80 ──── Rio Grande     │  40 boards on hand        │
│                                ┊ delay   │  80 released on day 14    │
│  Curitiba ─ ─ local offer ─ ┐  ↓         │  First idle shift · day 6 │
│                             Canoas       │                           │
│                                ↓         │  [ Enter factory ]        │
│                          Porto Alegre    │  [ Compare offers ]       │
├──────────────────────────────────────────┴───────────────────────────┤
│  Day 1     4 ━━ 5          8          12  │  14 ━━━━━ 17     18      │
│  [ Play ]   [ Step ]   [ Reset ]          │   40 / 120 on time      │
└──────────────────────────────────────────────────────────────────────┘
```

### Four working exercises in Lince

- [x] [Follow the lot across borders](#commons-shipment). Track TW80 through discharge and inspection. Compare role visibility and find the common chip supplier behind two offers.
- [x] [Run the factory](#commons-factory). Follow one serial, inspect its bill of materials and flag the affected lot. Halve test capacity from 20 to 10 and see which shifts miss the truck.
- [x] [Compare purchases](#commons-purchases). Keep the original order at sea. Compare waiting with buying 40 or 80 boards. Check how an incompatible part or a late delivery affects the result.
- [x] [Reconcile deliveries](#commons-receipts). Operate the factory and the city as two distinct simulated Cells. Dispatch 20, accept 18 and hold two. Replay the offline receipt twice. Verify 18 accepted, two held and 102 still needed. Release the two and check 100 remain.

### Numbers to test

All quantities, prices, routes and times are fictional exercise inputs. The line starts on day 4 with 40 boards. A shipment of 80 is due before the day 6 shift. Each accepted kit makes one lamp. Finished lights arrive the next morning. Curitiba can supply 40 or 80 boards before the day 8 shift if ordered by day 2. The original shipment is prepaid.

| Plan | Days with output | Received by day 12 | Last delivery | Extra cash spent | Spare boards after all arrivals and production |
| --- | --- | ---: | ---: | ---: | ---: |
| Original sailing | 4–9 | 120 | Day 10 | R$0 | 0 |
| Delay and wait | 4–5, 14–17 | 40 | Day 18 | R$0 | 0 |
| Buy 40 locally | 4–5, 8–9, 14–15 | 80 | Day 16 | R$2,600 | 40 |
| Buy 80 locally | 4–5, 8–11 | 120 | Day 12 | R$5,200 | 80 |

**Follow lamp L057.** In the full local purchase, find the third truck, open the day 8 batch, inspect its Curitiba driver and verify the day 9 receipt. Flag the board lot and identify L041–L120 for inspection. The 40 units made earlier stay in service. Rewind to the original sailing and inspect L057 again. Its source and date change.

The difficult choice is whether six saved days justify the cash and surplus. A late alternative that arrives on day 9 gets only 100 lamps there on time. A constrained test rack cuts that to 80 even with the day 8 supply. Let the user change the terms.

The [industrial concept](workspaces/sketches/Commons.png) and [extended plan](#commons) cover future work on simultaneous orders, settlement, shared visits and community services. The current preset keeps all orders, roles and receipts local.

**Available.** Open [Commons.sandbox](../../crates/interface/workspaces/Commons.sandbox/README.md) in the Sand store. Porto Alegre needs 120 streetlights by day 12. Choose **Delay 8 days**. Only 40 will arrive in time. Choose **Why 40?** to see the first missed shift. Decide whether to wait or buy 40 or 80 boards locally.

The opening view shows one order, one route and one decision. Keep **120 due · Day 12**, the selected lot and a common clock visible while moving between the map, factory, lamp and receipt. Use shapes and labels as well as color. Offer a list with the same selections for keyboard navigation and a jump between views with motion disabled.

[Desktop view of the delayed ship](../../crates/interface/workspaces/Commons.sandbox/Preview.png) · [World, factory and lamp concept](workspaces/sketches/Commons.png) · [Desktop exercise](../../crates/interface/cases/commons-workspace.case)

### The exercise

All suppliers, times, prices, yields and transactions are invented for an offline exercise. Real place names anchor the map. Day 1 starts with goods already at sea. The eight days are an added delay to the remaining journey. Never send a request to an actual supplier.

- [ ] Bundle one editable city Need for −120 luminaires, order PO-120, a dated Promise, price lists, a bill of materials, opening lots, route legs, a shift calendar and sample receipts. Keep stable business labels across copies but remap all local identities.
- [ ] Let the user be the planner, step among supplier, carrier, factory and city views, or watch a seeded run. Use distinct practice Cells and explicit roles. Start paused. Show who can see quantities, supplier names, prices and evidence at each step.
- [ ] Offer **Trace a lamp** and **Recover the order** after the first change. A learner can finish by explaining the shortfall or continue into sourcing and settlement. Keep secondary industries and collaboration off the opening canvas.
- [ ] Make small controls beside the order editable. Recalculate dependent views from the same Records when a quantity, day, shift, recipe revision or supplier changes. Mark prior comparisons stale. Never bake the example answers into the renderer.

### Build and review in this order

- [x] [Trace inputs around the world](#commons-shipment). Follow TW80 through the port to the plant. Check the chip risk shared by the two board suppliers.
- [x] [Run the line in Canoas](#commons-factory). Derive the throughput from stock, labor, testing and truck capacity.
- [x] [Compare supply decisions](#commons-purchases). Rehearse alternative purchases and check the effects of late stock.
- [x] [Reconcile deliveries between Cells](#commons-receipts). Track a confirmed shipment to a receipt and prove a replay cannot double it.

### After the first order

- [ ] Track the same driver revision into an Ailuros bench. Show which acceptance tests a substitute must pass. Use a bundled part record if that workspace is absent. Let Matter supply a heat result and Village show the installation site.
- [ ] Add a second customer competing for the same 80 boards. Try a split, renegotiate one Promise, and show which neighborhood loses service. Compare duty, freight, working capital, transit risk and usable stock as separate quantities with editable assumptions.
- [ ] Try a rolling month with delayed messages, shift outages and a supplier withdrawal. Enable Karma to draft a reorder at a threshold. Review it as a buyer. Replaying the threshold must leave one draft.
- [ ] Keep the local economy as an optional route from the factory gate. Lend a tool, arrange a shared ride, plan greenhouse meals in Demeter or match a harvest shortfall with a neighbor. Reuse the same reservation, visibility and receipt rules.

### Related workflows

- [54 · Plan dinner from garden to grocery list](#workflow-54)
- [56 · Find someone who can meet a Need](#workflow-56)
- [57 · Run a neighborhood tool library](#workflow-57)
- [58 · Share a ride across town](#workflow-58)
- [59 · Ask the neighborhood, then the world](#workflow-59)
- [60 · Hold a design review with Fiote on the call](#workflow-60)
- [61 · Edit the same workspace from two desks](#workflow-61)
- [63 · Rehearse a month in a small economy](#workflow-63)
- [66 · Run a community greenhouse](#workflow-66)

<a id="commons-shipment"></a>

### Commons · Follow the lot across borders

Start with a single selectable overseas consignment. Expand it upstream by one tier at a time. Selecting a factory should answer **What can this site make today, and who is waiting for it?**

#### Trace the physical network

- [ ] Give each site an operator, position, stock unit, capacity calendar and declared suppliers. Map copper from Chile through a Brazilian wire mill, recycled aluminum through a foundry in Caxias do Sul, LED modules from Penang and driver boards from Kaohsiung. Make the received materials inspectable back to their input lots.
- [ ] Start with 40 inspected boards in lot B40. Follow lot TW80 from the board plant through the freight forwarder, ocean crossing, Rio Grande terminal, clearance, road haulage and receiving bay in Canoas. Offer a separate Curitiba road route for substitute lot BR80. The last truck carries finished lights to Porto Alegre.
- [ ] Give each leg origin, destination, mode, planned and actual departure, transit time, handling window, capacity, freight cost, custody and evidence. Distinguish cargo at sea, customs hold, unloaded, inspected and released. Reserve only released stock. An ETA change affects forecasts only.
- [ ] On day 1, show TW80 at sea. Plan discharge on day 4, clearance and truck on day 5, release before the day 6 shift. Delay discharge to day 12 and move the dependent events to days 13 and 14. Keep the original promises and their revisions visible side by side.
- [ ] Select the port to see waiting lots, promised arrivals and alternate routes. Select the missed shift to highlight the affected truck and destination. Preserve camera and time on Back. Label dates in a single exercise calendar with explicit event order.
- [x] Find the shared IC7 source for Kaohsiung and Curitiba. Close the chip plant and check that a future production run is at risk while existing lots can still cover today’s order.

#### Evidence and access

- [ ] Link dependent [Transfers and Promises](../../crates/nucleus/src/transfer/dependency.rs) to the actual movements. Trace each quantity to its evidence. Use [dependency tests](../../crates/engine/tests/transfer_dependencies.rs) for the blocked and released cases.
- [ ] Try a missing inspection, two overlapping reservations and a late freight update. The first two must block release with a reason. The last must not rewind an accepted receipt.
- [ ] Compare the operator map with a city view. Show the city the new ETA and shortfall, with hidden suppliers, exact routes and prices removed from maps, searches, exported evidence and graph neighbors.

<a id="commons-factory"></a>

### Commons · Run the line in Canoas

Enter Canoas from the map. A cutaway follows the lot from receiving through the component racks, assembly benches, test rack, packing and dispatch. Select an empty bin to see the first blocked operation. Select a lamp to pull it apart.

#### Make the order computable

- [ ] Pin the revision of the lamp. Each unit consumes one driver board, one LED module, one cast housing, one lens and 2 m of cable. Seed 120 modules, 120 housings, 120 lenses and 240 m of cable. Show requirements, on hand, reserved, incoming, rejected and short by material and date. Show why 40 boards cap the first run.
- [x] Make day 4 the first working shift. Schedule one shift every day thereafter. Release incoming materials before the shift, build, test and dispatch before close, then acknowledge each truck the next morning. Use the deadline at the end of day 12. Keep forecasts distinct from confirmations.
- [x] Start with two assemblers at 12 units each per shift, a test bench for 20 and a truck for 20. In the opening exercise keep no queue between stations. Release the smallest of complete kits, remaining demand, staffed capacity, tests and dispatch places. Each day consumes only kits actually started.
- [x] With no disruption, make 20 lamps per day on days 4–9. Receive them on days 5–10. After the delay run only days 4–5 and 14–17. On day 6 show an empty board bin, 80 unused housings and the precise reason the line is idle.
- [ ] Extend the working [test rack experiment](../../crates/interface/cases/commons-workspace.case) to include buffers, maintenance, rework and scrap. With 80 replacements, halve capacity to 10 per day. Check production on days 4–15, 80 lamps received by day 12 and the new binding constraint after restoring capacity.

#### Make a trace believable

- [ ] Assign each serial to an output batch, actual input lots, drawing revision, station, inspection, operator, truck and recipient. Trace L057 in the full replacement run to the day 8 shift, Curitiba board and day 9 delivery. Trace that board lot forward to L041–L120. Switching to the original plan should show a different source.
- [ ] Mark one inspected batch suspect. Quarantine affected free stock, flag delivered serials for a targeted recall and trace replacements and recovered metal. Keep the prior receipt. A repair should create new evidence and leave unrelated lamps untouched.
- [ ] Use the [inventory movement model](../../crates/nucleus/src/inventory.rs), [inventory service](../../crates/engine/src/inventory.rs) and [ledger example](../../crates/interface/src/driver/inventory_ledger.rs) as starting points. The current Produce operation changes a lot of one resource. Add a general transaction that consumes several input resources and posts a different product, with per-unit reconciliation, losses and lineage. Reject the whole transaction on a missing input or failed posting.
- [ ] Check that 120 accepted units consume 120 boards and 240 m of cable with zero waste in the reference run. In a separate scrap test, account for each lost material explicitly. Prevent a second shift from spending the same reservation.

<a id="commons-purchases"></a>

### Commons · Compare supply decisions

Freeze a copy of the day 1 plan. Branch at the delay before purchasing. Scrub every comparison to the same day. Select a changing total to show the first different event.

#### Three responses to the same disruption

Use the regional offer before the end of day 2. Choose 0, 40 or 80 compatible boards, all released before the day 8 shift. The original order for TW80 is already paid and still arrives on day 14. The regional price is R$65 per board delivered. The overseas reference price is R$50. Keep the cash needed today separate from the premium on an equivalent quantity.

- [x] **Original schedule.** Release TW80 on day 6. Deliver 120 by day 10 with no extra spending and no spare boards.
- [x] **Wait.** After the eight-day delay, deliver 40 by day 12. Complete on day 18. Buy nothing extra. End with zero unused boards.
- [x] **Split.** Order 40 locally. Run on days 8–9 as well as 4–5 and 14–15. Deliver 80 by day 12 and all 120 by day 16. Spend R$2,600 extra, including a R$600 price premium. Keep the remaining 40 imported boards in stock.
- [ ] **Allocate the surplus.** The [80-board purchase](../../crates/interface/workspaces/Commons.sandbox/README.md) runs on days 4–5 and 8–11, delivers 120 lamps by day 12 and costs R$5,200 extra, including a R$1,200 premium. Let the planner reserve the 80 imported boards for a later order after their day 14 release.

#### Change the question

- [ ] Show day-by-day output, work held, arrivals, shortfall, extra cash, unused stock and the first missed Promise. Plot confirmed quantities separately from projected ones. Keep controls for reserve, reroute and compare close to the selected lot.
- [ ] Require a compatible revision, available stock, price evidence and a feasible truck. Try the cheaper incompatible part, a missed cutoff and a quote for 81 boards. Identify the failing condition and keep the plan unchanged.
- [ ] Add a second experiment in which the offer arrives one day later. Forecast only 100 deliveries by day 12 with 80 locally purchased boards. Show why the final shipment lands on day 13. Let the learner challenge the plan by changing the deadline.
- [ ] Reuse [scenario seeds and limits](../../crates/simulation/src/scenario.rs), [run comparisons](../../crates/simulation/src/comparison.rs) and the [scene timeline](../../crates/interface/src/driver/scenario_scene.rs). Derive all comparisons from the event log. A stopped or incomplete run must show the last verified day.
- [ ] Discard a branch, adopt a schedule in practice, undo the edit, redo and reopen. Preserve the initial snapshot and the rejected alternatives for inspection. Rerun the same seed and compare every balance and delivery event.

<a id="commons-receipts"></a>

### Commons · Reconcile deliveries between Cells

Use two independent practice Cells on the same canvas. On the left the factory dispatches a truck. On the right the city checks it in. Open a supplier or carrier only when needed. Display the same shipment ID and the role of each viewer.

#### Receive one truck

Trace the first missed Promise to each affected order. For the offline test, dispatch 20 lamps on day 4 and disconnect the city before the day 5 receipt. While two lamps await inspection, the city still needs 102. Reset to the original run after resolving the hold.

- [ ] Represent the order as a Need, compatible Offers and agreed Promises. Use the [matching service](../../crates/engine/src/trust_analysis/matching.rs) to compare units, dates, place and trust. Let the planner inspect the evidence, reject an offer and revise a proposal before both parties agree.
- [ ] Keep allocation, reservation, physical dispatch, receipt, acceptance and settlement distinct. Show separate owner and custodian while stock travels. A forecast, signed agreement or departure alone cannot satisfy the city Need.
- [x] Dispatch the first 20. Disconnect the simulated city, accept 18 and hold 2. Reconnect and replay the receipt twice. Both views must show 18 accepted and 2 held. Release the hold and verify 100 are still needed.
- [ ] Check [receipt history](../../crates/engine/tests/transfer_receipts.rs), [replication](../../crates/engine/tests/transfer_replication.rs) and [disclosure](../../crates/engine/tests/transfer_disclosure.rs). Preserve request identity on retries. A conflicting quantity under the same request must fail visibly. Correct an accepted movement with a compensating event.
- [ ] Switch between buyer, operator, carrier, recipient and observer. Share one delay through a practice conversation. Turn a design review into a task. Remove an observer while offline. On reconnect reject new unauthorized changes and avoid revealing private upstream evidence.

#### Prove the whole journey

- [x] First test the complete order with one local practice session and replayable participants. Keep external calls, live credentials, public discovery and real purchases out of this preset. Make optional shared visits a separate choice.
- [ ] Run the four schedules, the partial receipt, the constrained test rack and the recall from clean private copies. Compare balances at the supplier, warehouse, in transit, plant, rejects and destination. Verify uniqueness of physical serials, posted requests and deliveries.
- [ ] Test the Store path through review, private copy, save, restart and offline reopen after removal of the source. Reopen on day 8 with L057 selected, verify the planned day 9 delivery and finish the run. Restart just the practice order without changing any unrelated Record.

[Back to the shelf](#shelf)

<a id="workflow-index"></a>

## Workflow index

The numbers follow the original review order. Select a workflow for its individual tasks, examples and test cases.

### Start here

- [x] [01 · Showoff, an interactive tour of Lince](#workflow-01)
- [ ] [02 · Earth — From the Observable Universe to a Millimetre](#workflow-02)
- [x] [03 · Electronics lab, from loose parts to a simulated circuit](#workflow-03)
- [ ] [04 · Model a 3D house with Geist inside](#workflow-04)

### Places to build and explore

- [ ] [05 · Turn photographs into a walkable room](#workflow-05)
- [ ] [06 · Watch a room change through its cameras](#workflow-06)
- [ ] [07 · Plan a home on a wooded hillside](#workflow-07)
- [ ] [08 · Cross a valley by road and bridge](#workflow-08)
- [ ] [09 · Carve a cave that stays walkable](#workflow-09)
- [ ] [10 · Take a shared city offline](#workflow-10)
- [ ] [11 · Step inside a machine](#workflow-11)

### Ailuros, machines and electronics

Open [Ailuros.sandbox](../../crates/interface/workspaces/Ailuros.sandbox/README.md) to repair the lamp, test a driver, fit a cover and compare stops with a delayed or disconnected sensor. **Export for diagnosis** keeps the fault for a second builder. **Export repair kit** requires a working board and clearance at J2. The remaining tasks include extending the examples to freeform construction and the Commons order.

- [ ] [12 · From pencil sketch to working hatch](#workflow-12)
- [ ] [13 · Fold a case around a board](#workflow-13)
- [ ] [14 · Make a component from a datasheet](#workflow-14)
- [ ] [15 · From breadboard to PCB fabrication](#workflow-15)
- [ ] [16 · Write firmware and watch the pins](#workflow-16)
- [ ] [17 · Listen to an electronic filter](#workflow-17)
- [ ] [18 · Find the missing radio signal](#workflow-18)
- [ ] [19 · A room of 256 blinking lamps](#workflow-19)
- [ ] [20 · Follow a bit through a processor](#workflow-20)
- [ ] [21 · Drive a motor until it heats up](#workflow-21)
- [ ] [22 · Steer a two-wheel robot](#workflow-22)
- [ ] [23 · Build a machine another workshop can repair](#workflow-23)

### Geist, behavior and control

Open [Geist.sandbox](../../crates/interface/workspaces/Geist.sandbox/README.md) for all five experiments and a room where Geist responds to a visitor.

- [x] [24 · Teach Geist to swing a pendulum](#workflow-24)
- [x] [25 · Can a chair catch itself?](#workflow-25)
- [x] [26 · Keep a clock running in a gust](#workflow-26)
- [x] [27 · Pump now or wait for rain?](#workflow-27)
- [x] [28 · Ring one bell without touching its neighbor](#workflow-28)

### Science you can explore

- [ ] [29 · From a crystal cell to a bending beam](#workflow-29)
- [ ] [30 · Heat, bend and break a sample](#workflow-30)
- [ ] [31 · From an atom to a moving molecule](#workflow-31)
- [ ] [32 · Design a quieter air duct](#workflow-32)
- [ ] [33 · Where did the molecules go?](#workflow-33)
- [ ] [34 · Trace radiation, decay and heat](#workflow-34)
- [ ] [35 · Change a planet’s orbit](#workflow-35)

### Movement, art and play

- [ ] [36 · Bring the winter lynx to life](#workflow-36)
- [ ] [37 · Rig a character and walk in its shoes](#workflow-37)
- [ ] [38 · Compare a human arm with a crane](#workflow-38)
- [ ] [39 · Grow a garden from a handful of cells](#workflow-39)
- [ ] [40 · Paint a sculpture with light and sound](#workflow-40)
- [ ] [41 · Build a gravity playground](#workflow-41)
- [ ] [42 · Open a walk-in arcade](#workflow-42)

### Make Lince your own

- [ ] [43 · Turn a desk into a 3D studio](#workflow-43)
- [ ] [44 · Project Lince onto a real table](#workflow-44)
- [ ] [45 · Ask Fiote to build an app on the canvas](#workflow-45)
- [ ] [46 · Fix a bug with two Fiotes](#workflow-46)
- [ ] [47 · Design a Castle and share it](#workflow-47)
- [ ] [48 · Edit a workspace as a document](#workflow-48)

### Records, learning and everyday life

- [ ] [49 · Explore a live graph in Relation Orbit](#workflow-49)
- [ ] [50 · Turn a reading trail into a course](#workflow-50)
- [ ] [51 · Share one map in several languages](#workflow-51)
- [ ] [52 · Run a project from one set of Records](#workflow-52)
- [ ] [53 · Build a daily rhythm with Karma](#workflow-53)
- [ ] [54 · Plan dinner from garden to grocery list](#workflow-54)
- [ ] [55 · Build a sensor dashboard that acts](#workflow-55)

### People, places and promises

- [ ] [56 · Find someone who can meet a Need](#workflow-56)
- [ ] [57 · Run a neighborhood tool library](#workflow-57)
- [ ] [58 · Share a ride across town](#workflow-58)
- [ ] [59 · Ask the neighborhood, then the world](#workflow-59)
- [ ] [60 · Hold a design review with Fiote on the call](#workflow-60)
- [ ] [61 · Edit the same workspace from two desks](#workflow-61)
- [ ] [62 · Take your work from laptop to desktop](#workflow-62)
- [ ] [63 · Rehearse a month in a small economy](#workflow-63)

### Bigger combinations to try

- [ ] [64 · Ask Fiote for a village and rebuild just the watermill](#workflow-64)
- [ ] [65 · Run a construction site from the 3D model](#workflow-65)
- [ ] [66 · Run a community greenhouse](#workflow-66)
- [ ] [67 · Teach electronics in a shared workshop](#workflow-67)

## Workflow checklists

<a id="workflow-01"></a>

### 01 · Showoff, an interactive tour of Lince

[![A successful visitor test in Showoff](../../crates/interface/workspaces/Showoff.sandbox/previews/visitor.png)](../../crates/interface/workspaces/Showoff.sandbox/README.md)

The capture shows the **successful replay**. Begin in darkness with a single request, lamp and visitor. All nine stops work inside one private copy. See the [original sketch](workspaces/sketches/Showoff.png).

1. **Find the failure.** Earth locates the front door. Village exposes the fixture. Commons traces streetlight L057 outside to its factory and arranges a compatible spare from a later lot.
2. **Repair it.** Matter tests the mounting bracket. Ailuros finds the misplaced jumper. Geist compares how the lamp reacts to the same approach.
3. **Try it again.** Studio makes the switch reusable. Motion sends the lynx past the porch. Desk closes the original request with the receipt and the passing test.

**Available.** Choose **Showoff workspace** in Laboratory or review [Showoff.sandbox](../../crates/interface/workspaces/Showoff.sandbox/README.md) in the Sand store. The same porch exercise works in either location. The Laboratory also includes the physics playground and sample Castles.

#### The porch light

Start with the light off. Try the first action and choose **Next stop**. **Take over** remembers the current stop. **Index** lets you jump to a different one. **Resume tour** returns with your edits. To start later in the story, choose **Load earlier steps**. The guide identifies the resulting practice state.

[Successful replay](../../crates/interface/workspaces/Showoff.sandbox/previews/visitor.png) · [Original concept](workspaces/sketches/Showoff.png) · [The nine presets](#shelf)

##### Find the failure

- [x] **Earth.** Save the location of the front door near Redenção. Visit the map and return to the door.
- [x] **Village.** Widen the opening. The first visit still leaves the porch dark. Shift the door and retry the approach.
- [x] **Commons.** Trace L057 to the Curitiba boards in the [industrial order](#commons). Confirm a transfer of one spare from TW80. Replay the receipt without taking a second board.

##### Make the repair

- [x] **Matter.** Compare two bracket orientations under the same load. Pick the lower deflection and attach the measured result to the work order.
- [x] **Ailuros.** Compare the porch wiring with the test board, move the misplaced jumper and check the voltage at the lamp. Restore the fault to prove the measurement follows the wire.
- [ ] **Geist.** Replay the same sensor approach with a controller enabled and disabled. Keep one rule. Check a second approach and verify that a stale reading cannot trigger it.

##### Test and share

- [x] **Studio.** Test two switches. Toggle the porch switch and verify the streetlight stays independent.
- [x] **Motion.** [Replay a visitor](../../crates/interface/cases/showoff-workspace-reopen.case), shift the path outside the sensor and try again. The repair status and lamp show the result with sound muted. A passing visit can play a single cue.
- [x] **Desk.** Close the repair with a successful visit, a receipt and a 15-minute log. Check the open repair count. Repeating the repair test after an input change requires fresh evidence.

#### Build the tour

- [x] Package **Showoff.sandbox**. Load the same tour from the [Laboratory button](../../crates/interface/cases/showoff-directions.case) and Store. Keep the [original scene](../../crates/interface/src/driver/showoff.rs) and its note, Time Castle, map, physics Area, shader mesh, sculpture, Domains and bracket room accessible from **Index → Open playground**.
- [ ] Package Showoff’s sample Records and assets. Try a [Practice Cell](../../crates/interface/src/practice.rs) for the examples so resetting them leaves personal data alone. Check the opening layout against the current 256-operation copy limit. Load deeper examples on demand.
- [ ] Give every feature family a short stop with one action, a visible result and a link to its full workspace. Offer [tour controls](../../crates/interface/src/driver/tour.rs) to take over, resume or return, with a reduced-motion option.

- [ ] Give each stop an independent bundled starting state for people who skip ahead. Label sample events separately from the learner’s own actions. Returning from an optional full workspace restores the selected object, time, edits and camera.
- [ ] Extend the [searchable index](../../crates/interface/cases/showoff-index.case) beyond the nine specialists to individual activities in the physics playground, shader and bracket room. Keep specialist imports optional.
- [x] [Open Commons from the tour](../../crates/interface/verification/workspaces/handoff.case), change the forecast and resume at the saved stop. [Restart Lince](../../crates/interface/verification/workspaces/handoff-reopen.case), replay the receipt, reset Showoff and check the other workspace still shows 40 lamps by day 12.
- [ ] Repeat with the network disabled and interrupt the transfer before confirmation. Resume twice and verify exactly one receipt.

<a id="workflow-02"></a>

### 02 · Earth — From the Observable Universe to a Millimetre

The [bundled preset](../../crates/interface/workspaces/Earth.sandbox/README.md) is available. See [Earth in Rust](#scale-native) for the native workspace, map streaming, world pins, physical interactions and portals.

- [x] [Package the preset and its assets](#scale-package). Review and import a fresh private copy that survives removal of the source.
- [ ] [Support local frames, working planes and optional grids](#scale-frames). Keep flat canvases working and space free of a universal floor.
- [ ] [Build the journey from the cosmic web to Redenção](#scale-journey). Walk into the house, use a Lince component and inspect a 1 mm mark on a 40 mm ball.
- [ ] [Navigate in either direction](#scale-navigation). Stop, turn, choose another destination and return to the exact view.
- [ ] [Preserve physical dimensions from 10²⁷ m to 10⁻³ m and below](#scale-precision). Refine visible detail within CPU and GPU budgets.
- [ ] [Test editing, undo, redo and reopening](#scale-edit). Repeat the trip after moving a parent frame and try a different universe.

Choose **Observable Universe** to start the guided tour in deep space. Find the Milky Way, turn aside to visit the Moon, then head for Porto Alegre. Walk from Redenção into a house, use a Lince control in the room and inspect a millimetre mark on a ball. Fly past the stars and come back to that same mark.

This expands the original Earth proposal, from orbit to the front door. Explore the destinations in any order in one editable Workspace. Related examples cover [building the house with Geist](#workflow-04) and [working inside a machine](#workflow-11).

<a id="scale-package"></a>

#### Build the portable preset

- [x] Ship [Earth.sandbox](../../crates/interface/workspaces/Earth.sandbox/README.md) with Lince. The [definition](../../crates/interface/workspaces/Earth.sandbox/Workspace.lingua) sits at the root of the package.
- [x] Ship the astronomy, geography, terrain, models, materials, inline land texture and sample Records inside the [definition](../../crates/interface/workspaces/Earth.sandbox/Workspace.lingua). Include a preview, units and [credits](../../crates/interface/workspaces/Earth.sandbox/README.md).
- [ ] Identify the source, units, date and coverage of each dataset. Mark illustrative geometry and the example home so people can distinguish them from surveyed features.
- [x] Review the package in the ordinary [Workspace importer](../../crates/interface/src/workspace/config/import.rs). Use **Create private copy** to import or cancel to return to the original canvas.
- [x] Give local objects and sample Records fresh identities. [Compare two imports](../../crates/nucleus/tests/space_workspace.rs) and verify parent links, destinations and the shared counter.
- [x] Keep the scene self-contained. Import from a folder, move the folder away, [relaunch](../../crates/interface/cases/scale-workspace-reopen.case) and find the saved millimetre view.
- [ ] List Earth in the [Workspace Store](#store) and link the [Showoff tour](#workflow-01) to its street and house when those entry points are available.

<a id="scale-frames"></a>

#### Give any Workspace a spatial environment

- [ ] Extend the [Workspace environment](../../crates/nucleus/src/canvas/declaration/environment.rs) so authors can choose an infinite plane, empty space, terrain, floating structures or any combination of bodies at planetary, stellar and larger scales.
- [ ] Preserve ordinary flat Workspaces, including canvas navigation, tiling, placement, selection and the optional editing grid. Allow a spatial Workspace to have no floor, no privileged bottom, no default planet and no universal up direction.
- [ ] Let an author place and rotate a working plane in any local frame. Use that frame for picking, dragging, snapping and measuring. Keep a tool attached to its chosen surface as the camera moves.
- [ ] Provide independent switches for the canvas grid, a local metric grid, geographic coordinates and astronomical reference planes. Hiding a grid must leave the geometry unchanged.
- [ ] Let the data define reference bodies, terrain, backgrounds, lighting, atmosphere, units and destinations. Keep names, locations, sample objects and routes out of generic engine behavior.

<a id="scale-journey"></a>

#### Populate one continuous space

- [ ] Represent the observable Universe at roughly 10²⁷ metres. Give the cosmic web depth and a selectable route through its structure to the Local Group and Milky Way.
- [ ] Place the Solar System in the Milky Way. Make the Sun, the planets, the Earth–Moon system, Earth and the Moon independently selectable. Let a traveler leave the route and approach from another direction.
- [ ] Model Earth as a complete three-dimensional [ellipsoid](../../crates/interface/src/globe_place.rs). Attach terrain to its surface. Remove any infinite plane beneath or through the planet, including invisible collision surfaces.
- [ ] Refine the view through South America, Brazil, Rio Grande do Sul and Porto Alegre to Parque Farroupilha (Redenção). Align the same geographic anchors across regional and street detail.
- [ ] Connect the park’s pedestrian paths to a street, a house and a walkable room. Keep the same front door selected from orbit down to the street and across the threshold as detail changes.
- [ ] Mount functional Lince components in the room. Bind a control to a sample Record, edit it from inside the room and verify that a second view shows the same change.
- [ ] Put a ball **40 mm in diameter** on a table. Add selectable features at **1 mm** and support closer inspection. Let the user measure the ball and an individual mark in local units.

<a id="scale-navigation"></a>

#### Navigate freely and return

- [x] Preserve the camera and selection within the [authored tour](../../crates/interface/src/workspace/space.rs). [Interrupt the descent](../../crates/interface/src/workspace/space/tests.rs), visit the Moon and return to the inlay.
- [ ] Support travel in both directions, smooth changes of speed, orbit, free flight and walking. Stop, turn around or choose a new destination at any moment, including during an approach.
- [ ] Derive local vertical from the current body and surface. Verify it in Porto Alegre and on the opposite side of the planet. Leave surface orientation behind when flying freely.
- [ ] Show a locally flat-looking street, then a curved horizon and the entire globe as the camera climbs. Blend daylight and atmosphere into stars and deep space with altitude. Check the return at a shallow angle.
- [x] Save the local camera against its frame. [Visit the Sun and return](../../crates/interface/cases/scale-workspace.case) to the inlay at 2.600 mm. Check the restored view and destination after a restart.

<a id="scale-precision"></a>

#### Preserve precision while limiting work

- [ ] Extend the existing [frame hierarchy](../../crates/world/src/scale/frame.rs) and [render units](../../crates/world/src/scale/unit.rs) across the full range from 10²⁷ m to 10⁻³ m and below. Test frame depth and unit conversion at both extremes.
- [ ] Keep authored positions and dimensions local to their parents. Use local origins, camera-relative rendering and adaptive numerical precision so the table and ball retain their dimensions even when their planet is an astronomical distance from the origin.
- [ ] Change rendering precision and clipping with the view. Keep physical dimensions fixed. Verify that picking, collision, measurement and drawing still agree while crossing frame boundaries.
- [ ] Select detail by [projected screen size](../../crates/world/src/scale/view.rs) and visible error. Avoid zoom thresholds tied to a particular planet, city, room or object.
- [ ] Keep coarse geometry visible while finer data arrives. Refine progressively, cancel stale work after a turn and release unused CPU and GPU resources within declared budgets.
- [ ] Compare repeated inward and outward trips with different viewport sizes and a wider empty universe. Record frame times, memory use, visible gaps and any jump in a tracked point as detail changes.

<a id="scale-edit"></a>

#### Edit and verify

- [ ] Move a wall, resize an opening, replace a model, add a component, reshape terrain and create a destination using normal Workspace tools. Undo and redo each edit, save and reopen.
- [ ] Make two copies from the same preset. Change one house, reopen both and verify that the second copy and source remain unchanged.
- [ ] Add a repeatable desktop test based on the existing [orbit-to-ball example](../../crates/interface/src/scale_route.rs). Use ordinary input to interrupt the descent, select the Moon, return to the room and remeasure the same ball and mark.
- [ ] Repeat the round trip after moving the parent frame. Compare the restored local camera and object coordinates with their saved values and check that the selected mark remains under the same pixel.
- [ ] Build a second scene from different data with two unfamiliar bodies, a floating structure and a tilted working plane. Verify navigation, editing and reopening without special cases in the engine.

<a id="scale-native"></a>

#### Earth in Rust · Shared controls, world pins and portals

[Desktop guide](../../crates/interface/workspaces/Earth.sandbox/README.md) · [Shared ground](../../crates/stage/src/stage/spatial/surface.rs) · [Transfer routes](../../crates/interface/src/workspace/space/journey.rs) · [Portals](../../crates/interface/src/workspace/space/portal.rs) · [Release probe](../../crates/stage/tests/gated_gpu/scale/earth_trip.rs)

**First visit.** Open Earth in 3D on foot at Stonehenge, facing the site with a nearby entrance to Square. Walk there and back, place a room, push its door and roll the ball. Fly to Porto Alegre and watch photography give way to mapped streets as you approach a block. Come back to the same door. Keep **Observable Universe** as a destination for the existing guided tour. On later visits restore the saved view.

[Browser demo](../facade/index.html) · [Controls and limits](../facade/README.md) · [Source credits](../facade/SOURCES.md) · [Interaction plan](../facade/PLAN.md) · [Browser checks](../facade/smoke.cjs)

The [Stage camera](../../crates/stage/src/stage/spatial/camera.rs) owns navigation. Earth contributes [geographic conversions](../../crates/interface/src/workspace/space/frame.rs), terrain and [map detail](../../crates/interface/src/workspace/space/earth.rs). Ordinary Sands use the same placement and edit tools in both views. The browser remains a visual reference. Open checks include scenarios that still need coverage beyond the native replays.

##### Make the world the workspace

- [ ] Extend [Environment](../../crates/nucleus/src/canvas/declaration/environment.rs) and [Space](../../crates/nucleus/src/canvas/declaration/space.rs) with a named spatial frame, arrival pose, surface sources, edit layers, anchors and entrances. Keep the seed locations in [Earth.sandbox](../../crates/interface/workspaces/Earth.sandbox/README.md). Let other workspaces use a plane, another body or open space.
- [x] Use the [same Stage camera](../../crates/stage/src/stage/spatial/camera.rs), coordinates, input, placement, editing, depth and picking for every workspace. Give Earth a curved ground surface. Project the same Sands from above in 2D. Dragging the planet must never uncover a flat desktop or move a rectangular map window. The grid belongs to Square.
- [ ] Connect Earth to the [frame hierarchy](../../crates/world/src/scale/frame.rs). Record body, coordinates, units, horizontal and vertical references and orientation. Use a local tangent frame for drawing, placement and physics. Rebase without moving an anchor, changing velocity or introducing a contact impulse. Test the date line, poles, a trip through space and the [millimetre mark](#scale-precision).
- [ ] Support a smooth sphere and a registered ellipsoid. The demo sphere has a radius of 6,371,008.8 m. Its Stonehenge origin is 51.1789° N, 1.8262° W. In a local frame X points east, Z south and Y up. Distinguish absolute elevation from clearance above the floor in every coordinate editor.

##### Shared movement and the Earth component

The [toolbar](../../crates/workspace/src/toolbar.rs) and [Stage input](../../crates/stage/src/input/camera3d.rs) are shared. The [Earth component](../../crates/interface/src/workspace/space/controls.rs) owns geographic settings and readings.

- [x] Preserve the bottom-left controls in their original order. Append Walk and Fly on the right in every 3D workspace and size the strip to fit.
- [x] Double-tap Space to switch Walk and Fly. Use Space to jump in Walk and hold it to rise in Fly. Double-tap forward for fast travel in either mode.
- [x] Reveal Earth settings, geographic destinations, height, coordinates, coverage and licenses from the top-right corner. Keep them inside the panel.
- [ ] Keep transitions interruptible. Stop held input on blur, editing and focus changes. Give keyboard users the same actions, including precise placement and a motion-free jump. Persist preferences independently of the shared scene.
- [ ] Give picking, camera collision, walking, physics and drawing the same surface revision. Sweep a moving body across steps, slopes, walls and thin obstacles. Handle a fast descent, a late higher or lower tile and a cold start without tunnelling, falling through a seam or launching a visitor.

##### Stream the map the camera can see

- [x] Ship a photographic globe and a small starting region. On pan, rotation, zoom, walking, flight, resize, field of view, resolution, layer change, mask edit or resume, recompute visible coverage. Include the last resting frame. A change of position at the same height must fetch newly visible detail.
- [ ] Use [projected error](../../crates/world/src/scale/view.rs), distance, viewing angle, viewport and source limits to select detail per patch. Reject off-screen patches and those beyond the horizon or useful visibility. Give the point under the pointer or gaze and the walkable foreground priority. Refine a distant hillside only when it contributes visible pixels.
- [ ] Save view distance and distance fog independently per visitor under Layers. Offer Auto and a ground radius from 500 m to 100 km across Walk, Fly and Orbit. Let Auto account for terrain elevation and camera clearance. Show the effective radius when an overhead view needs more coverage. Keep a coarse globe beyond it. Start with fog off. Compare the same street and mountain views at two ranges, then toggle fog without changing tile requests or revealing hidden labels.
- [ ] Track imagery, elevation and vector coverage independently by provider, data version, projection, layer and tile address. Deduplicate requests across patches. Reuse the best cached ancestor while children download, decode and upload. Replace coverage without a hole or a sudden switch from streets to photography. Redraw cached geometry as the view tightens beyond its source resolution.
- [ ] Bound concurrent requests, bytes per second, decode time, CPU memory, GPU uploads and disk. Cancel work after a turn or portal crossing. Reject stale completions. Retry temporary failures with backoff, honor rate limits and distinguish unavailable data from a slow transfer. Recheck the current view on reconnect.
- [ ] Show provider, visible detail, missing coverage and network state under Layers. Let each user choose local-only operation, permitted sources, metered access, maximum detail, cache size and saved regions. Explain which coordinates leave the device. Put credits and license links in the Earth component and check each provider’s display and redistribution terms. Clearing a tile cache must preserve authored objects and edits.
- [ ] In Walk and Fly, cull distant names, place symbols, notes, entrance labels and interaction targets. Test line of sight against terrain, buildings and closed doors. Check the extent of a street label as well as its centre. Recompute after camera motion, terrain refinement and door movement. Test a hidden marker from both sides of a ridge and from above it.

##### Compose real sources and edit the ground

- [ ] Merge [Floor editor effects](../../crates/interface/src/canvas_host/topology.rs), sampled terrain edits and new brushes into one surface. Confirm that a change under a road affects walking, picking, the route and ground-following items together, including after undo and restart.
- [ ] Configure City through the [theme tokens](../../crates/presentation-models/src/tokens.rs). Check roads, footprints, water, labels, routes and contrast in both the dashboard and Earth. Switching colours should fetch no tiles or rebuild geometry.
- [x] **Terrain** combines imagery and elevation. **City** draws mapped water, parks, blocks and streets, with independent controls for street names, building footprints, places and symbols. Draw vector roads, names and map symbols directly on the surface. Let the user select a style or transition automatically between them. Keep the same selection and camera while switching.
- [ ] Keep streets, footprints, measured heights and surveyed meshes distinct. Preserve height provenance, including estimates from floor counts. Leave missing buildings or heights unknown. Accept georeferenced local meshes or photogrammetry where available. Check datum, units, date and alignment. Offer control points for registration. Choose one collision surface per location and suppress duplicate terrain or roofs.
- [ ] Store ordered brush strokes as workspace data with geographic extent, radius, falloff, source or signed height and author. Paint City into Terrain or restore Terrain over City across tile edges. Mask labels too. Undo and redo a whole stroke, then clear the cache and reopen.
- [x] Keep untouched ground a thin collidable shell. Dig or raise it locally, refreshing rendering, collision, navigation and surface attachments together. Allocate volume only where [caves or overhangs](#workflow-09) require it.

##### Pin a house and let its contents move

A world pin fixes an object's pose in a named workspace frame. Ground following determines the height reference. A body's response to forces is a separate choice. A collection can contain fixed, jointed and free bodies.

| Object | Placement | Response |
| --- | --- | --- |
| Foundation and walls | Pin the root at a coordinate and orientation, optionally with a ground offset | Block contact and keep the pose under impacts. |
| Door | Attach the hinge to a frame on the jamb | Rotate only about its axis, with limits, damping and optional spring return. |
| Ball | Spawn in room coordinates and give it an independent body | Roll, collide, rebound, sleep and wake on contact. Let it leave through a usable opening. |
| Field note or entrance | Hold an absolute elevation or follow the selected surface with an offset | Stay selectable without receiving unintended impulses. Hide when occluded. |

- [ ] Expose pin, unpin, move, rotate and change of reference in Edit for ordinary components and assemblies. Preserve the world pose on attachment or detachment. A deliberate edit to the parent moves its fixtures. Specify what happens to loose occupants before relocating a whole assembly.
- [ ] Connect [fixed and dynamic bodies, anchors and revolute joints](../../crates/dynamics/src/jointed.rs) to the same local frames used for placement. Keep physical identities and joint state through visual LOD swaps. Reconcile a changed floor once for ground-following roots and flag an absolute pin buried by an edit.
- [ ] Push on the wall, pass through the door from either side and kick the ball. Measure the root pose, hinge limits and ball displacement. Repeat after changing terrain detail, sleeping and waking the simulation, saving, reopening and returning through a portal.

##### Cross an entrance exactly once

- [ ] Extend [Position Areas](../../crates/workspace/src/areas/navigation.rs) with stable destinations on another organ. Test distinct preview, entry and editing rights. A visitor must be able to cross a link without permission to change it.
- [ ] Configure reveal distance and destination extent independently. Render at most two levels through visible apertures. Stop cycles, keep the destination inactive during preview and clear every affected view on revocation.
- [ ] Author a visible trigger volume with a source pose, radius or shape, destination workspace, arrival frame, XYZ, orientation and optional reverse link. In normal mode name the target and show its coordinates. Permit walking into the volume, clicking its label or pressing F nearby. Let each end be edited independently.
- [ ] Use [Area crossings](../../crates/dynamics/src/triggers.rs) and swept tests so a fast visitor cannot skip a thin doorway. Require an exit before rearming at arrival. Ignore accidental crossings while placing or editing. Prevent loops on overlapping return pads.
- [ ] Resolve the target, check access and find safe ground before committing focus. Handle locked, missing, offline or obstructed destinations with the source intact. A link conveys no permissions. Confirm unfamiliar shared destinations.
- [ ] Hand over input and camera once. Suspend local drawing, map work, motion and timers in the old workspace. Keep authorized shared services independent of the local view. Manual switching resumes a saved view. A portal uses its authored arrival.
- [ ] Save anchors, links and edits with stable identities. Remap internal references when copying a pair. Test separate copies, linked deletion, undo, restart and concurrent edits with different access rights.

##### Native acceptance runs

The [desktop checks](../../.github/scripts/design-checks.sh) include [clock placement](../../crates/interface/cases/earth-placement.case), [editing and undo](../../crates/interface/cases/earth-edit.case), [flight controls](../../crates/interface/cases/earth-taps.case), [terrain and photo brush undo](../../crates/interface/cases/earth-brush.case), [orbital detail](../../crates/interface/cases/earth-orbit.case), [ordinary workspace parity](../../crates/interface/cases/earth-ordinary.case), [narrow controls](../../crates/interface/cases/earth-controls.case), [the portal](../../crates/interface/cases/scale-portal.case), [four Porto Alegre views](../../crates/interface/cases/earth-regions.case), [the tour](../../crates/interface/cases/scale-workspace.case) and [reopening](../../crates/interface/cases/scale-workspace-reopen.case). The [Earth tests](../../crates/interface/src/workspace/space/tests.rs) cover ground, brush and view behavior. The [map replay](../../crates/map/tests/earth_trip.rs) reports cold and warm decode costs independently of rendering.

| Run | Observable result |
| --- | --- |
| Cold start and round trip | Enter Stonehenge offline, cross into Square and return ten times. One camera runs. No held movement or stale downloads survive the handoff. |
| Porto Alegre at fixed zoom | Pan north from the sample to 30.0376° S, 51.1738° W. Newly visible streets replace the partial map without another wheel event. Reverse the pan and reuse cached data. |
| Wider view and descent | At 29.9851° S, 51.1589° W and 7.8 km clearance, try both layers. Zoom in to see finer streets and mapped footprints. Repeat on a narrow and a high-density display. |
| Slow or interrupted network | Hold back a child tile, return a temporary error and a rate limit, then turn away. Coarse coverage survives, irrelevant work stops and the last view refines when allowed. |
| Occlusion and contact | Walk behind a ridge, edit its height, look through a doorway and climb above the roof. Test label visibility and picking. Check that pushing the ball never displaces the building. |

Record poses, actions, coverage, request counts, frame times, peak memory and position tolerances. Compare alternative native implementations with the same runs before choosing the renderer, cache layout or scheduling algorithm.

<a id="workflow-03"></a>

### 03 · Electronics lab, from loose parts to a simulated circuit

- [x] Connect the lamp return to ground on the [Ailuros workbench](../../crates/interface/workspaces/Ailuros.sandbox/README.md) and pass a target across the sensor.
- [x] Probe the switching threshold, move the jumper back to the spare row and find the fault from the [scope trace](../../crates/interface/workspaces/Ailuros.sandbox/previews/open-return.png).

[Back to the workflow index](#workflow-index) · [Shelf](#shelf)

<a id="workflow-04"></a>

### 04 · Model a 3D house with Geist inside

- [ ] Draw a [floor plan](../../crates/interface/src/driver/structure.rs), cut doors and windows and let [Fiote furnish a room](../../crates/interface/src/driver/furnish_room.rs).
- [ ] Walk in and see [Geist](../../crates/laboratory/src/geist/site/project/tests/journey.rs) respond through the lamp and pendulum clock.
- [ ] Replay the visit with Geist off and find the first difference.

<a id="workflow-05"></a>

### 05 · Turn photographs into a walkable room

- [ ] Reconstruct a [stereo photo set](../../crates/interface/src/photo_reconstruction.rs), align the mesh to measured points and fill gaps in the floor.
- [ ] Check a doorway against a separate measurement, then walk through it.

<a id="workflow-06"></a>

### 06 · Watch a room change through its cameras

- [ ] Ask Fiote to spot a chair moving in a recorded feed.
- [ ] Accept just that [change in geometry](../../crates/interface/src/depth_changes.rs).
- [ ] Refresh the room and check that your hand-built shelf survives.

<a id="workflow-07"></a>

### 07 · Plan a home on a wooded hillside

- [ ] Inspect sun and runoff on surveyed terrain and mark trees to keep.
- [ ] Compare [building sites](../../crates/laboratory/src/geist/site.rs) by earth moved and timber used.
- [ ] Follow a tree into a beam and its offcut.

<a id="workflow-08"></a>

### 08 · Cross a valley by road and bridge

- [ ] Compare cut, fill and settlement along two routes.
- [ ] Choose [bridge supports](../../crates/laboratory/src/geist/scenarios/bridge.rs) from stock, remove one in simulation and replay a truck crossing.

<a id="workflow-09"></a>

### 09 · Carve a cave that stays walkable

- [ ] Dig under an overhang, shave the clay beneath a resting stone and watch it settle.
- [ ] Simplify the [cave](../../crates/interface/src/driver/cave.rs), reopen it and walk the protected passage again.

<a id="workflow-10"></a>

### 10 · Take a shared city offline

- [ ] Join a [hosted visit](../../crates/interface/src/hosted_visit.rs) from two devices, follow a friend to a landmark and take an authorized district offline.
- [ ] Revisit it, edit one storefront and review a newer street layer without losing the edit.

<a id="workflow-11"></a>

### 11 · Step inside a machine

- [ ] [Travel from a room to a bracket to a screw](../../crates/interface/src/driver/scale_entry.rs).
- [ ] Steer it into place from [its own viewpoint](../../crates/interface/src/driver/possess.rs), back out and decide whether to keep the move.

[Back to the workflow index](#workflow-index) · [Shelf](#shelf)

<a id="workflow-12"></a>

### 12 · From pencil sketch to working hatch

- [ ] Constrain a sketch, build a solid and [bind hatch travel](../../crates/interface/src/driver/bound_hatch.rs) to its opening.
- [ ] Change one dimension and check the section, clearance, end stops and parts count against the rebuilt assembly.

<a id="workflow-13"></a>

### 13 · Fold a case around a board

- [ ] Fit a board, connectors and fasteners into a sheet-metal enclosure.
- [x] Unfold the [flat pattern](../../crates/interface/src/driver/sheet_pattern.rs), change the inside radius and refold the cover.
- [x] Catch a blocked J2 connector before issuing a repair kit with the [dimensioned cover length](../../crates/interface/src/driver/ailuros_project/workshop/cover.rs).

<a id="workflow-14"></a>

### 14 · Make a component from a datasheet

- [ ] Draw a [symbol and footprint](../../crates/interface/cases/ailuros-new-component.case), map pins to pads and give the part a behavior.
- [ ] Test it against a fresh measurement, update the library and inspect which local edits survive.

<a id="workflow-15"></a>

### 15 · From breadboard to PCB fabrication

- [ ] Turn the prototype into a KiCad schematic, route a board and [compare copper with the nets](../../crates/interface/cases/ailuros-board-routing.case).
- [x] Repair an open and a short before [exporting the fabrication files](../../crates/interface/src/driver/ailuros_project/workshop/handoff.rs).

<a id="workflow-16"></a>

### 16 · Write firmware and watch the pins

- [ ] Edit a blink program in the IDE, reload it on a [simulated microcontroller](../../crates/interface/src/driver/firmware_mcu.rs) and decode a bus transaction alongside the scope trace.
- [ ] Swap two pin assignments and trace the failure back to the source.

<a id="workflow-17"></a>

### 17 · Listen to an electronic filter

- [ ] Play a recording through two [editable filters](../../crates/interface/src/driver/filter_bench.rs).
- [ ] Sweep the cutoff, compare what you hear with the spectrum and bypass both filters to hear the original take.

<a id="workflow-18"></a>

### 18 · Find the missing radio signal

- [ ] Sweep a [two-port network](../../crates/interface/src/driver/panel/rf_ports.rs), compare transmitted and reflected signals and inspect the field inside a coaxial cable.
- [ ] Change the impedance and locate the biggest mismatch.

<a id="workflow-19"></a>

### 19 · A room of 256 blinking lamps

- [ ] Switch between circuit simulation and timers for [256 copies of one design](../../crates/interface/cases/ailuros-blink-room.case).
- [ ] Cut power to lamp 17.
- [ ] Check that the other 255 keep time. Zoom in and probe one.

<a id="workflow-20"></a>

### 20 · Follow a bit through a processor

- [ ] Write a clocked logic block and watch a value travel from memory to a register.
- [ ] Flip a bit and find the first instruction where two [processor traces](../../crates/interface/cases/ailuros-logic-workbench.case) disagree.

<a id="workflow-21"></a>

### 21 · Drive a motor until it heats up

- [ ] Couple a winding, shaft, flywheel and thermal model on the [same clock](../../crates/interface/cases/ailuros-coupled.case).
- [ ] Increase the load, follow current into heat and compare the speed and energy balance with a simpler model.

<a id="workflow-22"></a>

### 22 · Steer a two-wheel robot

- [ ] Drive a [virtual pair of pods](../../crates/ailuros-project/src/motion.rs) around a marked course.
- [x] Compare wheel odometry with the body path, delay the sensor and inspect the stop in the [rover replay](../../crates/interface/workspaces/Ailuros.sandbox/previews/rover.png).

<a id="workflow-23"></a>

### 23 · Build a machine another workshop can repair

- [ ] Package a modular Ailuros design with parts and tests. [Reopen it as a second builder](../../crates/interface/cases/ailuros-independent-handoff.case), replace a module and check which services still run offline and which tests need repeating.
- [ ] Qualify a replacement driver for the [Commons assembly line](#commons-factory). Hand off the part revision, drawing, pinout and test result. Try a cheaper part that fits the enclosure but fails the electrical check.

[Back to the workflow index](#workflow-index) · [Shelf](#shelf)

<a id="workflow-24"></a>

### 24 · Teach Geist to swing a pendulum

Open [Geist.sandbox](../../crates/interface/workspaces/Geist.sandbox/README.md) from the Sand store, create a private copy and choose **Try rule**. Use **Record teacher → Fit one epoch → Test both**. Try +45° and −45° before you decide which controller to keep.

- [x] Record a demonstration and [train a controller](../../crates/interface/cases/geist-workspace.case).
- [x] Compare it with a hand-written rule at unfamiliar starting angles, keep the better controller on the joint and undo the change.

<a id="workflow-25"></a>

### 25 · Can a chair catch itself?

In [Geist.sandbox](../../crates/interface/workspaces/Geist.sandbox/README.md), choose **Chair → Push chair**. Pick a floor and force, then use **Next result** to change the design under the same load.

- [x] Push the same [chair](../../crates/laboratory/src/geist/scenarios/chair.rs) on timber and tile.
- [x] Compare wider feet, a counterforce and moving ballast.
- [x] Replay a harder push and see which design slips or tips first.

<a id="workflow-26"></a>

### 26 · Keep a clock running in a gust

In [Geist.sandbox](../../crates/interface/workspaces/Geist.sandbox/README.md), choose **Clock → Run clock**. Use **Compare gusts → Reversed gust** and **Next result** to compare stabilization, passive redesign and combined control.

- [x] Put two pendulums in the [same wind](../../crates/laboratory/src/geist/wind.rs).
- [x] Let Geist control one and redesign the other.
- [x] Reverse the gust and compare drift, energy and interventions.

<a id="workflow-27"></a>

### 27 · Pump now or wait for rain?

In [Geist.sandbox](../../crates/interface/workspaces/Geist.sandbox/README.md), choose **Tank → Run tank**. Compare the water levels at 60 seconds using **Committed rain** and **Withhold rain**.

- [x] Give Geist the same [water tank](../../crates/laboratory/src/geist/scenarios.rs) on wet and dry days.
- [x] Compare pumping, waiting and reconsidering.
- [x] Identify the observation that changed the decision and measure how much pumping it saved.

<a id="workflow-28"></a>

### 28 · Ring one bell without touching its neighbor

In [Geist.sandbox](../../crates/interface/workspaces/Geist.sandbox/README.md), choose **Bell → Plan bell**. Play the motion and compare the strike with **Late start outcome**.

- [x] Have Geist [compare possible pushes](../../crates/laboratory/src/geist/learning/predict/bell.rs), then count strikes and check clearance.
- [x] Start too late and see why the controller abstains.

[Back to the workflow index](#workflow-index) · [Shelf](#shelf)

<a id="workflow-29"></a>

### 29 · From a crystal cell to a bending beam

- [ ] Change a crystal’s spacing and orientation, derive density and [directional stiffness](../../crates/interface/src/driver/crystal_tensor.rs), then apply the material to a beam.
- [ ] Rotate it under the same load and compare deflection.

<a id="workflow-30"></a>

### 30 · Heat, bend and break a sample

- [ ] Stack laminate layers, run a [heating cycle](../../crates/interface/src/driver/heat_history.rs) and load a coupon.
- [ ] Compare expansion, relaxation after release and the point at which the layers start to separate.
- [ ] Replay with the layer order reversed.

<a id="workflow-31"></a>

### 31 · From an atom to a moving molecule

- [ ] Inspect a hydrogen orbital, relax a small molecule and play its motion.
- [ ] Open a [protein structure](../../crates/interface/src/driver/study.rs) and compare predicted motion with the variation recorded in the file.

<a id="workflow-32"></a>

### 32 · Design a quieter air duct

- [ ] Change a channel’s width, inspect [flow](../../crates/interface/src/driver/laminar_channel.rs) and sweep the [acoustic response](../../crates/interface/src/driver/acoustic_duct.rs).
- [ ] Compare two designs at the same flow rate and find where the loudest resonance moved.

<a id="workflow-33"></a>

### 33 · Where did the molecules go?

- [ ] Follow a [reaction over time](../../crates/interface/src/robertson.rs), vary temperature in an [equilibrium study](../../crates/laboratory/src/oxygen_equilibrium.rs) and move a tracer between two phases.
- [ ] Check the material balance in each experiment.

<a id="workflow-34"></a>

### 34 · Trace radiation, decay and heat

- [ ] Vary the depth of [water in a photon simulation](../../crates/interface/src/driver/water_photons.rs) and the elapsed time in decay and heat studies.
- [ ] Predict which curves will move and compare each with its reference.

<a id="workflow-35"></a>

### 35 · Change a planet’s orbit

- [ ] Pick a date, [locate a planet](../../crates/interface/src/driver/planet_position.rs) and fast-forward a [two-body orbit](../../crates/interface/src/driver/orbit.rs).
- [ ] Change the starting velocity, overlay both paths and rewind to the same instant to compare them.

[Back to the workflow index](#workflow-index) · [Shelf](#shelf)

<a id="workflow-36"></a>

### 36 · Bring the winter lynx to life

- [ ] Turn the [lynx](../../crates/interface/src/lynx.rs) in the light to see the coat change color.
- [ ] Slow down a walk, paw strike and jump.
- [ ] Check the paws against the floor as the camera pulls back.

<a id="workflow-37"></a>

### 37 · Rig a character and walk in its shoes

- [ ] Pose a skeleton, [bind the skin](../../crates/interface/src/driver/rig.rs), repair a bad elbow weight and blend idle into walking.
- [ ] Add a garment and moving strands, then switch between first-person movement and an observer’s view.

<a id="workflow-38"></a>

### 38 · Compare a human arm with a crane

- [ ] Follow the [3D Shoulder Trail](../../crates/interface/src/driver/anatomy_reference/local.rs), mark a muscle and pose both arms to reach the same target.
- [ ] Replay a measured reach and compare joint loads with a simulated motion.

<a id="workflow-39"></a>

### 39 · Grow a garden from a handful of cells

- [ ] Paint one seed in the [automata garden](../../crates/interface/src/driver/garden.rs).
- [ ] Run two species beside a Life-like rule, pause at the first divergence and replay both from the original seed.

<a id="workflow-40"></a>

### 40 · Paint a sculpture with light and sound

- [ ] Animate a drawn motif on a mesh with a [WGSL shader](../../crates/spaces/src/shader.rs).
- [ ] Map a recording to its color, walk through an Area to change the mix and recover from a broken shader edit.

<a id="workflow-41"></a>

### 41 · Build a gravity playground

- [ ] Run two Areas with different forces and clocks.
- [ ] Drop objects across a boundary, let a second viewer nudge one and [scrub the recording](../../crates/interface/src/driver/panel/motion_replay.rs) with the simulation paused.

<a id="workflow-42"></a>

### 42 · Open a walk-in arcade

- [ ] Mount Catwalk, [Kamalie](../../crates/interface/src/driver/kamalie.rs) and Freedoom in a room.
- [ ] Walk up to a game, take control and step away.
- [ ] Check that the next keystroke moves the player or the camera exactly once.

[Back to the workflow index](#workflow-index) · [Shelf](#shelf)

<a id="workflow-43"></a>

### 43 · Turn a desk into a 3D studio

- [ ] Tile a terminal, document and Park application beside native Sands.
- [ ] Pin a control, [mount a panel on a wall](../../crates/interface/src/driver/mounted_panel.rs) and work inside the room.
- [ ] Return to the flat desk with your place intact.

<a id="workflow-44"></a>

### 44 · Project Lince onto a real table

- [ ] Calibrate a [projector surface](../../crates/interface/src/canvas_host/physical.rs), use Hand Camera to drag a card and draw around it.
- [ ] Cover the camera mid-drag and check that the card releases.

<a id="workflow-45"></a>

### 45 · Ask Fiote to build an app on the canvas

- [ ] Start with the [editable shopping list](../../crates/interface/cases/fiote-shopping.case).
- [ ] Change an item yourself while Fiote rewires another button.
- [ ] Save the result as a Castle, place two copies and check that each works independently offline.

<a id="workflow-46"></a>

### 46 · Fix a bug with two Fiotes

- [ ] Open a sample project in Explorer and the IDE.
- [ ] Review one Fiote’s edit, run a terminal check and hand the result to another Fiote.
- [ ] Revoke folder access and inspect the [thread history](../../crates/interface/cases/fiote-history.case).

<a id="workflow-47"></a>

### 47 · Design a Castle and share it

- [ ] Start with the [design system](../../crates/interface/src/driver/panel/design_system.rs), combine text, controls and events, then test narrow and large layouts across themes.
- [ ] Publish a version to a contact and update it while preserving their local choices.

<a id="workflow-48"></a>

### 48 · Edit a workspace as a document

- [ ] Start with the [Reading desk](../../crates/nucleus/examples/Workspace.lingua).
- [ ] Move a note on the canvas and change its theme in Lingua.
- [ ] Merge independent edits, resolve a deliberate conflict and reopen a copy whose Notes button still controls its own note.

[Back to the workflow index](#workflow-index) · [Shelf](#shelf)

<a id="workflow-49"></a>

### 49 · Explore a live graph in Relation Sand

- [ ] Pin a Protein, pull a Record through the [graph](../../crates/interface/src/records.rs) and follow a link.
- [ ] Change an Assertion and watch the graph, query results and pinned reader update together.

<a id="workflow-50"></a>

### 50 · Turn a reading trail into a course

- [ ] Open [Instinct](../../crates/instinct/src/reader.rs) beside a PDF or EPUB.
- [ ] Collect [offline sources](../../crates/engine/tests/knowledge_sources.rs) and build a Trail with a checklist and assessment.
- [ ] Correct an answer, watch mastery change and resume at the same page.

<a id="workflow-51"></a>

### 51 · Share one map in several languages

- [ ] Give the same places English, Portuguese and Ithkuil terms in [Ontology](../../crates/boards/tests/ontology.rs).
- [ ] Switch languages and verify that a [nearby search](../../crates/engine/tests/vocabulary_location.rs) still selects the same Records, including two places with identical names.

<a id="workflow-52"></a>

### 52 · Run a project from one set of Records

- [ ] Follow one task through Todo, Kanban, Calendar and Time Castle.
- [ ] Move it into a [reviewed Area](../../crates/engine/tests/area_transition.rs) and finish it.
- [ ] Undo the layout and check which Facts remain.

<a id="workflow-53"></a>

### 53 · Build a daily rhythm with Karma

- [ ] Turn a [habit](../../crates/engine/tests/karma_habits.rs) into a recurring Need.
- [ ] Set its Frequency, preview the next reminder, complete it from a button and advance across midnight.
- [ ] Check the history for missed or duplicate runs after reconnecting.

<a id="workflow-54"></a>

### 54 · Plan dinner from garden to grocery list

- [ ] Compare meals, prices and stock in [Demeter](../../crates/interface/src/demeter.rs).
- [ ] Schedule production and generate the missing purchases.
- [ ] Ask Fiote to revise the list after a price change while keeping items already checked off.

<a id="workflow-55"></a>

### 55 · Build a sensor dashboard that acts

- [ ] Feed a recorded device Signal into a gauge and a Karma rule.
- [ ] Cross the threshold, inspect [Geist’s proposed action](../../crates/engine/tests/karma_geist.rs) and accept or decline it.
- [ ] Disconnect the source and watch the stale reading stop driving the control.

[Back to the workflow index](#workflow-index) · [Shelf](#shelf)

<a id="workflow-56"></a>

### 56 · Find someone who can meet a Need

- [ ] Ask for timber, [match offers](../../crates/engine/src/trust_analysis/matching.rs) across different units, dates and distances, and follow the trust evidence behind a match.
- [ ] Agree on a Transfer and trace a partial delivery into inventory.

<a id="workflow-57"></a>

### 57 · Run a neighborhood tool library

- [ ] Reserve the same drill for two neighbors, resolve the overlap and [lend it out](../../crates/engine/tests/transfer_loans.rs).
- [ ] Propose an extension and return it from an offline device.
- [ ] Check that stock comes back exactly once.

<a id="workflow-58"></a>

### 58 · Share a ride across town

- [ ] Map a pickup and offer one seat on [two legs of a journey](../../crates/engine/tests/transport_journey.rs).
- [ ] Project the [same Protein journey](../../crates/interface/workspaces/Earth.sandbox/README.md#show-a-delivery) in the Transfer Sand, on Earth's streets or both. Exercise ordered stops, missing legs, approximate places, routed geometry and a live marker with two viewers who have different permissions.
- [ ] Book the seat for the next rider as the first gets out. Check when location sharing ends for each rider.

<a id="workflow-59"></a>

### 59 · Ask the neighborhood, then the world

- [ ] Publish an offer to selected contacts, try [discovery through a mutual contact](../../crates/engine/tests/social_ask.rs) and compare it with a public post.
- [ ] Withdraw the offer and check what each audience can still find.

<a id="workflow-60"></a>

### 60 · Hold a design review with Fiote on the call

- [ ] Share a screen with a contact and invite [Fiote](../../crates/cell-services/src/fiote/voice.rs) to join.
- [ ] Turn an agreed change into a task, end the call and inspect what the next participant receives.

<a id="workflow-61"></a>

### 61 · Edit the same workspace from two desks

- [ ] [Pair two Cells](../../crates/sync/src/organ/pairing.rs), invite a viewer and an editor and follow their pointers.
- [ ] Merge independent edits, resolve conflicting moves and revoke access while a client is offline.

<a id="workflow-62"></a>

### 62 · Take your work from laptop to desktop

- [ ] Sync a Lingua folder, attachments and a saved layout.
- [ ] Edit the same note offline on both machines, reconcile the conflict and [recover the workspace](../../crates/interface/src/workspace/config/import.rs) from a backup on a fresh Cell.

<a id="workflow-63"></a>

### 63 · Rehearse a month in a small economy

- [ ] Seed [simulated Cells](../../crates/simulation/src/fixtures/transfer.rs) with Needs, donations, trades, loans and recurring work.
- [ ] Interrupt the network for a week, reconnect and compare balances and Karma runs against an uninterrupted replay.
- [ ] Start with the [Commons streetlight order](#commons). Rehearse the delays across suppliers, the factory and the city, then add the neighborhood cases one at a time. Reconcile a partial receipt before replaying a whole month.

[Back to the workflow index](#workflow-index) · [Shelf](#shelf)

<a id="workflow-64"></a>

### 64 · Ask Fiote for a village and rebuild just the watermill

- [ ] Put a [village square](../../crates/interface/src/driver/scene_candidate.rs) on an invented planet.
- [ ] Move a house uphill and reshape the river.
- [ ] Have Fiote refit only the mill and Geist drive its wheel.
- [ ] Check that the house stays put.

<a id="workflow-65"></a>

### 65 · Run a construction site from the 3D model

- [ ] Import a building and [linked issue](../../crates/interface/src/driver/building_exchange.rs).
- [ ] Turn quantities into draft work and assign crews.
- [ ] Delay a shipment and [scrub the future](../../crates/interface/src/driver/scenario_scene.rs) to see which rooms stall.
- [ ] Discard the scenario and check the ledger.

<a id="workflow-66"></a>

### 66 · Run a community greenhouse

- [ ] Place beds using [sun and runoff](../../crates/interface/src/driver/sun_water.rs) and connect the rain tank to a simulated controller.
- [ ] Miss a watering cycle, revise the harvest estimate in Demeter and match the shortfall with a neighbor’s offer.

<a id="workflow-67"></a>

### 67 · Teach electronics in a shared workshop

- [ ] Turn the electronics bench into a [Trail](Lince.lingua#r_Q46Z5FZHZFACPNSNPJP2GEDC1D).
- [ ] Demonstrate a fault, let students repair it in private copies and have one publish a new challenge.
- [ ] Ask a classmate to reproduce the new fault using only the published workspace.

[Back to the workflow index](#workflow-index) · [Shelf](#shelf)
