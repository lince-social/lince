# Ailuros validation handoff · 23 December 2026

[Delivery.lingua](Delivery.lingua) defines the marks. Review the next completed main run before changing them again.

| Plan items | Validated `[x]` | Coded, awaiting validation `[/]` | Uncoded `[ ]` |
| ---: | ---: | ---: | ---: |
| 365 | 347 | 18 | 0 |

## Evidence for these marks

[Ailuros 51210142810](https://github.com/lince-social/lince/actions/runs/51210142810) and [Release Build 51210133645](https://github.com/lince-social/lince/actions/runs/51210133645) used `19734208fc412ce55577f140f2483d1a698277d5`. Both installed environments and the downloaded release had matching program and CAD worker hashes. Ailuros passed 34 of 36 jobs. The two failures were the cold and warm authoring comparisons with counters off.

- Matched all 365 source lines to the verification report. The run's Rust logs covered 1,117 claims. The case reports covered 287 more. These counts include reused tests. The 36 human trial entries stay separate in [Trials](Trials.lingua). The mapped tests alone cannot settle the provider and performance issues below.
- Compared the 81-case default and 118-case Ailuros selections across both installations. Protein ran first. The eight requirement mappings agreed, and each of the five Ailuros requirements received credit for a full journey on a single host.
- The null host left 46 Ailuros cases without a visual observation. On the local Intel Vulkan GPU, the same run's optimized `scale-release` binary passed all 51 painted cases and 6,144 steps, including those 46. The packaged binary also passed the three Edit cases, Components and the four installed Ailuros cases. Reviewed 67 captures across the painted and packaged runs.
- Validated 38 previously open items with 167 automated claims. They cover recovery and replacement, assembly, power, circuits and measurements, firmware, simulated controls, handoff, acceptance records, selection and reporting. Reopened [Authoring 72](Authoring.lingua#L72) after reproducing a provider mismatch that the installed test missed.
- Local evidence is under `target/ailuros-runs/51210142810/`. Use `review/validation.json` for the per-item tests and decisions, `sources.tsv` and `same-run.log` for the Rust evidence, and `gpu/drive.json` for the painted report. Keep the failed comparisons alongside the passing reports.

## What to pick up next

| Open items | Count | Evidence still needed |
| --- | ---: | --- |
| [Authoring 72](Authoring.lingua#L72) | 1 | Repeat the installed provider selection and both self-tests with the fixed worker. Verify a relocated Icarus alongside a system copy, reject changed helpers and mismatched modules, and keep the shell confined on NixOS. |
| [22 Logic](22-logic.lingua#L6) 6–8, 71–72 | 5 | Repeat the 65,536 input pairs, lost carry, missing synthesis provider and registered iCE40 implementation. Check the selected tool and helper identities in the evidence. |
| [23 Silicon](23-silicon.lingua#L6) 6–8, 27–30 | 7 | The physical flow starts from the Icarus-verified adder. Repeat the registered handoff, OpenROAD and OpenSTA runs, constraint invalidation, kit removal, geometry, connectivity, parasitics and package margins. |
| [Workbench 44](Workbench.lingua#L44) | 1 | Verify the displayed reading after every input in paired meter runs. Keep the hardware reference trial separate. |
| [Performance](Performance.lingua#L6) 6–9 | 4 | Qualify the cold, warm and mixed comparisons below with identical settings and all failures retained. |

The fixed worker passed the confined relocation test locally with native NixOS Icarus 13.0 and with the pinned Debian Icarus 12.0 package in an isolated filesystem using the NixOS shell. The test checks elaboration, compilation, waveform transitions, denial of access to an unrelated neighboring file and refusal of missing, changed or redirected helpers. The verification map now adds this regression to Authoring 72. Require its passing result in `icarus-installation.log` and repeat the installed tests on the new Actions binaries.

## Performance evidence

The storage preflight reached ten quiet seconds after 48 seconds cold and 69 seconds warm. Both instrumented authoring comparisons passed. With instrumentation off, [cold](https://github.com/lince-social/lince/actions/runs/51210142810/job/158225084920) flagged moves in the one- and 100-occurrence assemblies across four series. [Warm](https://github.com/lince-social/lince/actions/runs/51210142810/job/158225085137) still requested a repeat after eight series, with repeated increases for opening the bench to a usable selection and undo. In the last two cold series the 100-occurrence move took 18.4% and 22.8% longer while thread CPU fell 45.1% and 43.7%. Warm I/O pressure rose from 0.22% at launch to 5.12% at the end. These observations do not establish the cause. Preserve the 10% limit. Measure journal sync and scheduler wait time separately during the same edits.

The packaged meter run presented all 100 changes at the correct alternating voltages. The 95th reading by latency took 33.94 ms and the slowest took 35.27 ms. With counters off against the meter baseline below, all 80 runs across eight series passed the 8,000 voltage checks and individual latency targets. The highest p95 was 34.92 ms on the candidate and 34.96 ms on the baseline. The overall comparison failed. In the final series baseline CPU time ranged from 2,673 to 2,997 ms, a spread of 11.7% of its median. Keep `meter-pairs-off/drive.json` and `review/paired-meter.json`. The instrumented comparison and an idle reference run remain open.

1. Use all Ailuros groups with [authoring baseline 50669002981](https://github.com/lince-social/lince/actions/runs/50669002981). Recheck both installed environments, all reference providers and the local painted suite against the matching binaries. Reconcile all 365 items with the new evidence.
2. On an idle host, compare meter and 256-lamp room against [50683223908](https://github.com/lince-social/lince/actions/runs/50683223908) with counters on and off. Keep five alternating pairs, identical CPU settings, raw readings and any noisy attempts. Check 100 readings per meter run and p95 below 100 ms.
3. Compare warm and mixed Workspace against [50732147311](https://github.com/lince-social/lince/actions/runs/50732147311) in both modes. Use five alternating pairs, 25 rounds per visit and 256 observed lamps in mixed. Require at least 99% of callbacks on time, median Stage CPU at most 1 ms, press p95 at most 33 ms, zero continuous wake sources at rest and mixed/warm elapsed ratio at most 1.25.
