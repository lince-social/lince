# General Codex workspace refactor report

## Assignment

The handoff at `193ae6995` assigns Codex the 50 stages below. Each stage has a “Belongs to Codex” note beside its owner-authored card. The other team owns the remaining stages. The handoff says each stage can start from `origin/main` because its providers have landed or are unnecessary. Builders verify each required API against their actual branch base. [Assignment and ownership list](https://github.com/lince-social/lince/blob/193ae6995/institute/trails/workspace/Workspace-Development.md#who-builds-which-stage-2026-12-05)

## Working agreement

Use one new worktree and one `stage-NNN` branch per card, based on fetched `origin/main`. Read the Record, its selected contracts and the existing implementation before editing. Keep changes with their owning code, use dependencies already in `Cargo.lock`, and add the replay inputs and checks needed for review. Preserve the ownership notes and write handoffs in the adjacent Markdown files. Lingua files and the owner’s configuration, data and state directories are off limits.

Builders perform source, formatting, manifest and diff checks locally. Compilation and runtime tests belong to GitHub. Before each push, fetch and merge `origin/main`, resolve conflicts and verify the stage workflow. Push the stage branch for the merger to review. Only the coordinating Codex agent edits this report, on `codex/workspace-refactor-report`.

Four queues run concurrently. The queues spread work across the available builders. They do not add prerequisites between the listed stages. Previously delivered pieces of 049, 066 and 133 are candidates for reuse in 050/051, 068 and 134. Record missing providers explicitly when the implementation disagrees with the handoff.

## Stage plan

### Desktop, geometry and integration

| Stage and handoff | Implementation target |
|---|---|
| [026 · Use a Park application on a surface](institute/trails/workspace/stages/026-use-a-park-application-on-a-surface.md) | Place a supported application surface, map local input and popups, and apply separate grants for publishing pixels or injecting remote input. |
| [027 · Play inside a focused native Castle](institute/trails/workspace/stages/027-play-inside-a-focused-native-castle.md) | Place Kamalie like an ordinary desktop element. Give its bounded render target, input and lifecycle to the game, with its own world or isolated schedule. Keep actors, builds and dungeon rooms inside the game. |
| [029 · Preview a topology edit before committing it](institute/trails/workspace/stages/029-preview-a-topology-edit-before-committing-it.md) | Drive one boundary edit through a cancellable preview and a single generation-checked commit. Retain shared edges and the user’s final numeric target. |
| [030 · Edit a chosen group of mesh copies](institute/trails/workspace/stages/030-edit-a-chosen-group-of-mesh-copies.md) | Use native multi-selection to apply a visual or shape edit to the captured occurrences and keep the source relationship inspectable. |
| [044 · Enter an object’s available scale and return](institute/trails/workspace/stages/044-enter-an-objects-available-scale-and-return.md) | Use Enter, Surroundings and Back to traverse declared internal views. Bound history and prefetch and honor reduced-motion settings. |
| [046 · Choose the behavior detail of one occurrence](institute/trails/workspace/stages/046-choose-the-behavior-detail-of-one-occurrence.md) | Show the requested and effective model, its state and its reason for running in the inspector. Preserve required offscreen events within budget. |
| [048 · Play as an object in a temporary trial](institute/trails/workspace/stages/048-play-as-an-object-in-a-temporary-trial.md) | Start a bounded Play session with its own state and fenced controller. Offer Discard or an explicit Keep pose action. |
| [054 · Trace why a behavior fired](institute/trails/workspace/stages/054-trace-why-a-behavior-fired.md) | Run, pause, step and reset a bounded local behavior trial. Show the input, state, timer and action along the causal path. |
| [056 · Add a bounded transient visual effect](institute/trails/workspace/stages/056-add-a-bounded-transient-visual-effect.md) | Author a trail or particle-style output with explicit capacity, lifetime and sampling. Reuse the workspace render and asset lifecycle. |
| [060 · Keep solid-face references through a rebuild](institute/trails/workspace/stages/060-keep-solid-face-references-through-a-rebuild.md) | Use the selected kernel’s operation history for face selections, downstream features and exchange or replay. Handle ambiguity, worker cancellation and recovery. |
| [065 · Exchange a building and a linked issue](institute/trails/workspace/stages/065-exchange-a-building-and-a-linked-issue.md) | Import and export the declared IFC/BCF subset with source identities, units, spaces, openings, cut-list quantities and exchange losses. |
| [110 · Use the refactored desktop as one workspace](institute/trails/workspace/stages/110-use-the-refactored-desktop-as-one-workspace.md) | Run the existing mixed core workflow on the specified hardware and data. Exercise the shared place, character, authoring, electronic design, camera, world refinement and operational workflows through their ordinary native entry points. |
| [112 · Play a run in an opt-in canvas Area](institute/trails/workspace/stages/112-play-a-run-in-an-opt-in-canvas-area.md) | Add a separate Kamalie adapter for a delimited Area using existing membership, focus, ports and authority. Bind supported desktop occurrences to scenario roles such as support, obstacle or HUD. Route the built-in Castle’s game loop independently. |

### Places, imports and observed layers

| Stage and handoff | Implementation target |
|---|---|
| [077 · Align a model to measured points](institute/trails/workspace/stages/077-align-a-model-to-measured-points.md) | Pick local control points or supply known units and frame, solve supported registration and show residuals and withheld checks. Label estimated placement explicitly. |
| [078 · Refresh an imported model while keeping local edits](institute/trails/workspace/stages/078-refresh-an-imported-model-while-keeping-local-edits.md) | Compare previous import, new source and local overrides. Offer explicit repair for split, missing or ambiguous correspondence and retain fixed placements. |
| [080 · Make a composed place walkable](institute/trails/workspace/stages/080-make-a-composed-place-walkable.md) | Generate collision and support for the ground, steps, bridge, underpass and supported openings. Keep their coverage inspectable separately from appearance. |
| [081 · Review a new revision of a curated place](institute/trails/workspace/stages/081-review-a-new-revision-of-a-curated-place.md) | Pin or follow each source, compare changed inputs and accept or reject a candidate while retaining fixed placements and repairable surface attachments. |
| [082 · Replace a selected region of a place](institute/trails/workspace/stages/082-replace-a-selected-region-of-a-place.md) | Draw a footprint and vertical interval or select objects. Preview Add, Overlay or Replace by purpose, then switch geometry, appearance and support coherently. |
| [083 · Move a fragment into a different world](institute/trails/workspace/stages/083-move-a-fragment-into-a-different-world.md) | Extract a selected region with permitted assets, support, attribution and rebased frame. Place a shared instance and an editable copy in an unrelated scene. |
| [085 · Navigate the same scale range in an invented world](institute/trails/workspace/stages/085-navigate-the-same-scale-range-in-an-invented-world.md) | Use the same sparse refinement route for authored terrain layers and a nongeographic root. Reuse stable object identity while selecting representations at each scale. |
| [087 · Find and revisit a place within a city budget](institute/trails/workspace/stages/087-find-and-revisit-a-place-within-a-city-budget.md) | Page local spatial and semantic indexes, keep bookmarks and a coarse fallback, and apply authorized deltas across the map and table. |
| [089 · Take an authorized copy of a hosted place offline](institute/trails/workspace/stages/089-take-an-authorized-copy-of-a-hosted-place-offline.md) | Publish access-compatible chunks and a profile-specific manifest with only the permitted dependency closure. |
| [091 · Drape a registered image on terrain](institute/trails/workspace/stages/091-drape-a-registered-image-on-terrain.md) | Use the actual model-candidate path to map an image onto a supplied terrain surface with known georeferencing or local controls. |
| [093 · Regenerate a scene while retaining authored changes](institute/trails/workspace/stages/093-regenerate-a-scene-while-retaining-authored-changes.md) | Offer comparison and three-way review between the previous candidate, a regenerated candidate and current edits. Keep explicit attribution for inferred content. |
| [096 · Watch a feed for a named event](institute/trails/workspace/stages/096-watch-a-feed-for-a-named-event.md) | Configure the target, predicate, cadence, model, destination and spend limit. Handle incomparable timestamps and missing views when a watch combines cameras. |
| [098 · Refresh an observed layer periodically](institute/trails/workspace/stages/098-refresh-an-observed-layer-periodically.md) | Give a bounded task an update cadence and target policy. Publish permitted generations, preserve manual edits and mark stale or missing coverage. |

### Electronics, materials and runtime

| Stage and handoff | Implementation target |
|---|---|
| [068 · Find a board design error](institute/trails/workspace/stages/068-find-a-board-design-error.md) | Implement the selected electrical and physical design rules with named objects, tolerances and repair locations in the editor. |
| [074 · Change circuit fidelity during a running event](institute/trails/workspace/stages/074-change-circuit-fidelity-during-a-running-event.md) | Map the supported capacitor and timer state at an accepted simulation boundary. Expose whether transfer, restart, deferral or a pinned model is possible. |
| [123 · Edit a firmware program and reload it](institute/trails/workspace/stages/123-edit-a-firmware-program-and-reload-it.md) | Expose a bounded compiler and image-load job through the native editor with explicit toolchain, permissions and source identity. |
| [125 · Resolve material properties from an offline evidence pack](institute/trails/workspace/stages/125-resolve-material-properties-from-an-offline-evidence-pack.md) | Import versioned property candidates with units, orientation, methodology and applicability. Show conflicts, unknowns and eligibility for the selected constitutive law. |
| [127 · Give an Area a physical force law](institute/trails/workspace/stages/127-give-an-area-a-physical-force-law.md) | Bind a supported force or local gravity override to the Area using declared units, axes, wake and immunity policy. |
| [128 · Run two physical domains with independent clocks](institute/trails/workspace/stages/128-run-two-physical-domains-with-independent-clocks.md) | Give each admitted domain a separate evolution state and step, sleep and unload policy under the existing authority and budget service. |
| [130 · Validate an imported electrical model](institute/trails/workspace/stages/130-validate-an-imported-electrical-model.md) | Map the real catalogue part’s terminals to the admitted evaluator and execute the revision-pinned reference manifest through the existing workbench. An imported vendor model runs in the external evaluator, out of process, and its result is compared with the native core where both apply. |
| [131 · Decode a firmware bus transaction](institute/trails/workspace/stages/131-decode-a-firmware-bus-transaction.md) | Capture actual digital edges with a bounded trigger, export VCD and decode the supported I²C transaction on the same simulated time axis as the firmware. |
| [132 · Operate a complete programmable device](institute/trails/workspace/stages/132-operate-a-complete-programmable-device.md) | Combine the real sensor, firmware, driver and motor with design, physical prototype and instrument views. Expose its public functional interface and only the validated model substitutions. |
| [140 · Interact with shared physics from a lightweight viewer](institute/trails/workspace/stages/140-interact-with-shared-physics-from-a-lightweight-viewer.md) | Send admitted input to one fenced world authority and return timestamped observations in the viewer’s lower-detail presentation. |
| [141 · Replace a detailed mechanism with an aggregate](institute/trails/workspace/stages/141-replace-a-detailed-mechanism-with-an-aggregate.md) | Map the supported mechanical state and aggregate mass and inertia through the shared transition service. Keep the source assembly available for inspection. |
| [144 · Scrub a simulation recording without executing it](institute/trails/workspace/stages/144-scrub-a-simulation-recording-without-executing-it.md) | Present recorded motion and articulated poses through a read-only replay with explicit gaps, comparison and export. Seeking restores the nearest snapshot and steps the recorded commands forward in an inert copy of the domain. |

### Specimens, engineering and heat

| Stage and handoff | Implementation target |
|---|---|
| [050 · Edit a periodic crystal cell](institute/trails/workspace/stages/050-edit-a-periodic-crystal-cell.md) | Expose lattice vectors, symmetry, site occupancy and a bounded supercell preview in local units. Retain source-to-site correspondence through the supported CIF exchange. |
| [051 · Open a protein as its own workspace](institute/trails/workspace/stages/051-open-a-protein-as-its-own-workspace.md) | Present a bounded PDBx structure with sequence-to-residue selection, missing or alternate sites and source-linked annotations. The specimen can open as an independent root. |
| [101 · Author a repeated material structure](institute/trails/workspace/stages/101-author-a-repeated-material-structure.md) | Build the bounded laminate or lattice geometry profile with explicit cell or layer dimensions, orientations and material references. |
| [102 · Exchange a toleranced manufacturing drawing](institute/trails/workspace/stages/102-exchange-a-toleranced-manufacturing-drawing.md) | Derive a drawing from accepted geometry, attach supported tolerances and publish the declared exchange subset with units and losses. |
| [103 · Lay out a corridor on surveyed terrain](institute/trails/workspace/stages/103-lay-out-a-corridor-on-surveyed-terrain.md) | Use supported alignment, profile, utility and ground-data authoring on a bounded civil fixture. Store survey uncertainty alongside the editable geometry. |
| [107 · Reconcile a design change with accepted work](institute/trails/workspace/stages/107-reconcile-a-design-change-with-accepted-work.md) | Show the difference between revised design requirements and accepted assignments, commitments or Transfers. Submit any accepted change through the responsible operation. |
| [134 · Derive an oriented effective material property](institute/trails/workspace/stages/134-derive-an-oriented-effective-material-property.md) | Rotate the supported single-crystal tensor and compute the selected Voigt, Reuss and Hill estimates with explicit notation and assumptions. Show Hashin–Shtrikman bounds beside them. All of it is closed-form and runs inline. |
| [137 · Scale the represented amount independently of the sample](institute/trails/workspace/stages/137-scale-the-represented-amount-independently-of-the-sample.md) | Expose represented bulk quantity, simulated sample and admitted replicas in the shared experiment inspector. Meter only the requested numerical work. |
| [138 · Observe someone else’s bounded experiment](institute/trails/workspace/stages/138-observe-someone-elses-bounded-experiment.md) | Use one identified execution authority and separate grants for observing, starting, cancelling and spending. Stream authorized results to a lightweight participant. |
| [146 · Calculate steady heat flow](institute/trails/workspace/stages/146-calculate-steady-heat-flow.md) | Apply the supported conductivity and thermal boundary conditions to a bounded slab. Present a source-linked temperature field and heat flux with units. The boundary conditions include convection and radiation, which are terms on the same operator. |
| [147 · Follow heating or cooling over time](institute/trails/workspace/stages/147-follow-heating-or-cooling-over-time.md) | Give the thermal model initial temperature, density, heat capacity and a source or sink. Display its temperature history on the source region. The cooling case has a convective or radiative boundary and is checked against the lumped closed form where its Biot number allows. |
| [148 · Switch a thermal model to a lumped approximation](institute/trails/workspace/stages/148-switch-a-thermal-model-to-a-lumped-approximation.md) | Expose the supported lumped and spatial models, equivalent stored energy, mapping error and operating bounds. Carry state through the existing transition service. State the lumped model’s validity by its Biot number. The lumped model is a ladder of thermal resistances and capacities carried by the lumped-physics solver, and it fills the heat row of the table of physical domains. |

## Delivery ledger

The plan above records assignments. Each delivery entry below records the pushed revision, CI evidence and any outstanding capability or verification.

| Stage | Pushed revision | Checks and review limits |
|---|---|---|
| 026 | [089823337](https://github.com/lince-social/lince/commit/0898233373147b559e0ccf63558de3c40cb60855) | Surface callback admission and projected buffer scale. Remote participant grants, mip generation and performance measurements remain open. [Stage checks](https://github.com/lince-social/lince/actions/workflows/stage-checks.yml?query=branch%3Astage-026) |
| 077 | [10c619773](https://github.com/lince-social/lince/commit/10c6197736dbfc554a41fe7ef8c66f2a60197f3a) | Weighted registration, residuals, covariance and withheld controls. Native point picking and persistence remain open. [Stage checks](https://github.com/lince-social/lince/actions/workflows/stage-checks.yml?query=branch%3Astage-077) |
| 068 | [d970fca46](https://github.com/lince-social/lince/commit/d970fca46b37ad5bf4f48760e0dafc4d98163c19) | Laboratory board-rule editing, inspection and source locations on B43. Frame timings await replay. [Stage checks](https://github.com/lince-social/lince/actions/workflows/stage-checks.yml?query=branch%3Astage-068) |
