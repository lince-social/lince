# Ailuros

[Final](README.md) · [Software inventory](../../../crates/interface/verification/ailuros-inventory.json) · [Archived specification](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Ailuros.lingua) · [Verification map](../../../crates/interface/verification/ailuros.json) · [Delivery rules](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Delivery.lingua)

**364 of 365 software requirements are validated.** [Performance 9](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Performance.lingua#L9) remains open. Keep [reference measurements and physical trials](#physical-trials) separate.

<a id="ailuros-measurements"></a>

## Finish the authoring comparison

- [ ] Resolve the repeated cold increases and obtain both warm comparisons for `ailuros_authoring_cost`. Preserve one publication per accepted edit, one affected occurrence among 100, zero unrelated solves or mesh rebuilds, exact recovery and agreement with a full rebuild. Keep the ten original workflows and compare with counters off.

All 160 individual [cold trials](https://github.com/lince-social/lince/actions/runs/51722240070/job/159917819736) at `5759ce16d` completed the edits correctly. The paired verdict failed on the first project's open, change, undo and save in both builds and the second project's save in release. The [warm runner](https://github.com/lince-social/lince/actions/runs/51722240070/job/159917819770) failed the storage check before either executable ran.

1. Start with the [run after the journal fix](https://github.com/lince-social/lince/actions/runs/51797055222). Opening the two Divider fixtures now takes one chunk read each, down from 14 and 16. Reuse the downloaded executables and the [fixed baseline](https://github.com/lince-social/lince/actions/runs/50669002981). A blocked storage check gets one fresh runner before measurement.
2. Compare the [raw pairs](../../../.github/ailuros-authoring-report.py) with [separate wait traces](../../../.github/ailuros-authoring-waits.py). Check wall time, thread CPU, runnable delays and durable writes. Splitting one audit executable's existing samples into alternating groups reproduced all four flags. For repeated increases, [CI](../../../.github/ailuros-pairs.sh) now runs that executable on both sides after the real comparisons. Inspect `repeated_in_both` in `control-<temperature>-summary.json`. A shared flag indicates variation within one build. It cannot clear a regression.
3. Keep every failure and retry. Reproduce a confirmed increase above 10%, correct its cause or record the cost of a deliberately accepted change. Preserve hard correctness and responsiveness limits. A later fast result cannot erase a confirmed increase.

## Close the software round

Check each item against its own mapped tests on one revision. Use `verification.tally.items` for the run, including conflicts. Keep unresolved results on that item. Retain the [verification map](../../../crates/interface/verification/ailuros.json), stable keys and artifact hashes. A comparison can correctly reject a regression while the affected workload remains open.

For the final review, reconcile all 365 keys against [one main build](../../../.github/workflows/build.yml) and [the full suite](../../../.github/workflows/ailuros.yml), including installed packages, configured and absent providers, independent tools and GPU replays of skipped paint checks. Keep the fixed comparisons for [workspace](https://github.com/lince-social/lince/actions/runs/50732147311) and [meter and Blink](https://github.com/lince-social/lince/actions/runs/50683223908). Store the results in `target/ailuros-runs/<run-id>/review/`. Cite the proving run in the inventory commit and reopen missing or failed evidence.

## Physical trials

Track the [36 separate trial claims](https://github.com/lince-social/lince/blob/4b1939fe61479cc8112cbffc7b7e021f43f51e3e/institute/trails/reference/ailuros/Trials.lingua) with their own evidence. A person confirms performance on an idle, recorded installation, including meter p95 below 100 ms. Use `drive --reference FILE --baseline PROGRAM --trials 5` and validate [painted comparisons](../../../.github/ailuros-foreground.py) with `--qualify` and `--cross-check`. Keep the physical bench, custom hardware and independent builder trials open until observed.
