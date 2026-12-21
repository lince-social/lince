# Ailuros pass one: what is left

**Historical snapshot.** For the current testing and repair queue, see the [pass-two handoff](Delivery.md) and the `[/]` marks in the plan.

Written 2026-12-18 when the user stopped pass one. Branch `ailuros`, local only. Nothing built or tested.

- Boxes: 365. Coded `[/]`: 227. Open `[ ]`: 138. Validated `[x]`: 0 (counted again after the eighth round of 2, which coded 2).
- Pass two (build and test on GitHub) must not start while a `[ ]` remains (AGENTS.md).

## Open boxes per page

- 17-simulation.lingua: 13 — lines 6,7,8,13,14,15,51,53,60,61,65,69,70
- FMI.lingua: 12 — lines 8,9,10,31,32,33,37,38,39,40,41,42
- 15-computing.lingua: 9 — lines 7,8,19,20,24,25,26,27,31
- 18-control.lingua: 9 — lines 6,7,8,12,13,14,18,19,34
- 07-structures.lingua: 8 — lines 6,7,8,12,13,14,15,16
- 20-acceptance.lingua: 8 — lines 6,7,8,12,34,36,37,38
- 21-endurance.lingua: 8 — lines 6,7,8,12,13,14,18,19
- 22-logic.lingua: 8 — lines 6,7,8,68,69,70,71,72
- 08-dynamics.lingua: 7 — lines 6,7,8,12,13,14,15
- 23-silicon.lingua: 7 — lines 6,7,8,27,28,29,30
- 19-manufacturing.lingua: 5 — lines 12,13,14,15,21
- 05-assembly.lingua: 4 — lines 14,15,19,20
- Behavior.lingua: 4 — lines 18,39,66,96
- Commodity.lingua: 4 — lines 39,43,44,45
- Package.lingua: 4 — lines 153,154,155,174
- 16-sensing.lingua: 3 — lines 15,21,22
- Openness.lingua: 3 — lines 77,80,84
- 06-materials.lingua: 2 — lines 19,20
- 09-components.lingua: 2 — lines 52,56
- 12-power.lingua: 2 — lines 27,28
- Ailuros.lingua: 2 — lines 96,97
- Authoring.lingua: 2 — lines 73,99
- Potentiometer.lingua: 2 — lines 59,61
- Verification.lingua: 2 — lines 6,57
- Workbench.lingua: 2 — lines 34,35
- 02-interfaces.lingua: 1 — lines 42
- 10-schematics.lingua: 1 — lines 42
- 11-boards.lingua: 1 — lines 42
- Blink.lingua: 1 — lines 77
- Custom.lingua: 1 — lines 24
- Fidelity.lingua: 1 — lines 39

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
- **Behavior 39** (needs the typed control fix below), 66, 93, 96, then Potentiometer 59 and 61, Fidelity 39 and Blink 77.
- **Package** (next box: line 153) and **Openness**; `unpack.rs` `held()` should use `Manifest::dispatch` like the packed reader.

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
- Third round, unbuilt: let-chains in `power.rs` `Accounting::recheck` and `detail.rs` `detail_text`; `impl extract::Material` placed in `routing.rs`; `Run: Default`; serde derives on lamps' `Circuit`, `Fork` and `Comparison`; `ElectricalType` must be `Copy` and comparable in `erc.rs` (it derives both).
- `Lamps::restore` is the power restore; the room checkpoint's constructor is `Lamps::from_checkpoint` (renamed to avoid the clash).
- `Session::affected_by` (Behavior 21's update review) passes the symbol library and footprint as touched, so it may over-report verdicts that read the library but not the updated symbol.
- The `bench-cables` family made the exhaustive family tests 29 (`tests/sources.rs`, `tests/writers.rs`).
- 12 line 15 adds limit quantities `source`, `unpowered`, `isolation` (`SWAP_QUANTITIES`), kept out of the ordinary limit loop; check that the host-window-unstated loop does not raise them.
- Openness 79 `recipient_copy` withholds by payload digest (`Review::item_at`); a member staged with bytes that differ from the declared digest is not withheld.
- Openness 88 made `Review::adoptable` block an operation whose every serving item is unobtainable (source `unavailable`, `none` or empty), absent from the package and unproven; check existing adoption tests still pass.
- 16 line 23: the Castle's `Hand input` status now revokes a grant when its mapping stops holding (a side effect in a status closure, once per turn); Stage `host_session(false)` cancels a hand-held move instead of releasing it.
- `session/reproduction.rs` matches a producer to jobs by word prefix (`ngspice-45` → `job.ngspice`) plus a small tool table; a producer naming no job is `UnknownTool`. Check the Divider study's row and the native heat repeat in `tests/reproduction.rs`.
- 19 line 22: the board export's and drawings' `Basis` text is written by hand beside the exporter; check it still matches `lince_ecad::fabrication` (millimetres, y reversed, source origin). A delivery output built anywhere else must call `based_on` or it blocks as unbound.
- Behavior 93: `lamps::follow` runs after the Castle's Undo and Redo only; it assumes Undo removes the newest placements (linear undo). A copy placed again by Redo starts fresh from now. Other paths that change the scene do not call it.
- 06 line 14: `materials/library.json` gains an optional `friction` list (absent when empty, so older documents stay byte-identical). A revision with a property whose name starts with `friction` is now refused on Start and Revise. `Test conditions` keeps a hand-entered value's conditions as its `OriginalValue`.
- 06 line 13: `library::property_of` now refuses a specimen-sourced value for a region unless a measured `<name>.coupon` in the same revision agrees within twice the combined uncertainty; check that 07, 08 and 12 callers say why. `predict::elastic` takes cubic grains only (Castle `Crystal constants`).
- 06 line 15: `evidence/materials/<name>.fit.json` is read by `coupons::Fit` (schema `lince.coupon-fit/1`); coupon metadata gains optional `conditioning` and `calibration`. The fit's acceptance rule (half band plus twice the fitted variation) is a choice to review.
- 17 line 12: `Session::assembly_experiment` marks a terminal required when a connector of its device carries it with role `return`; signal contacts become direct (0 ns) edges. Only the Castle's `Assembly experiment` compiles it; nothing launches it on the master yet (17 line 7 stays open for that).
- 17 line 16: `coupled::Budget` is reported by the Castle's `Drive stand` (steady, nothing stored, zero uncertainties). The older `coupled::balance` is unchanged and still used by the acceptance test.
- `library.rs` `Kept part changes` reads `Session::journal_sources()` on every turn; if that is slow on a large project, cache it per saved revision.

## Checked and left open on 2026-12-18 (code exists, not whole or not wired)

- 17 line 51: `motor::Stand` is now on the Castle (`Drive stand`), but the losses go to no 07 heat study and the rail warning leads to no waveform view.
- Blink 77: the room is saved and resumed now, but the case still needs building the lamp from loose parts and a new-process reopen.
- Fidelity 39: the LED's split of power into light and heat has no model, so heat cannot be counted once.
- Workbench 34: needs the 3D scene shape and light output of the substitute.
- Workbench 35: no As wired comparison of the substitute against the contact graph.
- Behavior 66: nested fixtures are not modeled.
- Behavior 39: see the known defect above.
- Commodity 45: the board path is missing.
- Potentiometer 59: needs the 3D knob gesture.
- Package 155 and 20-acceptance lines 7–8: `acceptance.rs` exists, but no `requirements/` or `evidence/` format, Castle control or reopen uses it.
- 19 line 21: the delivery has no paste or silkscreen layers.
- Verification 6: `crates/interface/verification/ailuros.json` maps 46 of 365 items.
- Package 154: derived members record input paths, not input digests; the fix changes the v1 manifest.
- Potentiometer 61: needs a second installation and a personal library model.
- Openness 80: the `ailuros-independent-build` case uses controls ("Compare wiring", "Component value", "Start run") that may not be in the Ailuros panel.
- Openness 84: no bill of materials exists yet (19 is open).
- 12 line 27: needs reference-plane gap analysis.
- Custom 24 and Ailuros 96: the `ailuros-custom` case is hollow; its thermal study is a generic run and 07 is open.
- Ailuros 97: the case does not cover "a simulation leaves physical validation open".
- Authoring 73: specialized geometry workers and FMI under the same constraints are planned; FMI 8 and 9 are open.
- 10 line 42: no hierarchical sheet authoring (selection into a sheet, fork, sheet path trace).
- 02 line 42: unit installs are scene edits, so undo moves the record; no fresh-identification or return-to-service step.
- 21 line 19: no reassignment of a bound unit with access removal and recalibration.
- 09 lines 52 and 56: too wide to verify in one round.
- Package 153: the experiment recipe is free JSON; no typed study record (mesh, loads, time grid, omitted results), and 07/08 are open.
- 21 line 8: the ledger is tested; "no inherited permissions" after a unit exchange needs a link from scene unit slots to bench binding placements, which does not exist.
- Authoring 99: 9 of its 17 named tests are missing (bridge_from_blank, bench_source, divider_tolerance, bench_scope, bench_limits, detail_transfer, detail_budget, blink_drift, drive_rail), and it covers every named test in 01–23.
- 16 line 22: hand motions use Stage hit testing and cancellation, and the trace names causes, but there is no visible hand pointer (Hover is dropped) and no Stage drawing for one.
- 05 line 15: no harness routing (clamps, slack, bend radius, strain relief, swept loop).
- 18 lines 12–19 and 34: each needs the controller or pose estimator, which does not exist.
- Openness 77: no candidate collection; projects hold no Cargo files and no reviewed job runs `cargo metadata`.
- 17 line 7: the compiler, adapters and clock authority exist, but `Compiled::launch` has no caller in the app; it needs 17 line 6's Coupled experiment.
