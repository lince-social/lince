# Ailuros

[Final](README.md) · [Software inventory](../../../crates/interface/verification/ailuros-inventory.json) · [Archived specification](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Ailuros.lingua) · [Verification map](../../../crates/interface/verification/ailuros.json) · [Delivery rules](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Delivery.lingua)

**360 of 365 software requirements are marked validated.** Five are implemented and still need evidence. Start with the assembly slowdown and meter coverage. Review the other three against the same build. Keep [reference-machine and physical trials](#physical-trials) separate.

The figures below come from the [full run](https://github.com/lince-social/lince/actions/runs/51622399006), [release](https://github.com/lince-social/lince/actions/runs/51622392037) and local replays of `2527ad4f1`. Compilation overlapped the GPU runs. Use these figures for diagnosis only.

<a id="ailuros-measurements"></a>

## Five software checks

### 1. [Performance 9](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Performance.lingua#L9) · Keep edits local and account for their cost

- [ ] Change one occurrence among 100. Verify one publication per accepted edit, zero unrelated solves or mesh rebuilds and the same result as a full rebuild. Count events at their source, report outside the timed interval and never scan the whole document per frame. Preserve the ten existing workflows and check with counters off.

**Investigate first.** Warm [assembly repair publication](../../../crates/interface/src/driver/ailuros_project/workload/edits/boards.rs) took 32.7% and 10.1% longer in two series, then beat the baseline in six. A separate trace spent 0.90 of 1.83 ms on four filesystem syncs. Compare CPU, scheduling waits and durable writes on both builds before assigning a cause. Recheck [assembly move](https://github.com/lince-social/lince/actions/runs/51460955760/job/159061569518), isolated save (+26.2%) and undo (+17.7%). Preserve save and retry guarantees.

### 2. [Workbench 44](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Workbench.lingua#L44) · Show the correct reading promptly

- [ ] Alternate the loaded 10 kΩ knob between 25% and 75% for 100 accepted changes. Verify 20/19 V and 60/19 V in order, one control solve per change and the first frame showing each answer. Interleave invalid entries and require unchanged readings and counts.

All 100 readings matched. The 95th percentile was 35.07 ms with counters and 34.68 ms without. Repeat the [meter case](../../../crates/interface/cases/ailuros-bench-timing.case) with and without counters on the same release. Check all 100 painted readings and the rejected inputs after changes 1, 50 and 99. Keep the [overload test](../../../crates/interface/src/driver/experiment/view/clock/burst.rs) at 102 solves with no lost inputs or electrical events. Report actual speed, backlog and reading age. Reject a missing reading or p95 ≥100 ms.

### 3. [Performance 6](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Performance.lingua#L6) · Make comparisons reproducible

- [ ] Audit the [installation record](../../../crates/interface/src/driver/cost.rs) on both builds. Freeze binary and feature identities, inputs, assets, seed, providers, machine, power, display, worker limits, memory and cache state. Reject incomplete or mismatched records, reused profiles and competing jobs.

Verify the [matching omissions test](../../../crates/interface/src/driver/cost.rs) and confirm that the recorded executable digests match both programs in each paired run. Retain process, worker, live heap and simultaneous memory peaks separately.

### 4. [Performance 7](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Performance.lingua#L7) · Stay responsive under background load

- [ ] Start cold with empty application caches. Repeat the same 25 select, navigate, edit and undo visits warm, then mixed with 256 observed Blink lamps. Fix the camera and input order. Track simulation, elapsed and CPU time separately.

| 60 Hz workspace | Cold GPU observation | Required in warm and mixed runs |
|---|---:|---:|
| Timely callbacks | 1,039/1,040 | ≥99% |
| Median Stage CPU | 0.30 ms | ≤1 ms |
| Press to visible feedback, p95 | 24.17 ms | ≤33 ms |
| Continuous wakes at rest | 0 | 0 |

Reconcile 175 events, 200 presses and zero jobs per instrumented series. Inspect each late frame. Check mixed/warm elapsed time ≤1.25 on the GPU. Repeat the [Blink budget](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Performance.lingua#L24), including 30,720 changes in 60 simulated seconds with zero solver work or backlog.

### 5. [Performance 8](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Performance.lingua#L8) · Catch regressions even after a fast retry

- [ ] Run five alternating pairs per workload with matching audit and release features. Keep raw samples, order, medians, worst runs and failures. Compute p95 per run at sorted rank `ceil(0.95 × n)`. Fail timeouts and missing completions.

All 13 mapped Rust checks passed. Repeat the noisy cold release baseline and warm audit candidate. Keep the [original series and every retry](../../../.github/ailuros-authoring-report.py). Investigate repeated increases above 10% in time or peak live memory and throughput drops above 10%, including individual operations. Document the cause and repair or accepted tradeoff before changing a baseline.

## Close the software round

1. Run [all Ailuros groups](../../../.github/workflows/ailuros.yml) and the [release build](../../../.github/workflows/build.yml) on one `main` revision. Use the fixed baselines for [authoring](https://github.com/lince-social/lince/actions/runs/50669002981), [workspace](https://github.com/lince-social/lince/actions/runs/50732147311) and [meter and Blink](https://github.com/lince-social/lince/actions/runs/50683223908).
2. Reconcile all 365 item keys against the [verification rules](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Verification.lingua). Include installed packages, missing and configured providers, [independent tools](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Tools.md) and GPU replays of skipped paint checks. Record failures, retries and artifact hashes in `target/ailuros-runs/<run-id>/review/`.
3. Have an independent reviewer update each inventory status and cite the proving run in the commit. Keep item IDs stable when wording changes. Reopen failures and missing evidence. Close at **365/365 on one revision**. Never combine passing results across revisions.

## Physical trials

Track the [36 separate trial claims](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Trials.lingua) with their own evidence. A person confirms performance on an idle, recorded installation, including meter p95 below 100 ms. Use `drive --reference FILE --baseline PROGRAM --trials 5` and validate [painted comparisons](../../../.github/ailuros-foreground.py) with `--qualify` and `--cross-check`. Keep the physical bench, custom hardware and independent builder trials open until observed.
