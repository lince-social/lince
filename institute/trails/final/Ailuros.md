# Ailuros

[Final](README.md) · [Software inventory](../../../crates/interface/verification/ailuros-inventory.json) · [Archived specification](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Ailuros.lingua) · [Verification map](../../../crates/interface/verification/ailuros.json) · [Delivery rules](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Delivery.lingua)

**365 of 365 software requirements validated at [`aad4e5506`](https://github.com/lince-social/lince/commit/aad4e550659b664c07f477e45276e16e3424772d).** The [36 physical and reference claims](#physical-trials) cover 32 distinct trials, all still open.

## Software evidence

The [full run](https://github.com/lince-social/lince/actions/runs/51894597490) and [release build](https://github.com/lince-social/lince/actions/runs/51894600538) cover all 1,120 Rust checks and 290 case mappings across 131 distinct cases. Debug and packaged release passed 118/118 each. GPU replays covered all 129 steps skipped without painting. Both installations matched the release hashes and passed with providers absent and configured.

The workflow remains red. Its warm comparison needed [a separate measurement](#ailuros-measurements) with the same binaries, and one Organ test failed in two jobs outside the map. The [Organ recheck](https://github.com/lince-social/lince/actions/runs/51898093100) passed both jobs after a test correction. No results from that revision counted toward Ailuros.

To revalidate, match each stable key to `verification.tally.items`, the recipe digest and the revision in every report. Treat missing, conflicting, stale and skipped evidence as unresolved until checked. Reopen affected items on regression. Keep reports and hashes in `target/ailuros-runs/<run-id>/review/`. The local review for 51894597490 includes `assessment.md`, `native-tallies.json`, `authoring-history.json` and `software-review.json`.

## Checks to preserve

| Requirement | Evidence to preserve |
| --- | --- |
| Performance 6 · installation | Match both binary hashes, features, inputs, seed, machine, power mode, display, worker limits, providers and cache state. Require separate scratch profiles and a quiet machine for performance. Refuse incomplete or mismatched records. |
| Performance 7 · Workspace | Run the same 25 visits warm and with 256 observed Blink timers. Match the background events to the measured interval and verify 30,720 changes in the separate one-minute Blink run. Preserve 200 presses, 175 events and zero foreground jobs in the audit. At 60 Hz require ≥99% of callbacks on time, median Stage CPU ≤1 ms, feedback p95 ≤33 ms, zero continuous wakes at rest and mixed/warm elapsed ≤1.25. Check the painted run with counters off too. |
| Performance 8 · comparisons | Alternate which version runs first for five pairs. Retain every sample, median, worst result, failure and retry. Compute p95 per run at one-based rank `ceil(0.95 × n)`. Missing completions, timeouts and failed hard limits stay failed. Investigate increases above 10% in median time or peak live bytes and throughput losses above 10%. |
| Performance 9 · authoring | Keep all ten workflows and their scales. Count events and jobs at their owner, aggregate at interval boundaries and report outside the timed path. Compare cold and warm with instrumentation off and with heap auditing. Require identical inputs, outcomes and receipt hashes. |
| Workbench 44 · meter | Alternate 25% and 75% on the loaded 10 kΩ knob for 100 accepted changes. Require every displayed result in order (20/19 V and 60/19 V) and p95 below 100 ms to the matching frame. Separate acknowledgement from display. Check rejection and overload, including backlog, sample age and zero lost electrical events. |

Keep the [Workspace](https://github.com/lince-social/lince/actions/runs/50732147311) and [meter and Blink](https://github.com/lince-social/lince/actions/runs/50683223908) baselines. An [earlier audit](https://github.com/lince-social/lince/actions/runs/51884541441) missed the 99% threshold with 953/963 callbacks on time. After the Stage timing fix, mixed Workspace delivered 1,047/1,049 on time and 1,024/1,024 on repeat. Mixed/warm ratios were 1.061 and 1.067 with counters and 1.070 without. All four meter replays displayed 100/100 readings in order with p95 between 32.51 and 34.39 ms.

<a id="ailuros-measurements"></a>

## Authoring comparison

Reopen both Divider revisions and their 1, 10 and 100 isolated occurrences. Select J1.2, change W1, undo, verify the receipt and reopen the saved project. Move J1 in the single and 100-occurrence assemblies, repair the cutout and verify delivery. Require one publication per accepted edit, one affected occurrence, agreement with a full rebuild and zero unrelated solves, mesh builds or device actions. Retain the CPU, elapsed, bytes, cache and peak measurements for each operation.

Compare to the [fixed baseline](https://github.com/lince-social/lince/actions/runs/50669002981). The table gives candidate divided by baseline in each final qualifying round. Executions include both versions across all rounds of the qualifying job. Save ends at the Divider receipt. Repair ends at J1 publication.

| Profile | Executions | Elapsed | Save | Repair | Peak live bytes | Throughput |
|---|---:|---:|---:|---:|---:|---:|
| [Cold release](https://github.com/lince-social/lince/actions/runs/51894597490/attempts/2) | 40 | 0.905 | 0.971 | 0.918 | off | 1.104 |
| [Cold audit](https://github.com/lince-social/lince/actions/runs/51894597490/attempts/2) | 60 | 0.893 | 0.986 | 0.910 | 1.069 | 1.120 |
| [Warm release](https://github.com/lince-social/lince/actions/runs/51894597490/attempts/6) | 50 | 0.847 | 1.051 | 0.640 | off | 1.180 |
| [Warm audit](https://github.com/lince-social/lince/actions/runs/51920500995/attempts/1) | 80 | 0.900 | 1.066 | 0.958 | 1.067 | 1.111 |

The [replay workflow](../../../.github/workflows/ailuros.yml) can recheck a single profile on a fresh runner. Select `scale-release` or `scale-audit`, set `authoring_replay` to the candidate run, `authoring_baseline` to the fixed run and `replay_temperature` to the cache state. Check the candidate and baseline SHA-256 values before crediting the result.

Keep the [earlier J1 increase](https://github.com/lince-social/lince/actions/runs/51797055222), [cold controls](https://github.com/lince-social/lince/actions/runs/51806419971) and [warm save and repair failures](https://github.com/lince-social/lince/actions/runs/51860099197) in the history. The fix removed copies during save and repair while preserving durable writes. This review retained 1,220 CI trial executions including the [inconclusive comparisons](https://github.com/lince-social/lince/actions/runs/51894597490/attempts/1).

All four profiles qualified. Across the warm audit jobs, Divider save and Card undo each crossed the review threshold in two rounds on separate runners. In each flagged round, the individual operation varied by more than 10% on both binaries. A [separate confirmation](https://github.com/lince-social/lince/actions/runs/51922075742/attempts/3) passed with both starting orders. Across its stable rounds, median save time rose 3.0% and undo time fell 8.4%. Keep watching both operations. The local timing controls were too noisy for qualification.

Require stable rounds with opposite starting versions and a clean final round. Inspect [all attempts](../../../.github/ailuros-authoring-report.py) and keep [wait traces](../../../.github/ailuros-authoring-waits.py) and same-binary controls separate. Record I/O pressure. In a noisy round, count an increase toward confirmation when the metric itself is stable. Investigate recurring flags across runners. A retry cannot clear a confirmed regression or a failed hard limit.

## Physical trials

Track the [36 separate trial claims](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Trials.lingua) with their own evidence. A person confirms performance on an idle, recorded installation, including meter p95 below 100 ms. Use `drive --reference FILE --baseline PROGRAM --trials 5` and validate [painted comparisons](../../../.github/ailuros-foreground.py) with `--qualify` and `--cross-check`. Keep the physical bench, custom hardware and independent builder trials open until observed.
