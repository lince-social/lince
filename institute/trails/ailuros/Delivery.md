# Ailuros validation handoff · 23 December 2026

[Delivery.lingua](Delivery.lingua) defines the marks. Reconcile the next completed main run before changing them again.

| Plan items | Validated `[x]` | Coded, awaiting validation `[/]` | Uncoded `[ ]` |
| ---: | ---: | ---: | ---: |
| 365 | 360 | 5 | 0 |

## Evidence for these marks

[Ailuros 51443103796](https://github.com/lince-social/lince/actions/runs/51443103796) and [Release Build 51443102823](https://github.com/lince-social/lince/actions/runs/51443102823) used `51bbcbb349cc1b1aa52616a5b365b99239e0aa90`. The packaged app and CAD worker matched both installed environments byte for byte. Ailuros passed 34 of 36 jobs. The two shared failures below remain open.

- Matched all 365 items to 1,119 Rust claims and 290 case claims, covering 910 distinct Rust tests and 131 distinct cases. Kept the 36 human trials in [Trials](Trials.lingua) separate. The 55 test logs include the failed scrolling test. No item with a failed mapped check received credit.
- Both installations passed the 81 default cases, 118 Ailuros cases and four installed CAD cases. The installation with external tools passed six additional provider cases. The Intel Vulkan run passed 51 painted cases and 6,144 steps, covering all 46 cases with skipped visual checks on the null host. Reviewed 63 captures. Peer connectivity was unavailable in the offline session.
- Validated [Authoring 72](Authoring.lingua#L72), [Logic 7](22-logic.lingua#L7) and [Logic 71](22-logic.lingua#L71) with 16 Rust and four case claims. Tools rejected correct bytes labeled as another reviewed version, withheld dispatch and recovered after correction. Actions used Icarus 12.0, ngspice 45.2 and KiCad 10.0.3. The downloaded package repeated the checks on NixOS with Icarus 13.0, ngspice 45 and KiCad 10.0.3.
- The six local package scenarios passed 831 steps. They included a mismatched compiler and changed `vvp.conf` and `system.vpi` helpers. A revoked compiler reference blocked a new simulation while the earlier waveform remained readable at tick 511000. After verification and a fresh self-test the comparison completed again. All 65,536 pairs agreed, including the carry case. Actions also checked relocation, four-state output, the registered handoff and a repeatable offline iCE40 build. No device was programmed.
- Local evidence is under `target/ailuros-runs/51443103796/`. See `review/validation.json`, `sources.tsv`, `map/drive.log`, `same-run.log`, `gpu/drive.json`, `captures/`, `packaged/drive.json` and the original reports in `ci/`. The expanded 246-step recovery case also passed locally with the packaged app. Require it again in the next installed run.

## Shared failures to recheck

- [Owners](https://github.com/lince-social/lince/actions/runs/51443103796/job/158965381812) failed the measured list anchor test. The next row moved 55.6 px locally when its predecessor got its first measurement. The fix distinguishes estimates from a measured reply that grows below the reader. Both behaviors passed locally with the other 170 content checks. Require both in Actions.
- [Installed](https://github.com/lince-social/lince/actions/runs/51443103796/job/158965380706) failed `store_components_show` without providers. Item 199, Composition, had no controls. The same test passed with providers and both local programs showed all 137 entries. The cause is unresolved. The next run checks the actual starter document and its own text, and records placement, document or pending job failures. Inspect both reports even if the Ailuros suites pass. These two shared tests have no direct checkbox mapping.

## What to pick up next

| Open items | Count | Evidence still needed |
| --- | ---: | --- |
| [Workbench 44](Workbench.lingua#L44) | 1 | Compare each visible reading with its accepted input on the recorded reference installation. Keep the hardware trial separate. |
| [Performance 6–9](Performance.lingua#L6) | 4 | Run the paired workloads under the required conditions, including instrumented and uninstrumented builds. Resolve the warm callback misses. Preserve noisy attempts, failures and raw evidence. |

[Cold](https://github.com/lince-social/lince/actions/runs/51443103796/job/159012294961) and [warm](https://github.com/lince-social/lince/actions/runs/51443103796/job/159012295119) authoring passed in both modes against [50669002981](https://github.com/lince-social/lince/actions/runs/50669002981). All 150 trials reconciled, including retries. Median elapsed time fell by 10.5% cold and 8.5% warm with counters off, and by 12.6% cold and 9.5% warm with counters on. No repeated operation increase crossed 10%. All four reports left the reference installation open. Retain the earlier noisy [51374875745](https://github.com/lince-social/lince/actions/runs/51374875745) results. The stricter checker preserved the one passing and three unresolved comparisons across those 250 trials.

The local performance runs below were unpaired diagnostics under high disk pressure. They cannot validate the remaining items.

| Check | Counters off | Counters on |
| --- | ---: | ---: |
| Meter, 100 correct alternating readings, p95 | 33.60 ms | 33.83 ms |
| Warm on-time callbacks | 960/971 | 963/974 |
| Mixed on-time callbacks with 256 observed lamps | 1,029/1,039 | 1,037/1,044 |

Warm missed 99% in both modes. Instrumented warm median Stage CPU was 0.283 ms and press p95 was 24.29 ms. On all 11 misses the Stage observed GPU completion after the target, with less than 1 ms of measured GPU work per frame. Another warm run after the painted suite finished still missed 18 of 970 callbacks. Separate queue and fence notification delay from rendering cost before changing scheduling. See `review/workspace.json`, `workspace-warm-audit-solo/drive.json`, `review-meter/` and `review/authoring.json`.

1. Reconcile all 365 items again with the matching package, both installed reports and the painted suite. Check the stricter meter, frame and authoring evidence rules. If either authoring mode fails, inspect its `waits-*-summary.json` for sync counts, durations, errors and runnable delay. A traced replay gives no comparison credit.
2. On an idle reference host, compare meter and 256-lamp room against [50683223908](https://github.com/lince-social/lince/actions/runs/50683223908) in both modes. Keep five alternating pairs, independent profiles, identical CPU settings and all raw readings. Verify 100 readings per meter run and p95 below 100 ms.
3. Compare warm and mixed Workspace against [50732147311](https://github.com/lince-social/lince/actions/runs/50732147311) in both modes. Use five alternating pairs, 25 rounds per visit and 256 observed lamps in mixed. Require at least 99% of callbacks on time, median Stage CPU at most 1 ms, press p95 at most 33 ms, zero continuous wake sources at rest and mixed/warm elapsed ratio at most 1.25.
