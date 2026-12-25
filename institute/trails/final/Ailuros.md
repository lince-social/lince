# Ailuros

[Final](README.md) · [Software inventory](../../../crates/interface/verification/ailuros-inventory.json) · [Archived specification](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Ailuros.lingua) · [Verification map](../../../crates/interface/verification/ailuros.json) · [Delivery rules](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Delivery.lingua)

**360 of 365 software requirements are marked validated.** Five still need evidence on one revision. Start with opening and editing a cold project, then obtain both warm comparisons. Keep [reference-machine and physical trials](#physical-trials) separate.

The [latest full run](https://github.com/lince-social/lince/actions/runs/51722240070) tested `5759ce16d`. The meter and painted workspace figures below are earlier [GPU replays](https://github.com/lince-social/lince/actions/runs/51694828843) at `d0775c237` while other tests were running. Use them for diagnosis only.

<a id="ailuros-measurements"></a>

## Five software checks

### 1. [Performance 9](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Performance.lingua#L9) · Keep edits local and account for their cost

- [ ] Change one occurrence among 100. Verify one publication per accepted edit, zero unrelated solves or mesh rebuilds and the same result as a full rebuild. Count events at their source, report outside the timed interval and never scan the whole document per frame. Preserve the ten existing workflows and check with counters off.

[Cold comparisons](https://github.com/lince-social/lince/actions/runs/51722240070/job/159917819736) repeatedly exceeded 10% on the first project's open, change, undo and save in both builds. The second project's save also regressed in release. No assembly operation exceeded the limit repeatedly this time. Both versions made 390 successful sync calls per diagnostic replay. The cause of the elapsed-time differences remains open.

Opening a project now reuses the source blobs just committed to the journal. Local traces of the two Divider fixtures showed 14 and 16 chunk reads falling to one each before the first draft write. Recovery and export preserved the original bytes. Measure the effect on the next paired build.

Compare the [paired timings](../../../.github/ailuros-authoring-report.py) with [separate traces of both executables](../../../.github/ailuros-authoring-waits.py) after a failed comparison. Check elapsed time, thread CPU, runnable delay where available and durable writes. Never add overlapping waits or substitute a traced run for a timed pair. Recheck isolated save and undo. Preserve save and retry guarantees.

### 2. [Workbench 44](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Workbench.lingua#L44) · Show the correct reading promptly

- [ ] Alternate the loaded 10 kΩ knob between 25% and 75% for 100 accepted changes. Verify 20/19 V and 60/19 V in order, one control solve per change and the first frame showing each answer. Interleave invalid entries and require unchanged readings and counts.

Both [meter runs](../../../crates/interface/cases/ailuros-bench-timing.case) painted all 100 readings and rejected the invalid inputs after changes 1, 50 and 99. The 95th percentile was 33.58 ms with counters and 34.02 ms without. The instrumented run recorded 100 control solves, zero backlog and a maximum reading age of 35.42 ms. Repeat on the qualifying build. Keep the [overload test](../../../crates/interface/src/driver/experiment/view/clock/burst.rs) at 102 solves with no lost inputs or electrical events. Report actual speed, backlog and reading age. Reject a missing reading or p95 ≥100 ms.

### 3. [Performance 6](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Performance.lingua#L6) · Make comparisons reproducible

- [ ] Audit the [installation record](../../../crates/interface/src/driver/cost.rs) on both builds. Freeze binary and feature identities, inputs, assets, seed, providers, machine, power, display, worker limits, memory and cache state. Reject incomplete or mismatched records, reused profiles and competing jobs.

The [warm runner](https://github.com/lince-social/lince/actions/runs/51722240070/job/159917819770) never gave either build ten consecutive quiet seconds within 120 seconds. Neither timed comparison started. Local warm replays matched all ten inputs in both builds. CI now gives only a blocked first launch one fresh runner. Keep the original storage log, the same limits and every measured failure.

Confirm the recorded digests match both programs. Verify that empty folders and zero-byte files cannot warm a profile, unreadable caches stay unqualified and a second driver disqualifies the run even under a different executable name. Retain process, worker, live heap and simultaneous memory peaks separately.

### 4. [Performance 7](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Performance.lingua#L7) · Stay responsive under background load

- [ ] Start cold with empty application caches. Repeat the same 25 select, navigate, edit and undo visits warm, then mixed with 256 observed Blink lamps. Fix the camera and input order. Track simulation, elapsed and CPU time separately.

| 60 Hz workspace | Warm | Mixed | Required |
|---|---:|---:|---:|
| Timely callbacks | 957/958 | 991/991 | ≥99% |
| Median Stage CPU | 0.30 ms | 0.34 ms | ≤1 ms |
| Press to visible feedback, p95 | 23.59 ms | 23.86 ms | ≤33 ms |
| Continuous wakes at rest | 0 | 0 | 0 |

Both instrumented series recorded 175 events, 200 presses and zero foreground jobs. The warm run missed one GPU deadline. Mixed/warm elapsed time was 1.03 with counters and 1.06 without. Both [Blink runs](../../../crates/interface/cases/ailuros-blink-room.case) processed 30,720 changes in 60 simulated seconds with zero solver work or backlog. Repeat on idle hardware with the fixed baseline, verify the 1.25 limit and inspect each late frame.

### 5. [Performance 8](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Performance.lingua#L8) · Catch regressions even after a fast retry

- [ ] Run five alternating pairs per workload with matching audit and release features. Keep raw samples, order, medians, worst runs and failures. Compute p95 per run at sorted rank `ceil(0.95 × n)`. Fail timeouts and missing completions.

All 160 cold trials reconciled with their raw data. The last audit series was still noisy. The final release series was comparable but earlier repeated regressions remain open. Keep the [original series and every retry](../../../.github/ailuros-authoring-report.py). Investigate repeated increases above 10% in time or peak live memory and throughput drops above 10%, including individual operations. Document the cause and repair or accepted tradeoff before changing a baseline.

## Close the software round

1. Run [all Ailuros groups](../../../.github/workflows/ailuros.yml) and the [release build](../../../.github/workflows/build.yml) on one `main` revision. Use the fixed baselines for [authoring](https://github.com/lince-social/lince/actions/runs/50669002981), [workspace](https://github.com/lince-social/lince/actions/runs/50732147311) and [meter and Blink](https://github.com/lince-social/lince/actions/runs/50683223908).
2. Reconcile all 365 item keys against the [verification rules](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Verification.lingua). Include installed packages, missing and configured providers, [independent tools](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Tools.md) and GPU replays of skipped paint checks. Record failures, retries and artifact hashes in `target/ailuros-runs/<run-id>/review/`.
3. Have an independent reviewer update each inventory status and cite the proving run in the commit. Keep item IDs stable when wording changes. Reopen failures and missing evidence. Close at **365/365 on one revision**. Never combine passing results across revisions.

## Physical trials

Track the [36 separate trial claims](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Trials.lingua) with their own evidence. A person confirms performance on an idle, recorded installation, including meter p95 below 100 ms. Use `drive --reference FILE --baseline PROGRAM --trials 5` and validate [painted comparisons](../../../.github/ailuros-foreground.py) with `--qualify` and `--cross-check`. Keep the physical bench, custom hardware and independent builder trials open until observed.
