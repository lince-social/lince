# Stage 119 handoff note (agent, 2026-12-05)

These notes go with `119-run-a-repeatable-circuit-experiment.lingua`, which agents do not edit. The stage has **not passed**. Following the swarm's rules, the code was written without being compiled or run. CI on the `stage-119` branch compiles it, runs clippy and runs the tests of the changed crates. Nothing has been measured, and the showcase case has not been run.

Branch `stage-119` starts at `origin/stage-117` (stage 117's probes, capture and bench in `crates/network-instruments`, on stage 071's solver) with `origin/main` merged in. Stage 118 (`origin/stage-118`) was read but not merged: it adds `diagnosis.rs` and `watch.rs` beside this stage's `experiment.rs`, so merging the two touches only `lib.rs`, `driver.rs`, `panel.rs` and `suite.rs`, in neighbouring lines.

## What was built

| Item | Where | What |
| --- | --- | --- |
| EWB.T04: an experiment on an identified revision | `crates/network-instruments/src/experiment.rs` | A `Revision` is a circuit's elements, reference and revision number. `RevisionId` is that number plus an FNV fingerprint of the reference and every element. An `Experiment` is saved on one `RevisionId` and holds probes (stage 117's), `Override`s (trial-only parameter values in SI units), an input timeline of `Change`s at integer simulated times, `Assertion`s with `Tolerances`, an optional finite `Sweep` of one element's parameter, and `Limits`. Run against any other revision, it is refused as `Stale` |
| Assertions | same | `At` checks a value at a grid time within `absolute + relative·|expected|`. `Within` requires every sample in a window to lie in [min, max], and reports the sample nearest the band's edge. `Crosses` asks for the first sample at or past a level in an edge's direction, within the time tolerance, and refuses a time tolerance finer than the sample period (`BelowResolution`). The verdicts are `Pass(observed)`, `Fail(observed)`, `Missing` (the record covers the deadline and no crossing happened), `Incomplete` (the record ended first: a stop time or a step limit) and `Unsupported` (a probe the circuit does not have, or an index past the probes) |
| D15a.2, M5.R1, M5.R6: one clock, one master | same (`Trial`) | Each candidate is a `Trial`: a stage-117 `Bench` (one solver group with its probes) plus the resolved timeline, implementing `Stepping`. All candidates are domains of one `lince_kernel::Master`, which advances them to the stop time. A trial is due at its next sample or its next change, and is not due at all once its record is complete or it has stopped. A change is an accepted `Group::edit` at its time (new `Bench::edit`, 7 lines in `bench.rs`), which carries capacitor voltages over. A sample due at the change's time reads the state before it (the change takes the next microstep). Recording uses the bench's own capture with a level every reading meets, `pre` 0 and `post` stop/period, so there is no second sampling path. Time is integer nanoseconds and nothing depends on wall time |
| Compare and adopt | same | `Results::compare(a, b)` gives, for each probe, the largest difference over common sample times and its time, plus the assertions whose verdict changed in kind. `Experiment::adopt(circuit, results, run)` returns an `Adoption`: the next revision with the swept value and nothing else changed (overrides and timeline stay in the experiment), and the `Adopted` edit (base revision, element, parameter, from, to). It is refused for a stale revision, results of another experiment or revision (`StaleResults`), no sweep, an unknown run, or a run that did not pass every assertion (`NotPassed`). `Adoption::undo` puts the old value back as one more revision |
| Save and reopen | same | `Experiment::save` writes one line per item. Every real number uses Rust's shortest round-trip form, so `Experiment::open(save(e)) == e` exactly. `Experiment::record(results)` keeps `Results::digest()`, an FNV hash of the samples, verdicts, stops and steps (wall time excluded), and `Results::reproduces(experiment)` checks a new run against it. `fingerprint()` hashes the saved form without the record, and results carry the fingerprint of the experiment that produced them |
| DEB.8: budgets | same | `Experiment::check` previews the runs before anything runs. The preview (`Plan`) gives the candidates, samples per run, total recorded values, the largest group's unknowns, retained bytes and the step limit. It refuses more than `Limits::candidates` (at most 64) candidates, more than `Limits::values` (at most stage 117's `MAX_VALUES`) recorded values, more than 1024 changes or 256 assertions, and parameters outside their model's domain. Each run reports `Budget { unknowns, bytes, steps, simulated_ns }` and steps per simulated millisecond. A trial past `Limits::steps` stops (`Stop::Budget`), checked at every communication point. `Results::wall_ns_per_simulated_ms` is measured wall time and kept out of the digest |
| Showcase | `crates/interface/src/driver/experiment.rs`, one button on its own row in `driver/panel.rs` | The Laboratory's **"Circuit experiment"** button (see below) |

## Completion check (written, not run)

`crates/network-instruments/tests/experiment.rs`:

**Fixture.** Revision 1 of an RC low-pass: a 5 V supply (element 0, nets 1–0), 2.2 kΩ (element 1, nets 1–2) and 1 µF (element 2, nets 2–0, from 0 V). The experiment overrides the supply to 0 V and steps it to 5 V at 0.1 ms. It records net 2 every 10 µs to 4.1 ms (411 samples) and sweeps element 1 over 470 Ω, 1 kΩ, 2.2 kΩ and 4.7 kΩ. The specification's assertions are: 2.5 V rising at 0.793147 ms ± 20 µs (τ·ln 2 for τ = 1 ms), 3.1606 V ± 5 mV at 1.1 ms, and 4.7–5.0 V from 3.1 ms to 4.1 ms.

| Check | Test | Expected |
| --- | --- | --- |
| Sweep against the analytic RC, compare, adopt, reopen, reproduce | `completion_check_sweep_compare_adopt_reopen_and_reproduce` | **Preview:** 4 candidates, 411 samples, 1644 values, 4 unknowns. **Analytic:** every sample of every run is within 1 mV of 5·(1 − exp(−(t − 0.1 ms)/RC)), and 0 before and at the step. **Verdicts:** 470 Ω gives fail, fail, pass (crossing 0.430 ms, 4.40 V); 1 kΩ gives pass, pass, pass (crossing 0.800 ms); 2.2 kΩ and 4.7 kΩ fail all three. Each crossing is within two periods after the analytic crossing time. **Compare:** 1 kΩ against 2.2 kΩ changes all 3 verdicts, with the largest difference about −1.414 V near 1.55 ms, matching the analytic within 2 mV. 470 Ω against 1 kΩ changes assertions 0 and 1. **Adopt:** run 0 is refused `NotPassed(0)`. Run 1 gives revision 2, which equals the fixture with 1 kΩ and keeps the supply at 5 V; `from` is 2200 and `to` is 1000. Undo gives revision 3 with the original elements and fingerprint. **Reopen:** `open(save)` equals the experiment, its saved form and fingerprint are unchanged, the rerun's runs are equal and its digest matches the record. The experiment is `Stale` on revision 2; moved there with `on`, the old results are `StaleResults`; without the sweep, 1 kΩ alone passes with the same samples |
| Incomplete and unsupported | `incomplete_records_and_unsupported_observations_are_reported` | A probe on net 9 has no slot. Assertions on it, and on probe index 7, are `Unsupported`. A value at 5 ms is `Incomplete`, and so is a falling crossing expected at 9 ms. A falling crossing expected at 1 ms that never happens is `Missing` |
| Step limit | `a_run_stops_at_its_step_limit_and_reports_what_it_could_not_check` | With `steps = 50`, every run stops (`Stop::Budget`) by 0.61 ms. The value and band assertions are `Incomplete`, and so is 1 kΩ's crossing. A second run is identical |
| Refusals before running | `an_experiment_past_its_limits_or_off_its_revision_is_refused_before_it_runs` | Stale revision. 65 candidates against limit 16, then against the cap of 64. 1644 values against 1000. A 5 µs time tolerance on a 10 µs period. An off-grid `At`. An initial condition in the timeline. Unknown element 7. Farads on a resistor. A negative resistance. No probes |
| Saved form | `a_saved_experiment_with_every_kind_of_line_reads_back_exactly` | A meter, a current probe, an initial-condition override, a falling crossing, relative tolerance and custom limits all read back equal. A foreign first line is refused at line 1, and a bad number is refused too. The meter's loading enters each candidate's circuit |

```sh
cargo test --locked -p lince-network-instruments
cargo test --locked -p lince-interface --lib driver::experiment
```

## Laboratory showcase

The Laboratory panel has a button **"Circuit experiment"** on its own row under the events and scope benches. It runs the fixture above and shows:

- **Status:** `Circuit experiment: 4 resistors swept, 1 kΩ passes, 3 fail; adopted 1 kΩ as revision 2; reopened and reproduced`
- **Lines:**
  - one line per run with τ, its tally and each verdict
  - the analytic comparison with its largest error
  - the adoption (the supply stays 5 V) and the refusal of 470 Ω
  - the reopened run's digest
  - revision 2 alone passing
  - the assertions, the preview, the 1 kΩ / 2.2 kΩ comparison and the budget line (unknowns, bytes, steps and wall time per simulated millisecond)
  - the 50-step limit stopping every run

**Replay:** `crates/interface/cases/workspace-119-circuit-experiment.case` (tag `workspace`, registered in `BUNDLED`). **Not run.**

## Remaining limits

- **Crossing resolution.** A crossing is decided at sample resolution (the first sample at or past the level). The solver's nanosecond threshold location (stage 117's edge trigger) is not used for assertions.
- **Change and sample at one time.** A sample due exactly at a change's time reads the state before the change.
- **Step limit granularity.** The limit is checked at communication points (every sample and change), so a run can overshoot it by the steps of one sample period.
- **CPU per simulated millisecond.** This is the wall time of the whole sweep divided by runs and simulated time, measured in-process on whatever machine runs it. No named-device measurement has been made.
- **Not covered here.** No canvas Sand and no live tuning during a run: the timeline is the declared synchronized change, and any other change is a new run. No numeric-trace export, no two views, no cancellation of a running sweep. Pulses, decimation and the fault cases of EWB.T05 belong to stages 117 and 118.
- **Probe ids.** A meter's loading element id must not collide with circuit ids, as in stage 117.
- **Owner's steps.** The completion box and the handoff line on the card are the owner's to fill in.
