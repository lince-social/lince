# Ailuros

[Final](README.md) · [Software inventory](../../../crates/interface/verification/ailuros-inventory.json) · [Archived specification](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Ailuros.lingua) · [Verification map](../../../crates/interface/verification/ailuros.json) · [Delivery rules](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Delivery.lingua)

**365 of 365 software requirements revalidated at [`fa99eaeb7`](https://github.com/lince-social/lince/commit/fa99eaeb7c8f3f6159b1312397ee20de07c7377c).** The [36 physical and reference claims](#physical-trials) cover 32 distinct trials, all still open.

## Software evidence

The [full run](https://github.com/lince-social/lince/actions/runs/51945158967) and [release build](https://github.com/lince-social/lince/actions/runs/51945162189) cover all 1,120 Rust checks and 290 case mappings across 131 distinct cases. Debug and packaged release each passed 118/118. The packaged release passed 51/51 painted cases. GPU replays covered all 129 steps skipped without painting. Both installations matched the release hashes and passed with providers absent and configured.

The full workflow remains red. Its storage retry fixture omitted the archived binary revision. The [fixture correction](https://github.com/lince-social/lince/commit/0e7bb2f724955a91973d7d379a490eeeaa040389) passed the [graph checks](https://github.com/lince-social/lince/actions/runs/51945476194). Three authoring profiles needed [separate measurements](#ailuros-measurements). Every replay used the original candidate and baseline binaries.

To revalidate, match each stable key to `verification.tally.items`, the recipe digest and the revision in every report. Treat missing, conflicting, stale and skipped evidence as unresolved until checked. Reopen affected items on regression. Keep reports and hashes in `target/ailuros-runs/<run-id>/review/`. The local review for 51945158967 includes `assessment.md`, `native-tallies.json`, `authoring-history.json`, `recurrence-review.json` and `software-review.json`.

## Checks to preserve

| Requirement | Evidence to preserve |
| --- | --- |
| Performance 6 · installation | Match both binary hashes, features, inputs, seed, machine, power mode, display, worker limits, providers and cache state. Require separate scratch profiles and a quiet machine for performance. Refuse incomplete or mismatched records. |
| Performance 7 · Workspace | Run the same 25 visits warm and with 256 observed Blink timers. Match the background events to the measured interval and verify 30,720 changes in the separate one-minute Blink run. Preserve 200 presses, 175 events and zero foreground jobs in the audit. At 60 Hz require ≥99% of callbacks on time, median Stage CPU ≤1 ms, feedback p95 ≤33 ms, zero continuous wakes at rest and mixed/warm elapsed ≤1.25. Check the painted run with counters off too. |
| Performance 8 · comparisons | Alternate which version runs first for five pairs. Retain every sample, median, worst result, failure and retry. Compute p95 per run at one-based rank `ceil(0.95 × n)`. Missing completions, timeouts and failed hard limits stay failed. Investigate increases above 10% in median time or peak live bytes and throughput losses above 10%. |
| Performance 9 · authoring | Keep all ten workflows and their scales. Count events and jobs at their owner, aggregate at interval boundaries and report outside the timed path. Compare cold and warm with instrumentation off and with heap auditing. Require identical inputs, outcomes and receipt hashes. |
| Workbench 44 · meter | Alternate 25% and 75% on the loaded 10 kΩ knob for 100 accepted changes. Require every displayed result in order (20/19 V and 60/19 V) and p95 below 100 ms to the matching frame. Separate acknowledgement from display. Check rejection and overload, including backlog, sample age and zero lost electrical events. |

Keep the [Workspace](https://github.com/lince-social/lince/actions/runs/50732147311) and [meter and Blink](https://github.com/lince-social/lince/actions/runs/50683223908) baselines. An [earlier audit](https://github.com/lince-social/lince/actions/runs/51884541441) missed the 99% threshold with 953/963 callbacks on time. The fresh mixed Workspace audits delivered 961/967 and 1,028/1,031 on time. Mixed/warm ratios were 1.040 and 1.067 with counters and 1.076 and 1.082 without. All six meter replays displayed 100/100 readings in order with p95 between 34.04 and 35.28 ms.

<a id="ailuros-measurements"></a>

## Authoring comparison

Reopen both Divider revisions and their 1, 10 and 100 isolated occurrences. Select J1.2, change W1, undo, verify the receipt and reopen the saved project. Move J1 in the single and 100-occurrence assemblies, repair the cutout and verify delivery. Require one publication per accepted edit, one affected occurrence, agreement with a full rebuild and zero unrelated solves, mesh builds or device actions. Retain the CPU, elapsed, bytes, cache and peak measurements for each operation.

Compare to the [fixed baseline](https://github.com/lince-social/lince/actions/runs/50669002981). The table gives candidate divided by baseline in the final round of the first qualifying job for each profile. Executions include both versions across all rounds of that job. Save ends at the Divider receipt. Repair ends at J1 publication.

| Profile | Executions | Elapsed | Save | Repair | Peak live bytes | Throughput |
|---|---:|---:|---:|---:|---:|---:|
| [Cold release](https://github.com/lince-social/lince/actions/runs/51954226396) | 40 | 0.866 | 0.931 | 0.907 | off | 1.154 |
| [Cold audit](https://github.com/lince-social/lince/actions/runs/51954222609/attempts/2) | 60 | 0.860 | 0.944 | 0.947 | 1.071 | 1.163 |
| [Warm release](https://github.com/lince-social/lince/actions/runs/51945158967) | 40 | 0.895 | 1.004 | 0.746 | off | 1.118 |
| [Warm audit](https://github.com/lince-social/lince/actions/runs/51954362813) | 80 | 0.862 | 0.995 | 0.880 | 1.070 | 1.160 |

The [replay workflow](../../../.github/workflows/ailuros.yml) can recheck a single profile on a fresh runner. Select `scale-release` or `scale-audit`, set `authoring_replay` to the candidate run, `authoring_baseline` to the fixed run and `replay_temperature` to the cache state. Check the candidate and baseline SHA-256 values before crediting the result.

Keep the [earlier J1 increase](https://github.com/lince-social/lince/actions/runs/51797055222), [cold controls](https://github.com/lince-social/lince/actions/runs/51806419971), [warm save and repair failures](https://github.com/lince-social/lince/actions/runs/51860099197) and [previous review](https://github.com/lince-social/lince/blob/fa99eaeb7c8f3f6159b1312397ee20de07c7377c/institute/trails/final/Ailuros.md) in the history. The fix removed copies during save and repair while preserving durable writes.

All four profiles qualified. Keep all 610 CI executions, including the [inconclusive cold audit](https://github.com/lince-social/lince/actions/runs/51954222609/attempts/1). Local timings remained unstable with one agent. Keep watching Divider save and undo with one isolated occurrence. Repeated undo increases exceeded 10% in individual rounds where both versions varied by more than 10%. Across all stable rounds, including those failures, the median cold Card undo ratio was 1.025 for elapsed time and 0.944 for CPU. The warm Bench undo ratio was 0.981 for elapsed time. The [Card](https://github.com/lince-social/lince/actions/runs/51954830926), [CPU](https://github.com/lince-social/lince/actions/runs/51955469192) and [Bench](https://github.com/lince-social/lince/actions/runs/51955612265) confirmations passed with both starting orders.

Require stable rounds with opposite starting versions and a clean final round. Inspect [all attempts](../../../.github/ailuros-authoring-report.py) and keep [wait traces](../../../.github/ailuros-authoring-waits.py) and same-binary controls separate. Record I/O pressure. In a noisy round, count an increase toward confirmation when the metric itself is stable. Investigate recurring flags across runners. A retry cannot clear a confirmed regression or a failed hard limit.

## Physical trials

Track the [36 separate trial claims](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Trials.lingua) with their own evidence. A person confirms performance on an idle, recorded installation, including meter p95 below 100 ms. Use `drive --reference FILE --baseline PROGRAM --trials 5` and validate [painted comparisons](../../../.github/ailuros-foreground.py) with `--qualify` and `--cross-check`. Keep the physical bench, custom hardware and independent builder trials open until observed.
