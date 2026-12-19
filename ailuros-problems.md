# Ailuros problems found in pass one

Source review of `7c7bfb3db` on 19 December 2026. The plan has 365 checkboxes. Of these, 138 are open, 227 are marked coded and none are validated. This review sampled the coded work. It does not establish how many of the 227 meet every [delivery rule](institute/trails/ailuros/Delivery.lingua#L13).

No builds, tests or interface cases ran. The proposed checks below describe what to write or inspect during pass one and verify during pass two. Only the manager changes plan marks after independent review.

## 1. Changed supplier files can remain in a recipient copy

[Openness, line 79](institute/trails/ailuros/Openness.lingua#L79) requires a copy rebuilt from permitted assets. [Session::recipient_copy](crates/ailuros-project/src/session.rs#L717) withholds a file only when [Review::item_at](crates/ailuros-project/src/dependencies.rs#L636) finds its exact digest and the matching item is excluded. If a supplier file changes at the same path, the new digest can have no match. The file then enters the candidate copy without a decision for those bytes. This finding concerns copy construction. The review found no evidence of an actual transfer.

Extend the [supplier table test](crates/ailuros-project/tests/dependencies.rs#L600) by replacing the table at the same path after declaring it. Keep the changed supplier file out of the copy until the new revision is approved. Check that the dependent fit is flagged, the author's original project is untouched and unrelated project files still travel.

## 2. The installed energy display covers only a steady drive

[Simulation, line 16](institute/trails/ailuros/17-simulation.lingua#L16) requires stored energy changes, thermal transfers and measurement uncertainty. The [Drive stand](crates/interface/src/driver/ailuros_project/power.rs#L1674) uses a one-second interval, empty storage and thermal lists, and zero uncertainty for every term. Those choices fit a steady example. The [library tests](crates/ailuros-project/tests/energy_budget.rs#L35) exercise richer inputs, but the review found no installed route for a builder to supply them.

Trace a project with a measured temperature rise and a winding loss that also enters the thermal model. Show the same boundary and interval for every term. Compare the residual with a hand calculation, count the loss once and display both numerical tolerance and measurement uncertainty.

## 3. The native bench test contradicts the credit rule

The [journey table](crates/interface/src/driver/requirements.rs#L106) requires the native bench and its reopen case to pass in sequence. The [credit test](crates/interface/src/driver/requirements.rs#L756) expects a single case and awards credit for the first half alone.

Check that the bench alone, reversed order and a failed reopen each receive no credit. Both halves passing in order should receive credit. Keep the single-case assertion on a requirement with a genuine one-case journey.

## 4. One interface case is missing from the bundled suite

Of 78 Ailuros case files, 77 appear in [BUNDLED](crates/interface/src/driver/suite.rs#L410). The missing file is [ailuros-laboratory-offers.case](crates/interface/cases/ailuros-laboratory-offers.case). Its tags alone cannot select it through the bundled suite.

Confirm its intended selection, register it if it belongs in the suite and check that it appears once. Preserve the mandatory Protein case at the start.

## 5. Three named tests need a traceable match

Of 19 coded checkboxes beginning with a named test, 16 have an exact Rust test function name. Three have related tests with longer names. A name mismatch alone does not establish missing behavior.

| Planned test | Related source | Review needed |
| --- | --- | --- |
| [lamp_energy](institute/trails/ailuros/12-power.lingua#L21) | [Power tests](crates/ailuros-project/tests/power.rs#L252) and [integrated current](crates/ailuros-project/tests/power.rs#L456) | Compare both analytical expectations with the recorded energy. |
| [firmware_target](institute/trails/ailuros/14-firmware.lingua#L8) | [Target results](crates/ailuros/tests/ailuros_c3.rs#L130) and [build chain](crates/ailuros/tests/firmware_chain.rs#L236) | Trace the host, target and stale-image outcomes separately. |
| [drive_detail](institute/trails/ailuros/17-simulation.lingua#L59) | [Drive comparison](crates/network-solver/tests/drive.rs#L182) | Check both operating points and the startup refusal. |

For each row, identify the builder's route and the independently derived expected result. Give the covering test the plan's exact name so the manager can locate it in the validation results.
