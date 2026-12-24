# Ailuros validation handoff · 23 December 2026

[Delivery.lingua](Delivery.lingua) defines the marks. The five open items still need a controlled comparison. Reconcile the next completed main run before changing any marks.

| Plan items | Validated `[x]` | Coded, awaiting validation `[/]` | Uncoded `[ ]` |
| ---: | ---: | ---: | ---: |
| 365 | 360 | 5 | 0 |

## Evidence for these marks

[Ailuros 51460955760](https://github.com/lince-social/lince/actions/runs/51460955760) and [Release Build 51460957192](https://github.com/lince-social/lince/actions/runs/51460957192) used `10e1923e05a595d9c3874ec77d6211d9a2eb1afd`. Release passed. Ailuros passed 35 of 36 jobs. Warm authoring failed. A separate local warm Workspace run also failed.

- Reconciled all 365 items against 55 Rust logs and the case reports. The 1,119 Rust claims cover 910 distinct tests and the 290 case claims cover 131 distinct cases. No validated item had missing or failed mapped evidence. The 36 human trials in [Trials](Trials.lingua) remain separate.
- The release application and CAD worker matched both [installed environments](https://github.com/lince-social/lince/actions/runs/51460955760/job/159025946024) byte for byte. Both passed the 81 default cases, 118 Ailuros cases, four installed CAD cases, three Edit cases and the component Store. The installation with external tools also passed six provider cases, including the 246-step revocation and recovery scenario. The local NixOS package passed 454 provider steps with Icarus 13.0, ngspice 45 and KiCad 10.0.3.
- All 51 Intel Vulkan cases passed in three independent batches, including the matching save and reopen steps. They covered 6,144 steps and all 46 cases that skipped visual checks on the null host. All 63 PNG captures decoded. Peer connectivity was unavailable during the offline run.
- Both shared regressions from [51443103796](https://github.com/lince-social/lince/actions/runs/51443103796) passed their rechecks. [Owners](https://github.com/lince-social/lince/actions/runs/51460955760/job/159025946266) preserved the reading position for newly measured rows and for growing replies. The strengthened Store check found all 137 entries locally and in both installations, including Composition. Retain that check because the original blank starter was intermittent.
- Evidence is under `target/ailuros-runs/51460955760/`. See `review/validation.json`, `review/frames.json`, `review/authoring.json`, `review/pictures.json`, `sources.tsv`, `map/drive.log`, `painted-{0,1,2}/`, `packaged/`, `packaged-store/` and the original reports in `ci/`.

## Performance still open

These local runs used the downloaded binaries **before** the fixes in this batch. Other builds were active, disk pressure was high and no recorded reference installation was specified. Each is an unpaired diagnostic.

| Check | Counters off | Counters on |
| --- | ---: | ---: |
| Meter, 100 correct alternating readings, p95 | 34.77 ms | 33.74 ms |
| Warm on-time callbacks | 1,013/1,015 | **968/978** |
| Mixed on-time callbacks, 256 observed lamps | 1,062/1,066 | 1,093/1,095 |
| Mixed to warm elapsed ratio | 1.036 | 1.224 |

Warm with counters reached 98.978%, one callback short of 99%. Seven of ten misses were already late at submission. Three of those were attributed to the GPU. The worst interval from recording to submission took 785 ms. Warm and mixed median Stage CPU times were 0.298 and 0.344 ms. Press p95 was 23.66 and 30.43 ms. Neither had a continuous wake source at rest.

On the earlier `51bbcbb34` binary, two warm runs using timeline notification missed 12/1,014 and 13/991 callbacks. Two using sync files missed 3/1,034 and 3/1,007. The runs used a scheduler sampler and had differing host load. Keep the default unchanged. A fence timestamp includes the delay until Stage observed completion.

[Cold authoring](https://github.com/lince-social/lince/actions/runs/51460955760/job/159061569502) passed in both modes against [50669002981](https://github.com/lince-social/lince/actions/runs/50669002981). [Warm authoring](https://github.com/lince-social/lince/actions/runs/51460955760/job/159061569518) passed with counters and failed without them. Across 110 runs including retries, the first two warm attempts without counters showed 11.8% and 17.5% longer median elapsed time for `assembly-1/move`. The CPU changes were −5.2% and +1.2%. The last attempt improved by 17.4%, which cannot erase the earlier failures. The diagnostic replay spent 0.905 ms of a 2.012 ms move in four successful storage syncs with zero measured runnable delay. This does not establish the cause. Preserve the durability guarantees and compare the next run with the raw samples and `waits-warm-summary.json`. Retain the earlier [noisy comparisons](https://github.com/lince-social/lince/actions/runs/51374875745) and [passing comparisons](https://github.com/lince-social/lince/actions/runs/51443103796).

## What to pick up next

1. Reconcile all 365 items on one revision again. Recheck the two installation identities, provider recovery, the Store, measured lists and the painted cases. Repeat cold and warm authoring in both modes. Keep every failed attempt and apply the 10% review rule to individual operations.
2. For [Workbench 44](Workbench.lingua#L44) and [Performance 6–9](Performance.lingua#L6), freeze the reference installation, binaries, features, providers, inputs and CPU settings before comparing. Use an idle host without competing builds or tests, independent profiles and five alternating pairs per workload with counters on and off. Retain raw samples, retries, failures, medians and worst runs.
3. Compare the meter and 256-lamp room against [50683223908](https://github.com/lince-social/lince/actions/runs/50683223908). Require 100 matching displayed readings per meter run and p95 below 100 ms. Verify ages against the simulation clock and one group solve per knob change independently of integration steps. Check the 100-change overload burst with the timed supply press and release, 102 accepted solves in all. Keep the hardware trial separate.
4. Compare warm and mixed Workspace against [50732147311](https://github.com/lince-social/lince/actions/runs/50732147311). Run 25 rounds per visit with 256 observed lamps in mixed. Require 99% on time or better in every run, median Stage CPU at most 1 ms, press p95 at most 33 ms, zero continuous wake sources at rest and mixed/warm elapsed ratio at most 1.25. Inspect scheduled versus actual latch, predicted versus drawn class, submission and observed completion on every miss. Verify that a ready full repaint can start earlier after a miss without shifting its target or cutting short a pending button reply.
