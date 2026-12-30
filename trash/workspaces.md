# Lince workspaces

Start with Showoff. Each stop gives you something to try and a link to a workspace where you can change the example, break it and keep your own version.

The numbered tasks are proposals. Links point to existing code and examples behind them. Use the numbers to pick, merge or split ideas during review. The [Workspace Store checklist](#build-the-workspace-store) follows the list.

## Workspace candidates

### Start here

- [ ] **01 · Showoff, an interactive tour of Lince** — Start in [Laboratory’s Showoff](../crates/interface/src/driver/showoff.rs). Set the pebbles in motion, then follow a repair request from the globe to a house to a faulty porch light. Fix the circuit and watch the light come on when a visitor arrives.
- [ ] **02 · Earth, from orbit to the front door** — Zoom from the [globe](../crates/interface/src/globe_place.rs) through a city to street level. Walk into a house and fly back out. Keep the same doorway selected across scales in one detailed offline neighborhood.
- [ ] **03 · Electronics lab, from loose parts to a simulated circuit** — Wire a sensor to a lamp on the [Ailuros bench](../crates/interface/cases/ailuros-native-bench.case). Probe the switching threshold, move a jumper to the wrong rail and find the fault from the trace.
- [ ] **04 · Model a 3D house with Geist inside** — Draw a [floor plan](../crates/interface/src/driver/structure.rs), cut doors and windows and let [Fiote furnish a room](../crates/interface/src/driver/furnish_room.rs). Walk in and see [Geist](../crates/laboratory/src/geist/site/project/tests/journey.rs) respond through the lamp and pendulum clock. Replay the visit with Geist off and find the first difference.

### Places to build and explore

- [ ] **05 · Turn photographs into a walkable room** — Reconstruct a [stereo photo set](../crates/interface/src/photo_reconstruction.rs), align the mesh to measured points and fill gaps in the floor. Check a doorway against a separate measurement, then walk through it.
- [ ] **06 · Watch a room change through its cameras** — Ask Fiote to spot a chair moving in a recorded feed. Accept just that [change in geometry](../crates/interface/src/depth_changes.rs). Refresh the room and check that your hand-built shelf survives.
- [ ] **07 · Plan a home on a wooded hillside** — Inspect sun and runoff on surveyed terrain and mark trees to keep. Compare [building sites](../crates/laboratory/src/geist/site.rs) by earth moved and timber used. Follow a tree into a beam and its offcut.
- [ ] **08 · Cross a valley by road and bridge** — Compare cut, fill and settlement along two routes. Choose [bridge supports](../crates/laboratory/src/geist/scenarios/bridge.rs) from stock, remove one in simulation and replay a truck crossing.
- [ ] **09 · Carve a cave that stays walkable** — Dig under an overhang, shave the clay beneath a resting stone and watch it settle. Simplify the [cave](../crates/interface/src/driver/cave.rs), reopen it and walk the protected passage again.
- [ ] **10 · Take a shared city offline** — Join a [hosted visit](../crates/interface/src/hosted_visit.rs) from two devices, follow a friend to a landmark and take an authorized district offline. Revisit it, edit one storefront and review a newer street layer without losing the edit.
- [ ] **11 · Step inside a machine** — [Travel from a room to a bracket to a screw](../crates/interface/src/driver/scale_entry.rs). Steer it into place from [its own viewpoint](../crates/interface/src/driver/possess.rs), back out and decide whether to keep the move.

### Ailuros, machines and electronics

- [ ] **12 · From pencil sketch to working hatch** — Constrain a sketch, build a solid and [bind hatch travel](../crates/interface/src/driver/bound_hatch.rs) to its opening. Change one dimension and check the section, clearance, end stops and parts count against the rebuilt assembly.
- [ ] **13 · Fold a case around a board** — Fit a board, connectors and fasteners into a sheet-metal enclosure. Unfold the [flat pattern](../crates/interface/src/driver/sheet_pattern.rs), change a bend and refold. Catch the blocked connector before issuing a dimensioned shop drawing.
- [ ] **14 · Make a component from a datasheet** — Draw a [symbol and footprint](../crates/interface/cases/ailuros-new-component.case), map pins to pads and give the part a behavior. Test it against a fresh measurement, update the library and inspect which local edits survive.
- [ ] **15 · From breadboard to PCB fabrication** — Turn the prototype into a KiCad schematic, route a board and [compare copper with the nets](../crates/interface/cases/ailuros-board-routing.case). Repair an open and a short before exporting the fabrication files.
- [ ] **16 · Write firmware and watch the pins** — Edit a blink program in the IDE, reload it on a [simulated microcontroller](../crates/interface/src/driver/firmware_mcu.rs) and decode a bus transaction alongside the scope trace. Swap two pin assignments and trace the failure back to the source.
- [ ] **17 · Listen to an electronic filter** — Play a recording through two [editable filters](../crates/interface/src/driver/filter_bench.rs). Sweep the cutoff, compare what you hear with the spectrum and bypass both filters to hear the original take.
- [ ] **18 · Find the missing radio signal** — Sweep a [two-port network](../crates/interface/src/driver/panel/rf_ports.rs), compare transmitted and reflected signals and inspect the field inside a coaxial cable. Change the impedance and locate the biggest mismatch.
- [ ] **19 · A room of 256 blinking lamps** — Switch between circuit simulation and timers for [256 copies of one design](../crates/interface/cases/ailuros-blink-room.case). Cut power to lamp 17. Do the other 255 keep time? Zoom in and probe one.
- [ ] **20 · Follow a bit through a processor** — Write a clocked logic block and watch a value travel from memory to a register. Flip a bit and find the first instruction where two [processor traces](../crates/interface/cases/ailuros-logic-workbench.case) disagree.
- [ ] **21 · Drive a motor until it heats up** — Couple a winding, shaft, flywheel and thermal model on the [same clock](../crates/interface/cases/ailuros-coupled.case). Increase the load, follow current into heat and compare the speed and energy balance with a simpler model.
- [ ] **22 · Steer a two-wheel robot** — Drive a [virtual pair of pods](../crates/ailuros-project/src/motion.rs) around a marked course. Compare the requested path with wheel odometry, delay a sensor reading and inspect the stop in the replay.
- [ ] **23 · Build a machine another workshop can repair** — Package a modular Ailuros design with parts and tests. [Reopen it as a second builder](../crates/interface/cases/ailuros-independent-handoff.case), replace a module and check which services still run offline and which tests need repeating.

### Geist, behavior and control

- [ ] **24 · Teach Geist to swing a pendulum** — Record a demonstration and [train a controller](../crates/interface/cases/geist-models.case). Compare it with a hand-written rule at unfamiliar starting angles, keep the better controller on the joint and undo the change.
- [ ] **25 · Can a chair catch itself?** — Push the same [chair](../crates/laboratory/src/geist/scenarios/chair.rs) on timber and tile. Compare wider feet, a counterforce and moving ballast. Replay a harder push and see which design slips or tips first.
- [ ] **26 · Keep a clock running in a gust** — Put two pendulums in the [same wind](../crates/laboratory/src/geist/wind.rs). Let Geist control one and redesign the other. Reverse the gust and compare drift, energy and interventions.
- [ ] **27 · Pump now or wait for rain?** — Give Geist the same [water tank](../crates/laboratory/src/geist/scenarios.rs) on wet and dry days. Compare pumping, waiting and reconsidering. Which observation changed the decision and how much pumping did it save?
- [ ] **28 · Ring one bell without touching its neighbor** — Have Geist [compare possible pushes](../crates/laboratory/src/geist/learning/predict/bell.rs), then count strikes and check clearance. Start too late and see why the controller abstains.

### Science you can explore

- [ ] **29 · From a crystal cell to a bending beam** — Change a crystal’s spacing and orientation, derive density and [directional stiffness](../crates/interface/src/driver/crystal_tensor.rs), then apply the material to a beam. Rotate it under the same load and compare deflection.
- [ ] **30 · Heat, bend and break a sample** — Stack laminate layers, run a [heating cycle](../crates/interface/src/driver/heat_history.rs) and load a coupon. Compare expansion, relaxation after release and the point at which the layers start to separate. Replay with the layer order reversed.
- [ ] **31 · From an atom to a moving molecule** — Inspect a hydrogen orbital, relax a small molecule and play its motion. Open a [protein structure](../crates/interface/src/driver/study.rs) and compare predicted motion with the variation recorded in the file.
- [ ] **32 · Design a quieter air duct** — Change a channel’s width, inspect [flow](../crates/interface/src/driver/laminar_channel.rs) and sweep the [acoustic response](../crates/interface/src/driver/acoustic_duct.rs). Compare two designs at the same flow rate and find where the loudest resonance moved.
- [ ] **33 · Where did the molecules go?** — Follow a [reaction over time](../crates/interface/src/robertson.rs), vary temperature in an [equilibrium study](../crates/laboratory/src/oxygen_equilibrium.rs) and move a tracer between two phases. Check the material balance in each experiment.
- [ ] **34 · Trace radiation, decay and heat** — Vary the depth of [water in a photon simulation](../crates/interface/src/driver/water_photons.rs) and the elapsed time in decay and heat studies. Predict which curves will move and compare each with its reference.
- [ ] **35 · Change a planet’s orbit** — Pick a date, [locate a planet](../crates/interface/src/driver/planet_position.rs) and fast-forward a [two-body orbit](../crates/interface/src/driver/orbit.rs). Change the starting velocity, overlay both paths and rewind to the same instant to compare them.

### Movement, art and play

- [ ] **36 · Bring the winter lynx to life** — Turn the [lynx](../crates/interface/src/lynx.rs) in the light to see the coat change color. Slow down a walk, paw strike and jump. Check the paws against the floor as the camera pulls back.
- [ ] **37 · Rig a character and walk in its shoes** — Pose a skeleton, [bind the skin](../crates/interface/src/driver/rig.rs), repair a bad elbow weight and blend idle into walking. Add a garment and moving strands, then switch between first-person movement and an observer’s view.
- [ ] **38 · Compare a human arm with a crane** — Follow the [3D Shoulder Trail](../crates/interface/src/driver/anatomy_reference/local.rs), mark a muscle and pose both arms to reach the same target. Replay a measured reach and compare joint loads with a simulated motion.
- [ ] **39 · Grow a garden from a handful of cells** — Paint one seed in the [automata garden](../crates/interface/src/driver/garden.rs). Run two species beside a Life-like rule, pause at the first divergence and replay both from the original seed.
- [ ] **40 · Paint a sculpture with light and sound** — Animate a drawn motif on a mesh with a [WGSL shader](../crates/spaces/src/shader.rs). Map a recording to its color, walk through an Area to change the mix and recover from a broken shader edit.
- [ ] **41 · Build a gravity playground** — Run two Areas with different forces and clocks. Drop objects across a boundary, let a second viewer nudge one and [scrub the recording](../crates/interface/src/driver/panel/motion_replay.rs) with the simulation paused.
- [ ] **42 · Open a walk-in arcade** — Mount Catwalk, [Kamalie](../crates/interface/src/driver/kamalie.rs) and Freedoom in a room. Walk up to a game, take control and step away. Check that the next keystroke moves the player or the camera exactly once.

### Make Lince your own

- [ ] **43 · Turn a desk into a 3D studio** — Tile a terminal, document and Park application beside native Sands. Pin a control, [mount a panel on a wall](../crates/interface/src/driver/mounted_panel.rs) and work inside the room. Return to the flat desk with your place intact.
- [ ] **44 · Project Lince onto a real table** — Calibrate a [projector surface](../crates/interface/src/canvas_host/physical.rs), use Hand Camera to drag a card and draw around it. Cover the camera mid-drag and check that the card releases.
- [ ] **45 · Ask Fiote to build an app on the canvas** — Start with the [editable shopping list](../crates/interface/cases/fiote-shopping.case). Change an item yourself while Fiote rewires another button. Save the result as a Castle, place two copies and check that each works independently offline.
- [ ] **46 · Fix a bug with two Fiotes** — Open a sample project in Explorer and the IDE. Review one Fiote’s edit, run a terminal check and hand the result to another Fiote. Revoke folder access and inspect the [thread history](../crates/interface/cases/fiote-history.case).
- [ ] **47 · Design a Castle and share it** — Start with the [design system](../crates/interface/src/driver/panel/design_system.rs), combine text, controls and events, then test narrow and large layouts across themes. Publish a version to a contact and update it while preserving their local choices.
- [ ] **48 · Edit a workspace as a document** — Start with the [Reading desk](../crates/nucleus/examples/Workspace.lingua). Move a note on the canvas and change its theme in Lingua. Merge independent edits, resolve a deliberate conflict and reopen a copy whose Notes button still controls its own note.

### Records, learning and everyday life

- [ ] **49 · Explore a live graph in Relation Orbit** — Pin a Protein, pull a Record through the [graph](../crates/interface/src/records.rs) and follow a link. Change an Assertion and watch the graph, query results and pinned reader update together.
- [ ] **50 · Turn a reading trail into a course** — Open [Instinct](../crates/instinct/src/reader.rs) beside a PDF or EPUB. Collect [offline sources](../crates/engine/tests/knowledge_sources.rs) and build a Trail with a checklist and assessment. Correct an answer, watch mastery change and resume at the same page.
- [ ] **51 · Share one map in several languages** — Give the same places English, Portuguese and Ithkuil terms in [Ontology](../crates/boards/tests/ontology.rs). Switch languages and verify that a [nearby search](../crates/engine/tests/vocabulary_location.rs) still selects the same Records, including two places with identical names.
- [ ] **52 · Run a project from one set of Records** — Follow one task through Todo, Kanban, Calendar and Time Castle. Move it into a [reviewed Area](../crates/engine/tests/area_transition.rs) and finish it. Undo the layout and check which Facts remain.
- [ ] **53 · Build a daily rhythm with Karma** — Turn a [habit](../crates/engine/tests/karma_habits.rs) into a recurring Need. Set its Frequency, preview the next reminder, complete it from a button and advance across midnight. Check the history for missed or duplicate runs after reconnecting.
- [ ] **54 · Plan dinner from garden to grocery list** — Compare meals, prices and stock in [Demeter](../crates/interface/src/demeter.rs). Schedule production and generate the missing purchases. Ask Fiote to revise the list after a price change while keeping items already checked off.
- [ ] **55 · Build a sensor dashboard that acts** — Feed a recorded device Signal into a gauge and a Karma rule. Cross the threshold, inspect [Geist’s proposed action](../crates/engine/tests/karma_geist.rs) and accept or decline it. Disconnect the source and watch the stale reading stop driving the control.

### People, places and promises

- [ ] **56 · Find someone who can meet a Need** — Ask for timber, [match offers](../crates/engine/src/trust_analysis/matching.rs) across different units, dates and distances, and follow the trust evidence behind a match. Agree on a Transfer and trace a partial delivery into inventory.
- [ ] **57 · Run a neighborhood tool library** — Reserve the same drill for two neighbors, resolve the overlap and [lend it out](../crates/engine/tests/transfer_loans.rs). Propose an extension and return it from an offline device. Check that stock comes back exactly once.
- [ ] **58 · Share a ride across town** — Map a pickup and offer one seat on [two legs of a journey](../crates/engine/tests/transport_journey.rs). Can the next rider book it as the first gets out? Check when location sharing ends.
- [ ] **59 · Ask the neighborhood, then the world** — Publish an offer to selected contacts, try [discovery through a mutual contact](../crates/engine/tests/social_ask.rs) and compare it with a public post. Withdraw the offer and check what each audience can still find.
- [ ] **60 · Hold a design review with Fiote on the call** — Share a screen with a contact and invite [Fiote](../crates/cell-services/src/fiote/voice.rs) to join. Turn an agreed change into a task, end the call and inspect what the next participant receives.
- [ ] **61 · Edit the same workspace from two desks** — [Pair two Cells](../crates/sync/src/organ/pairing.rs), invite a viewer and an editor and follow their pointers. Merge independent edits, resolve conflicting moves and revoke access while a client is offline.
- [ ] **62 · Take your work from laptop to desktop** — Sync a Lingua folder, attachments and a saved layout. Edit the same note offline on both machines, reconcile the conflict and [recover the workspace](../crates/interface/src/workspace/config/import.rs) from a backup on a fresh Cell.
- [ ] **63 · Rehearse a month in a small economy** — Seed [simulated Cells](../crates/simulation/src/fixtures/transfer.rs) with Needs, donations, trades, loans and recurring work. Interrupt the network for a week, reconnect and compare balances and Karma runs against an uninterrupted replay.

### Bigger combinations to try

- [ ] **64 · Ask Fiote for a village and rebuild just the watermill** — Put a [village square](../crates/interface/src/driver/scene_candidate.rs) on an invented planet. Move a house uphill and reshape the river. Have Fiote refit only the mill and Geist drive its wheel. Check that the house stays put.
- [ ] **65 · Run a construction site from the 3D model** — Import a building and [linked issue](../crates/interface/src/driver/building_exchange.rs). Turn quantities into draft work and assign crews. Delay a shipment and [scrub the future](../crates/interface/src/driver/scenario_scene.rs) to see which rooms stall. Discard the scenario and check the ledger.
- [ ] **66 · Run a community greenhouse** — Place beds using [sun and runoff](../crates/interface/src/driver/sun_water.rs) and connect the rain tank to a simulated controller. Miss a watering cycle, revise the harvest estimate in Demeter and match the shortfall with a neighbor’s offer.
- [ ] **67 · Teach electronics in a shared workshop** — Turn the electronics bench into a [Trail](../institute/trails/Lince.lingua). Demonstrate a fault, let students repair it in private copies and have one publish a new challenge. Can a classmate reproduce it from the Store alone?

## Build the Workspace Store

### Start with Showoff and local presets

- [ ] Add **Workspaces** alongside **Sands** and **Castles** in the [Sand Store](../crates/workspace/src/edit.rs). Keep **In this workspace** for finding existing items. Reuse the search field. Choosing a workspace opens its preview and leaves the current canvas alone.
- [ ] Point the **Lince** source at `institute/workspaces/` by default. Discover one `<slug>/Workspace.lingua` per preset, with its parts, sample data, preview and assets alongside it. Ship the same directory with installed Lince so it works offline without a checkout.
- [ ] Add **Mine** for saved custom presets and user-selected folders. Let people save a workspace as a template, edit it, duplicate it and remove a source. Keep automatic checkpoints and private workspaces out of the catalog.
- [ ] Use [Lingua workspace definitions](../crates/nucleus/examples/Workspace.lingua) and [named template inputs](../crates/nucleus/src/canvas/declaration/project/template.rs). Describe the title, one-line activity, tags, author, revision, preview, dependencies, size and credits. Check that files stay inside their package and that missing components or assets are explained before opening.
- [ ] Reuse the [setup preview](../crates/interface/src/workspace/config/import.rs) to review local Records, Proteins and applications before creating a [private copy](../crates/nucleus/src/canvas/declaration/copy.rs). Give it fresh identities, preserve internal links and keep rules, physics and devices inactive until started. Browsing must never run setup or launch an app.
- [ ] Make **01 Showoff** the first preset. Route the [Laboratory button](../crates/interface/cases/showoff.case) and Store card to the same definition. Carry over the note, Time Castle, map, physics Area, shader mesh, sculpture, Domains and bracket room. Let people resume their copy or start fresh.
- [ ] Package Showoff’s sample Records and assets. Try a [Practice Cell](../crates/interface/src/practice.rs) for the examples so resetting them leaves personal data alone. Check the opening layout against the current 256-operation copy limit. Load deeper examples on demand.
- [ ] Give every feature family a short stop with one action, a visible result and a link to its full workspace. Use the porch light to connect **02**, **04** and **03**. Offer [tour controls](../crates/interface/src/driver/tour.rs) to take over, resume or return, with a reduced-motion option.

### Search across contacts and the world

- [ ] Show **Lince**, **Mine**, **Contacts** and optional **World** together, with filters for source, individual contact, topic and offline availability. Search titles, descriptions, tags and creators as people type. Show the origin and whether each result is a template or a hosted visit.
- [ ] Index local additions, changes and removals without rebuilding Lince. Show local matches immediately, refresh remote pages independently and ignore replies for old searches. Deduplicate by publisher, identity and revision. Keep different authors’ same-titled workspaces distinct.
- [ ] Extend the [catalog Record flow](../crates/sync/src/workspace/catalog.rs) so a creator can preview, share with selected contacts, publish a revision and withdraw a listing. Show exactly what travels. Exclude private bindings, credentials, grants, file paths, chat history and unselected Records. Review text and screenshots for personal details.
- [ ] Browse allowed listings from **each contact’s Organ** without pasting a Record UID. Reuse the contact checks, paging and origin verification in [Sand and Castle package discovery](../crates/engine/src/sand_packages.rs). Show only authorized metadata and recheck access and revision when opening.
- [ ] Support sharing complete presets. The [current catalog](../crates/engine/src/workspace_sync/catalog.rs) accepts one template Record up to 256 KiB. Extend it to reference the exact revision of each part, 3D model, sample and project file. Fetch and verify those files on demand.
- [ ] Give [both listing targets](../crates/engine/src/workspace_sync/catalog.rs) distinct actions. **Create private copy** fetches and verifies a portable template. **Visit** requests access from the live host under its current permissions. Handle missing assets, changed versions and revoked invitations without leaving a half-created workspace.
- [ ] Keep a copy editable after its source goes offline. Offer a reviewed update or a separate copy when a new version appears. Withdrawing a listing removes it from discovery and leaves existing copies and the original workspace intact.
- [ ] Make **World** an optional later source. Let authors choose which listings to publish publicly and readers choose whether to search [public directories](../crates/engine/src/social/discovery_sources.rs). Show origins, limit queries and support blocking, reporting and withdrawal. Keep contact-only listings out of public results.

### How we know it works

- [ ] On a fresh offline Cell, find Showoff from both entry points. Add a second preset on disk, find it by activity, rename it and remove it while the Store is open. Break one file and check that the rest stay searchable.
- [ ] With World off, verify that local and contact search work without contacting a public directory. Opt in, publish one example publicly, find it from an unrelated Cell and withdraw it. Verify that the same author's private and contact-only listings never appear.
- [ ] Save a custom preset, share it with one of two contacts and verify what each sees. Publish another workspace under the same title. Exercise both copy and visit, disconnect one source, revoke access during preview and withdraw the listing. Extend the [existing catalog tests](../crates/engine/tests/workspace_sync/presentation.rs).
- [ ] For each numbered workspace, ship a small editable example, a clear first action, a visible expected result, a failure to provoke and a way to reset just the example. Provide sample input or replay for hardware, network and model-dependent steps. Label simulated and live inputs.
- [ ] Add a repeatable [desktop case](../crates/interface/cases/) that opens the preset through the Store, makes the key change, checks the result and reopens the saved copy. Check off the workspace once another person can reproduce the workflow and keep their own version.
