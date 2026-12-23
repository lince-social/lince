# Ailuros validation handoff · 23 December 2026

[Delivery.lingua](Delivery.lingua) defines the marks. Review the next completed main run before changing them again.

| Plan items | Validated `[x]` | Coded, awaiting validation `[/]` | Uncoded `[ ]` |
| ---: | ---: | ---: | ---: |
| 365 | 357 | 8 | 0 |

## Evidence for these marks

[Ailuros 51374875745](https://github.com/lince-social/lince/actions/runs/51374875745) and [Release Build 51374875907](https://github.com/lince-social/lince/actions/runs/51374875907) used `a617a700e2aa16489b7e79df6c4b511305ec78e0`. The packaged program and CAD worker matched both installed environments. Ailuros passed 34 of 36 jobs. Both authoring jobs failed.

- Matched all 365 items to 1,118 Rust claims and 287 case claims from that revision, including reused tests. The 36 human trials in [Trials](Trials.lingua) remain separate. Passing mapped tests cannot override a failed integration or performance check.
- The default and Ailuros selections ran 81 and 118 cases respectively with and without external providers. The optimized Intel Vulkan run passed 51 painted cases and 6,144 steps, including all 46 visual gaps from the null host. Reviewed 63 captures. The offline test session reported unavailable peer connections.
- Validated ten more items with 46 Rust and eight case claims. [Logic 6, 8 and 72](22-logic.lingua#L6) cover the IDE and comparison workflow, missing synthesis and the offline implementation decision. All 65,536 correct pairs matched, and truncating carry caused 32,640 differences. The iCE40 build repeated byte for byte. No device was programmed or adopted.
- [Silicon 6–8 and 27–30](23-silicon.lingua#L6) cover the registered adder, process permissions, the path from a signal to cell geometry, connectivity, parasitics, timing and package checks. The registered comparison matched after one edge. OpenROAD and OpenSTA ran with the test library. The tests also changed a constraint, removed the kit and withheld restricted derivatives. These results qualify the study software only.
- Local reports live under `target/ailuros-runs/51374875745/`. See `review/validation.json` for the decisions on the tested map, `sources.tsv` and `same-run.log` for Rust evidence, `gpu/drive.json` for painted results and `ci/` for original reports. The next run must include the new version checks.

## What to pick up next

| Open items | Count | Evidence still needed |
| --- | ---: | --- |
| [Authoring 72](Authoring.lingua#L72) | 1 | Require the installed Tools cases to reject another reviewed release with the right digest, keep dispatch blocked and recover after correction. Check the reported versions against the actual executables. |
| [Logic 7](22-logic.lingua#L7) and [71](22-logic.lingua#L71) | 2 | Repeat relocation, mismatched compiler and runtime, selected helpers, the 65,536 vectors, registered handoff and offline FPGA build. Verify that a false version cannot produce a current report or trace. |
| [Workbench 44](Workbench.lingua#L44) | 1 | Compare the visible reading after every accepted input against the paired meter baseline in both modes. Keep the hardware trial separate. |
| [Performance 6–9](Performance.lingua#L6) | 4 | Complete the paired comparisons below under the specified conditions. Resolve the warm callback failures and the noisy authoring results. |

The packaged NixOS Icarus 13.0 workflow passed all 206 steps and the worker rejected changes to `vvp.conf` and `system.vpi` while preserving the earlier waveform. The old build also accepted the very same binaries as 12.0, accepted a wrong runtime version alone, and accepted ngspice 45 as 45.2. The KiCad test binary accepted 10.0.3 as 10.0.1. See `physical-13/`, `helper-mutation/`, `bad-reference/`, `version-mismatch/`, `mismatch-runtime/`, `mismatch-ng/` and `mismatch-ki/`. The negative cases exposed failures even though the driver exited successfully.

The new worker passed local checks of the actual releases and rejection of other reviewed releases on NixOS and with the pinned Debian Icarus 12.0 and ngspice 45.2 packages. Verify the complete installed app again on Actions before changing the three provider marks.

## Performance evidence

[Cold](https://github.com/lince-social/lince/actions/runs/51374875745/job/158774291603) passed with counters on. Counters off exhausted eight series with elapsed time and throughput noise. [Warm](https://github.com/lince-social/lince/actions/runs/51374875745/job/158774291393) exhausted eight series in each mode. Time to a usable selection on the bench repeatedly exceeded the 10% limit in both modes. Assembly moves also regressed with counters off, and undo and card selection regressed with counters on. All 250 individual runs completed their correctness checks. Warm I/O pressure rose from 0.44% to 5.83% with counters off and from 0.39% to 6.16% with them on. In one series moving a component in the 100-occurrence assembly took 587.8% longer despite 43% less thread CPU. See `review/authoring.json`. Keep the 10% limit.

The local warm trace counted 713 journal-related syncs per pass, including 451 chunk data syncs. It cannot establish the cause of the Actions failures. After both comparisons, inspect each failed mode's separate `waits-*-summary.json` for individual sync counts, durations, errors and runnable delay. Scheduler delay can overlap sync time. A traced replay gives no comparison credit and never replaces the failed series.

The packaged meter and instrumented runs each presented all 100 correct alternating readings. Their p95 latencies were 33.32 and 34.16 ms. Both mixed Workspace runs passed individually. Warm achieved 903/945 callbacks on time with counters off and 929/956 with them on, below 99%. Instrumented warm median Stage CPU was 0.289 ms and press p95 was 27.05 ms with no continuous redraw at rest. These were unpaired diagnostics under high disk pressure. Keep `review/meter.json` and all four `workspace-*/drive.json` reports.

1. Use all Ailuros groups with [authoring baseline 50669002981](https://github.com/lince-social/lince/actions/runs/50669002981). Recheck both installed environments, all reference providers and the local painted suite against the matching binaries. Reconcile all 365 items with the new evidence.
2. On an idle host, compare meter and 256-lamp room against [50683223908](https://github.com/lince-social/lince/actions/runs/50683223908) with counters on and off. Keep five alternating pairs, identical CPU settings, raw readings and any noisy attempts. Check 100 readings per meter run and p95 below 100 ms.
3. Compare warm and mixed Workspace against [50732147311](https://github.com/lince-social/lince/actions/runs/50732147311) in both modes. Use five alternating pairs, 25 rounds per visit and 256 observed lamps in mixed. Require at least 99% of callbacks on time, median Stage CPU at most 1 ms, press p95 at most 33 ms, zero continuous wake sources at rest and mixed/warm elapsed ratio at most 1.25.
