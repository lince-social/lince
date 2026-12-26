# Ailuros

[Final](README.md) · [Software inventory](../../../crates/interface/verification/ailuros-inventory.json) · [Archived specification](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Ailuros.lingua) · [Verification map](../../../crates/interface/verification/ailuros.json) · [Delivery rules](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Delivery.lingua)

**364 of 365 software requirements are validated.** [Performance 9](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Performance.lingua#L9) remains open. Keep [reference measurements and physical trials](#physical-trials) separate.

## Keep the four validated checks passing

Use the [reviewed revision `5759ce16d`](https://github.com/lince-social/lince/actions/runs/51722240070) as the evidence for these four software decisions. Its authoring comparison failed separately. On a new candidate, check the mapped Rust tests and the replays below. Record stale, skipped or conflicting evidence as missing and reopen the affected item if a regression is confirmed. Keep all four checks when the authoring work closes.

| Requirement | Evidence to preserve |
| --- | --- |
| Performance 6 · installation | Match both binary hashes, features, inputs, seed, machine, power mode, display, worker limits, providers and cache state. Require separate scratch profiles and a quiet machine for performance. Refuse incomplete or mismatched records. |
| Performance 7 · Workspace | Run the same 25 visits warm and with 256 observed Blink timers. Match the background events to the measured interval and verify 30,720 changes in the separate one-minute Blink run. Preserve 200 presses, 175 events and zero foreground jobs in the audit. At 60 Hz require ≥99% of callbacks on time, median Stage CPU ≤1 ms, feedback p95 ≤33 ms, zero continuous wakes at rest and mixed/warm elapsed ≤1.25. Check the painted run with counters off too. |
| Performance 8 · comparisons | Alternate which version runs first for five pairs. Retain every sample, median, worst result, failure and retry. Compute p95 per run at one-based rank `ceil(0.95 × n)`. Missing completions, timeouts and failed hard limits stay failed. Investigate increases above 10% in median time or peak live bytes and throughput losses above 10%. |
| Workbench 44 · meter | Alternate 25% and 75% on the loaded 10 kΩ knob for 100 accepted changes. Require every displayed result in order (20/19 V and 60/19 V) and p95 below 100 ms to the matching frame. Separate acknowledgement from display. Check rejection and overload, including backlog, sample age and zero lost electrical events. |

The reviewed GPU replays measured mixed/warm elapsed ratios of 1.038 with counters and 1.058 without. Meter p95 was 35.08 ms and 34.42 ms respectively. These observations leave the [physical trials](#physical-trials) open.

<a id="ailuros-measurements"></a>

## Finish the authoring comparison

- [ ] Resolve the warm Divider save and J1 repair measurements. Qualify `ailuros_authoring_cost` cold and warm on one revision in optimized release and heap audit against [the fixed baseline](https://github.com/lince-social/lince/actions/runs/50669002981). Keep all ten original workflows and their scales. Count events and jobs at their owner and aggregate at interval boundaries. Cross-check with instrumentation off.

Reopen both Divider revisions and their 1, 10 and 100 isolated occurrences. Select J1.2, change W1, undo, verify the receipt and reopen the saved project. Move J1 in the single and 100-occurrence assemblies, repair the cutout and verify delivery. Require one publication per accepted edit, one affected occurrence, agreement with a full rebuild and zero unrelated solves, mesh builds or device actions. Retain the CPU, elapsed, bytes, cache and peak measurements for each operation.

At [`ec5d9c72e`](https://github.com/lince-social/lince/actions/runs/51860099197), all 200 individual trials completed correctly. Both [cold comparisons](https://github.com/lince-social/lince/actions/runs/51860099197/job/160354628053) passed. Keep the earlier [J1 move increase](https://github.com/lince-social/lince/actions/runs/51797055222) and [noisy cold controls](https://github.com/lince-social/lince/actions/runs/51806419971) in the history. The J1 move stayed below the review threshold in all eight new cold rounds.

Both [warm comparisons](https://github.com/lince-social/lince/actions/runs/51860099197/job/160354628082) failed. Release flagged `bench-1/save_to_receipt` by 20.2% and 13.7% in two noisy rounds. Audit flagged `assembly-1/publish_repair` by 10.9% in one stable round and 16.4% in a noisy round. Thread CPU fell in all four. Both same-binary controls flagged different operations. Neither control clears the original result.

1. Replay the archived executables on a quiet disk. The driver always starts with the candidate. Test whether order matters by reversing the starting version for a second block of five alternating pairs. Record storage pressure during each round. Inspect [each attempt](../../../.github/ailuros-authoring-report.py) and its [separate wait traces](../../../.github/ailuros-authoring-waits.py). Preserve all syncs, readback and rebuild checks.
2. Check for the same increase above 10% in two stable rounds. The [driver](../../../crates/interface/src/driver/trials.rs) currently counts flags from noisy rounds toward confirmation. Keep those samples, the same-binary controls and the [original comparisons](../../../.github/ailuros-pairs.sh). Treat a noisy result as unresolved until remeasured.
3. Trace a confirmed cost to its cause and recover it or explicitly agree to the tradeoff before changing the baseline. A faster retry cannot clear a confirmed increase or a missed hard limit.

## Close the software round

Check each item against its own mapped tests on one revision. Use `verification.tally.items` for the run, including conflicts. Keep unresolved results on that item. Retain the [verification map](../../../crates/interface/verification/ailuros.json), stable keys and artifact hashes. A comparison can correctly reject a regression while the affected workload remains open.

For the final review, reconcile all 365 keys against [one main build](../../../.github/workflows/build.yml) and [the full suite](../../../.github/workflows/ailuros.yml), including installed packages, configured and absent providers, independent tools and GPU replays of skipped paint checks. Keep the fixed comparisons for [workspace](https://github.com/lince-social/lince/actions/runs/50732147311) and [meter and Blink](https://github.com/lince-social/lince/actions/runs/50683223908). Store the results in `target/ailuros-runs/<run-id>/review/`. Cite the proving run in the inventory commit and reopen missing or failed evidence.

## Physical trials

Track the [36 separate trial claims](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Trials.lingua) with their own evidence. A person confirms performance on an idle, recorded installation, including meter p95 below 100 ms. Use `drive --reference FILE --baseline PROGRAM --trials 5` and validate [painted comparisons](../../../.github/ailuros-foreground.py) with `--qualify` and `--cross-check`. Keep the physical bench, custom hardware and independent builder trials open until observed.
