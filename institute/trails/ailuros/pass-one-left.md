# Ailuros pass one: what is left

Written 2026-12-18 when the user stopped pass one. Branch `ailuros`, local only. Nothing built or tested.

- Boxes: 365. Coded `[/]`: 186. Open `[ ]`: 179. Validated `[x]`: 0.
- Pass two (build and test on GitHub) must not start while a `[ ]` remains (AGENTS.md).

## Open boxes per page

- 17-simulation.lingua: 17 — lines 6,7,8,12,13,14,15,16,51,52,53,59,60,61,65,69,70
- FMI.lingua: 12 — lines 8,9,10,31,32,33,37,38,39,40,41,42
- 15-computing.lingua: 9 — lines 7,8,19,20,24,25,26,27,31
- 18-control.lingua: 9 — lines 6,7,8,12,13,14,18,19,34
- Openness.lingua: 9 — lines 77,78,79,80,84,85,86,87,88
- Package.lingua: 9 — lines 143,144,145,146,152,153,154,155,174
- 06-materials.lingua: 8 — lines 13,14,15,19,20,26,27,28
- 07-structures.lingua: 8 — lines 6,7,8,12,13,14,15,16
- 20-acceptance.lingua: 8 — lines 6,7,8,12,34,36,37,38
- 21-endurance.lingua: 8 — lines 6,7,8,12,13,14,18,19
- 22-logic.lingua: 8 — lines 6,7,8,68,69,70,71,72
- Behavior.lingua: 8 — lines 18,21,39,64,65,66,93,96
- 08-dynamics.lingua: 7 — lines 6,7,8,12,13,14,15
- 23-silicon.lingua: 7 — lines 6,7,8,27,28,29,30
- 19-manufacturing.lingua: 6 — lines 12,13,14,15,21,22
- 05-assembly.lingua: 4 — lines 14,15,19,20
- 10-schematics.lingua: 4 — lines 42,43,47,48
- 12-power.lingua: 4 — lines 15,23,27,28
- 16-sensing.lingua: 4 — lines 15,21,22,23
- Ailuros.lingua: 4 — lines 94,95,96,97
- Commodity.lingua: 4 — lines 39,43,44,45
- Fidelity.lingua: 4 — lines 37,38,39,47
- 09-components.lingua: 3 — lines 45,52,56
- Potentiometer.lingua: 3 — lines 59,61,72
- Verification.lingua: 3 — lines 6,57,58
- Authoring.lingua: 2 — lines 73,99
- Blink.lingua: 2 — lines 77,81
- Workbench.lingua: 2 — lines 34,35
- 02-interfaces.lingua: 1 — lines 42
- 11-boards.lingua: 1 — lines 42
- Custom.lingua: 1 — lines 24

## Written but not marked (commit carries "box stays open")

- **17 lines 7 and 14** (graph compiler, clock authority): wait on 17 line 6, Coupled experiment, which waits on 08.
- **FMI line 9** (d475375bf): bounded `read_fmu`, confined worker `Job::Fmi`, `FmuDomain`, kernel early returns, replay recipe. Nothing calls it until FMI line 8's "Add external model" control (17) calls `driver::experiment::fmi::open`; that change must also remove `#[allow(dead_code)]` in `experiment/fmi.rs`.
- **19 line 15** (286a31e05, delivery drawings): waits on 05 lines 15 and 20. 05 line 13 has landed: `delivery/drawing.rs` `removal_paths` should now print `Release::text()` (fastening order, tool access). The assembly-sheet notes need their own test.

## Reopened by the manager

- **15 lines 6 and 18**: fixed in the next commit; the record moved to `assembly/system.json`.

## Plans handed back for the next open box of each owner (no code written)

- **02 line 42**: `service.rs` with `assembly/service.json` observed steps (power down → remove → fit through `units::fit` → fresh identification → explicit return), `Edit::Service`, Undo refused after an observation, interface `connectors/service.rs`, test `observed_replacement` plus a case.
- **08 line 7**: the library exists (`jointed/assembly.rs` `from_assembly`, `study.rs`, `Checkpoint`, `Reactions`, `Rig`). Missing: Rapier state checkpoints, time-stamped reactions from a stepping `Rig`, a `Stepping` adapter for 17, the app's Motion module, mass properties. Needs an inertia tensor per body from 04 (`BodyMeasure` / `Record`); whether brepkit computes it is unchecked.
- **11 line 42**: ecad `kicad/finished.rs` `Finished` (frame, stack thickness, copper, assembly frame); strip boxes; part heights from the footprint's STEP, else the "Ailuros Body Height" property, else unknown (never zero), measured by a "Measure part heights" button into `electronics/<board>.heights.json`; connector frames; hunks in `assembly/model.rs`; 12's `copper.rs` and 19's delivery read `Finished`; stale pours with a 300 µm edge constant.
- **19 line 12**: `plan.rs`, Source family `release/plan.json` (`ailuros.plan/1`); a "Delivery plan" section; DNP and exclude-from-BOM positions; classes derived from Replacement records and 14's installations; a part with no process blocks release. Needs: 05 line 15 terminal parts per harness end, and a read-only store handle for the panel (stock is read, never posted).
- **22 line 7**: vcd timescale, scopes, unknown widths, `logic`/`integer` kinds; hdl trace-vs-reference, larger limits, a programming claim; worker `tool/yosys.rs` plus registration and install; `icarus` `exit_code_violations`; interface `experiment/logic.rs`; `jobs.rs` Synthesize tool; `yosys` in `flake.nix`; a `logic-reference` CI job. `tests/ailuros_tools.rs` already lacks `cargo.test`.
- **12 line 15**, then the rest of 12 and 15.
- **16 line 15**, then 21–23 (`InputGate::focus_lost` is unwired), then 18 and 23.
- **Behavior 39** (needs the typed control fix below), 64–66, 93, 96, then Potentiometer, Fidelity and Blink.
- **Package** (next box: line 143) and **Openness**; `unpack.rs` `held()` should use `Manifest::dispatch` like the packed reader.

## Known defects in coded boxes

- `experiment/checked.rs` expands a library-linked model with its defaults only, so a compiled (not clocked) solve never sees the experiment's setting; adopting a model control in `view/clock.rs` is refused instead of writing the experiment's starting setting. On the clock, `Control setting` and the new `Shaft turn` do reach the model.
- Camera pose verification (16 line 14): selecting the same transform again keeps the same revision digest, so its fit points would count as independent. Independence should follow the capture instant.
- `driver/parts/models.rs` `linked()` does not call `experiment::model::pinned`, so the release-gap check accepts a model edited under the same revision.
- 05 line 13: check that the tool is swept with `SlotId::NIL` against real occurrences in `interference::along_path`.

## Uncommitted edits of unknown owners (left in the working tree)

Five `crates/interface/cases/ailuros-*.case` files (castle-views, draft-crash and three reopen `after` lines), `crates/interface/src/driver/requirements.rs` (two more `JOURNEYS`), and the untracked `ailuros-laboratory-offers.case` (referenced nowhere). They belong to boxes not yet handed off; review before committing.

## Pass two watch list (from owners)

- The live bench now advances with wall time in budgeted slices; RC readings may differ from before.
- Unverified syntax spots: let-chains in `tests/release.rs`, the `[char; 2]` pattern in `escape`, `super::super::super::shop_drawing` paths.
- `Definition`, `Inputs`, `OccurrenceKey` must be `Send + Sync` for the knob's expansion closure.
- Case coordinates guessed: the slider drag in `ailuros-bench-clock`, holes A10/A11 in `ailuros-bench-timing`.

## Checked and left open on 2026-12-18 (code exists, not whole or not wired)

- 12 line 15: the connector trial checks polarity, contact order, voltage windows and budgets; shared reference, isolation and backfeed through a signal pin need data the connector model lacks (a candidate's own source, isolation ratings).
- 12 line 23 and Blink 81: the lamps' estimate would expire on a material change, but no material revision reaches the lamp's circuit (06 lines 27–28).
- 06 line 26: the electrical property types in `pack.rs` exist; only tests use them until 06 line 27.
- 06 line 27: `routing::extract` takes a `Material` and temperature, but no app path calls it.
- 06 line 28: `material_to_light` computes the period by formula, not through the blinking lamp.
- Blink 77, Package 145, Ailuros 95: the room (copies, behaviors, phases) is not saved; reopening shows no room, and the case keeps `open` lines for loose-part building and a new-process reopen.
- Fidelity 38: demand and `replaceable` now run in the app for internal requests and hidden assertions only; devices, sensors and saved experiments are not consumers there.
- Fidelity 47: no dependency resolver over connections, observers and studies in the app.
- Package 152: the inspector shows the operating point, but `study::Change::Geometry { mechanical_only }` is not applied by any edit path.
- Workbench 35: no As wired comparison of the substitute against the contact graph.
- Behavior 39 and 93: see the known defect above; `model_isolation` lacks undo, reopen and replay.
- 19 line 21: the delivery has no paste or silkscreen layers.
- Verification 6: `crates/interface/verification/ailuros.json` maps 46 of 365 items.
- Openness 78: unclear what "preserve the two example entries as incomplete inventories" requires.
