# Ailuros validation handoff · 24 December 2026

The [Final plan](../design/Final.md#ailuros) now carries the repair queue and the [checks to repeat every round](../design/Final.md#ailuros-every-round). [Delivery.lingua](Delivery.lingua) defines the marks. The table records the last complete reconciliation. Recheck all 365 on each candidate revision.

| Plan items | Validated `[x]` | Coded, awaiting validation `[/]` | Uncoded `[ ]` |
| ---: | ---: | ---: | ---: |
| 365 | 360 | 5 | 0 |

## Evidence for these marks · 23 December

[Ailuros 51460955760](https://github.com/lince-social/lince/actions/runs/51460955760) and [Release Build 51460957192](https://github.com/lince-social/lince/actions/runs/51460957192) used `10e1923e05a595d9c3874ec77d6211d9a2eb1afd`. Release passed. Ailuros passed 35 of 36 jobs. Warm authoring failed. A separate local warm Workspace run also failed.

- Reconciled all 365 items against 55 Rust logs and the case reports. The 1,119 Rust claims cover 910 distinct tests and the 290 case claims cover 131 distinct cases. No validated item had missing or failed mapped evidence. The 36 human trials in [Trials](Trials.lingua) remain separate.
- The release application and CAD worker matched both [installed environments](https://github.com/lince-social/lince/actions/runs/51460955760/job/159025946024) byte for byte. Both passed the 81 default cases, 118 Ailuros cases, four installed CAD cases, three Edit cases and the component Store. The installation with external tools also passed six provider cases, including the 246-step revocation and recovery scenario. The local NixOS package passed 454 provider steps with Icarus 13.0, ngspice 45 and KiCad 10.0.3.
- All 51 Intel Vulkan cases passed in three independent batches, including the matching save and reopen steps. They covered 6,144 steps and all 46 cases that skipped visual checks on the null host. All 63 PNG captures decoded. Peer connectivity was unavailable during the offline run.
- Both shared regressions from [51443103796](https://github.com/lince-social/lince/actions/runs/51443103796) passed their rechecks. [Owners](https://github.com/lince-social/lince/actions/runs/51460955760/job/159025946266) preserved the reading position for newly measured rows and for growing replies. The strengthened Store check found all 137 entries locally and in both installations, including Composition. Retain that check because the original blank starter was intermittent.
- Evidence is under `target/ailuros-runs/51460955760/`. See `review/validation.json`, `review/frames.json`, `review/authoring.json`, `review/pictures.json`, `sources.tsv`, `map/drive.log`, `painted-{0,1,2}/`, `packaged/`, `packaged-store/` and the original reports in `ci/`.

## Performance evidence · 23 December

These local runs used the downloaded binaries before the scheduling and meter fixes. Other builds were active and no recorded reference installation was specified. System I/O pressure was high. The [later measurements](#dec24) explain why that alone cannot establish disk contention. Each run here is an unpaired diagnostic.

| Check | Counters off | Counters on |
| --- | ---: | ---: |
| Meter, 100 correct alternating readings, p95 | 34.77 ms | 33.74 ms |
| Warm on-time callbacks | 1,013/1,015 | **968/978** |
| Mixed on-time callbacks, 256 observed lamps | 1,062/1,066 | 1,093/1,095 |
| Mixed to warm elapsed ratio | 1.036 | 1.224 |

Warm with counters reached 98.978%, one callback short of 99%. Seven of ten misses were already late at submission. Three of those were attributed to the GPU. The worst interval from recording to submission took 785 ms. Warm and mixed median Stage CPU times were 0.298 and 0.344 ms. Press p95 was 23.66 and 30.43 ms. Neither had a continuous wake source at rest.

On the earlier `51bbcbb34` binary, two warm runs using timeline notification missed 12/1,014 and 13/991 callbacks. Two using sync files missed 3/1,034 and 3/1,007. The runs used a scheduler sampler and had differing host load. Keep the default unchanged. A fence timestamp includes the delay until Stage observed completion.

[Cold authoring](https://github.com/lince-social/lince/actions/runs/51460955760/job/159061569502) passed in both modes against [50669002981](https://github.com/lince-social/lince/actions/runs/50669002981). [Warm authoring](https://github.com/lince-social/lince/actions/runs/51460955760/job/159061569518) passed with counters and failed without them. Across 110 runs including retries, the first two warm attempts without counters showed 11.8% and 17.5% longer median elapsed time for `assembly-1/move`. The CPU changes were −5.2% and +1.2%. The last attempt improved by 17.4%, which cannot erase the earlier failures. The diagnostic replay spent 0.905 ms of a 2.012 ms move in four successful storage syncs with zero measured runnable delay. This does not establish the cause. Preserve the durability guarantees and compare the next run with the raw samples and `waits-warm-summary.json`. Retain the earlier [noisy comparisons](https://github.com/lince-social/lince/actions/runs/51374875745) and [passing comparisons](https://github.com/lince-social/lince/actions/runs/51443103796).

<a id="dec24"></a>

## Partial evidence · 24 December

**Production comparison.** [Release 51495948948](https://github.com/lince-social/lince/actions/runs/51495948948) at `e36a4d1cc` was compared with `10e1923e0` on the Vostro 15 3510. All 4,000 readings across 40 fresh profiles matched. Per-run p95 ranged from 32.24 to 35.10 ms. The worst single reading was 47.80 ms. Three attempts exceeded the noise limit for CPU time or peak resident memory. The fourth passed. The separate counters-off case, 100 explicit paint and solve checks and four rejected edits interleaved with eight valid ones passed. These packages lack the test clock and Stage audit features required for the [designated comparisons](../design/Final.md#ailuros-measurements).

**Workspace and measurement checks.** Single counters-off GPU runs met 959/963 warm and 1,005/1,008 mixed callbacks on time. The 256 lamps emitted 13,056 changes. Mixed/warm elapsed was 1.063. Modified copies and fixtures exposed gaps in the foreground checker. The [Final plan](../design/Final.md#ailuros-measurements) lists the negative cases to retain. Local results are in `target/ailuros-runs/51495948948/review/`, including `diagnostics.html`, `pairs.json`, `foreground-negative.json` and `pressure-scan.json`.

**Host conditions.** The drive group recorded zero I/O stalls inside the sampled portions of 11 meter intervals. With the runner stopped, system I/O pressure still read 65.36% while the NVMe was busy 1.57% of the time. The CPU briefly reached 100 °C and accumulated 339 ms of throttling in 36 seconds. Starting resident memory varied from 304 to 361 MiB across the meter trials. These observations do not identify the cause of the warm assembly slowdown.

**Shared regressions.** The [older run](https://github.com/lince-social/lince/actions/runs/51590872356) on `52842d441` failed on the Boards composer and two picker tests. On `389411820`, [all 12 picker tests](https://github.com/lince-social/lince/actions/runs/51599900876/job/159485919926), [118 null-host cases](https://github.com/lince-social/lince/actions/runs/51599900876/job/159485919891) and the [102-solve overload check](https://github.com/lince-social/lince/actions/runs/51599900876/job/159485919940) passed. [Ailuros 51599900876](https://github.com/lince-social/lince/actions/runs/51599900876) and [Release 51599885160](https://github.com/lince-social/lince/actions/runs/51599885160) share that revision. No marks changed on this partial evidence.

**Review of `389411820`.** Verified the digests of 30 log archives, including the two installed configurations. The [OCCT job](https://github.com/lince-social/lince/actions/runs/51599900876/job/159485919498) reached its two-hour limit during the 457 MB Ubuntu dependency download. The six-worker comparison was skipped. The download now has a timed fallback to the main Ubuntu archive before package installation. The worker job needs only the runtime library.

All four independent authoring reports against [50669002981](https://github.com/lince-social/lince/actions/runs/50669002981) reached `compared` with no outstanding or repeated alerts. The [warm release](https://github.com/lince-social/lince/actions/runs/51599900876/job/159527576132) ratios for assembly-1/move elapsed time were 0.467, 0.960 and 0.832 across the three attempts. The earlier increase did not recur. The reports still mark the reference comparison open.

**Rendered review of `389411820`.** The verified [release](https://github.com/lince-social/lince/actions/runs/51599885160) completed all 118 Ailuros cases in 13,464 steps using disposable profiles. With 54 Rust logs, 355 items had their automated evidence, five solid-modeling items still lacked eight CAD results, and five needed reference measurements. See `target/ailuros-runs/51599900876/review/items-rendered.jsonl`. The loaded-knob comparison still needs its dedicated trial.

**Current round at `2527ad4f1`.** [Tests 51622399006](https://github.com/lince-social/lince/actions/runs/51622399006) and [release 51622392037](https://github.com/lince-social/lince/actions/runs/51622392037) share the revision. Compare authoring with [50669002981](https://github.com/lince-social/lince/actions/runs/50669002981). The [OCCT build](https://github.com/lince-social/lince/actions/runs/51622399006/job/159561311262) succeeded. All eight tests in the [six-worker comparison](https://github.com/lince-social/lince/actions/runs/51622399006/job/159567127372) passed, including the closed-form bracket, STEP export and rechecked 3MF.

The first 21 digest-verified log archives account for 657 of 1,119 Rust claims, with no ambiguous test names. The partial review covers all 365 keys on 37 pages in `target/ailuros-runs/51622399006/review/items-progress.jsonl`. Reconcile the remaining logs, rendered cases, both installations and the timing reports on this revision before changing marks. Retain the 36 separate trials.

**Changes under test.** The foreground checker rejects missing machine details, reused warm and mixed profiles, inconsistent build modes, impossible presentation order, GPU durations and lamp deadlines. Eight archived diagnostic pairs and two real machine descriptions passed the positive checks. The meter reads the circuit's own clock at both interval boundaries in both modes, reports the difference in the trial and measures throughput in presented readings per wall second. The 102-solve burst and the other 56 local Rust checks passed. The build with the test clock and heap audit passed 60 checks. Each build left the same ignored fixture separate. Keep the five reference marks open until the designated comparisons and all other required evidence are available.
