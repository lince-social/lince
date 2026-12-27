# Lingua workspace acceptance

The [integrated debug suite](https://github.com/lince-social/lince/actions/runs/52044751559) passed **112 of 112 required cases** on [`6efa891bc`](https://github.com/lince-social/lince/commit/6efa891bce6bcc08d9c1d1d36d347c81318cf135). Across 22 packages and 533 targets, 6,919 tests passed, 0 failed and 66 were ignored in debug. The six test jobs ran 4,607 desktop and dependency tests, 1,734 engine tests and 578 storage tests. The [paired run](https://github.com/lince-social/lince/actions/runs/52044755362) used [main `86188e673`](https://github.com/lince-social/lince/commit/86188e673694c317e2a0777a8789d928f3a75fd6) as the baseline.

The counts below refer to the [named checks](.github/scripts/workspace-acceptance.py). Additional tests in the same runs exercise adjacent functionality. The [workspace guide](crates/interface/workspaces.md) explains which settings, resources and grants stay local.

| Gate | Main checks and fixtures | Verified results |
|---|---|---|
| A. Common Actions | [The five-route exercise](crates/interface/src/geist/coverage_tests/appearance_tests/acceptance/routes.rs) drives a mounted square through manual editing, Geist, Fiote, Karma and a Lingua edit. It checks refusals, displayed color, attribution, persistence, undo, reopen and query counts. [Native input](crates/interface/src/window/native.rs) covers coalescing, capacity and the journal. | 9/9 passed. The [command journal](crates/transport/src/terminal/commands/journal.rs) also covers a command finishing between reads. |
| B. Authority | [Canvas](crates/engine/tests/canvas.rs) checks host admission, scoped origins, registered local editors and replay after revocation or host replacement. [Slot validation](crates/cell/src/geist/canvas_slots.rs) covers nested substitutions and owner-only edits. [Desktop acceptance](crates/interface/src/geist/coverage_tests/appearance_tests/acceptance.rs) checks operator-only controls, protected approvals and Fiote escalation. | 11/11 passed. Revocation cancels queued delivery and blocks cached replies. |
| C. Composition | [Native editing](crates/interface/src/canvas_host/desk/tests.rs), [batch guards](crates/nucleus/tests/canvas_authoring.rs), [copy](crates/nucleus/tests/workspace_declaration.rs) and [Castle restoration](crates/interface/src/store.rs) cover scoped parts, equivalent labels, cycles, links, copy, guarded undo and reopening. | 9/9 passed. Includes grouped lights, identity through undo and later manual corrections. |
| D. Record effects | [Area validation](crates/engine/tests/area_transition.rs) checks overlapping recipes, exact quantity, stale state and access. [Pending effect recovery](crates/interface/src/adapter/areas/pending/tests.rs) checks interruption before and after Record commit. [Host crash](crates/engine/tests/workspace_crash.rs) kills a process inside a reviewed transaction. | 12/12 passed. Includes denial, stale approval, superseded markers, removal, process death and retry. |
| E. Owner state | [Field contracts](crates/nucleus/src/canvas/declaration/fields/contract.rs), [desktop capture](crates/interface/src/canvas_host/checkpoint/capture.rs) and [factories](crates/interface/src/canvas_host/factories.rs) check geometry, native state, settings, theme choices, missing apps, launch commands and private omissions. | 12/12 passed. Includes inert application slots, private field exclusion and guarded stacking. |
| F. Reconciliation | [Worker](crates/interface/src/canvas_host/checkpoint.rs) and [project](crates/nucleus/tests/workspace_parts.rs) check disjoint edits, conflict recovery, missing and malformed files, links, interrupted splits, renames and reassembly. [Source layout](crates/lingua/src/extension/layout.rs) checks order and spelling. | 11/11 passed. Includes one-time settings recovery and byte-checked reuse of parts across edits. |
| G. Lifetimes | [Temporary journal](crates/journal/src/temporary.rs) and [desktop history](crates/interface/src/canvas_host/history.rs) isolate temporary edits and undo. [Encrypted backup](crates/cell/src/owner_backup.rs) checks fresh destinations, private material, referenced parts and inert restore. | 7/7 passed. Includes failed Keep, shutdown and a fresh restore with private authority omitted. |
| H. Portable setup | [Setup](crates/interface/src/workspace/config/import/setup.rs) and [import tests](crates/interface/src/workspace/config/import/tests.rs) exercise named inputs, authorized results, atomic copies, changed source bytes, withdrawn grants, stable IDs, preserved overrides and deletion. | 6/6 passed. A 10,000-item project round-tripped and refused partial activation. |
| I. Appearance | [Theme switching](crates/controls/tests/theme_switch.rs) and [paint](crates/interface/src/geist/coverage_tests/appearance_tests.rs) cover inheritance, consumer counts, profile decisions, pause, stale leases and release. [Karma](crates/cell/tests/geist_karma.rs) checks events and review. | 16/16 passed. Includes semantic assignments, manual priority, lease revocation and release. |
| J. Collaboration | [Host](crates/engine/tests/workspace_sync.rs), [live transport](crates/transport/tests/workspace_live.rs) and [publication](crates/interface/src/adapter/sync/workspace/publication.rs) cover filtered guests, denied delegation, proposal review, revocation, reconnect, concurrent moves, retries and independent listings. | 14/14 passed. Includes signed concurrent edits, slow readers and loss of access during reconnect. |
| K. Performance | [Paired baseline](.github/scripts/workspace-timing.sh) checks p95 and p99 Stage intervals, next-frame feedback and p95 move receipts within 5% of main. [Desktop](.github/scripts/workspace-desktop.sh) measures accepted input, journal, active subscriptions, setup, file work and reopen. | 5/5 debug cases and all release thresholds passed. The [desktop run](https://github.com/lince-social/lince/actions/runs/52044747985) recorded 120 edit and undo samples at four scales. |
| L. Integration | Run affected packages and inspect warnings and skipped tests. Verify against current main with no unrelated changes. | Passed. The checker matched all three runs to the same commit and verified the main baseline. The final change after testing updates this report only. |

## Checks outside the default run

The crash test launches its ignored helper in a child process. The release jobs run timing probes separately. Other ignored targets include live provider accounts, specialist hardware, large fixtures and prebuilt workers. They are outside the required cases.

The [advisory Clippy step](https://github.com/lince-social/lince/actions/runs/52044751559/job/160921828998) stopped on a pre-existing redundant `Ok` and `?` in [store](crates/store/src/sync_activity.rs#L115). A separate local Clippy scan with warnings enabled completed across the affected packages. No primary diagnostic spanned a changed line. The repository still has lint warnings.

## Reproducing the acceptance check

Dispatch the manual Stage checks workflow on a single branch revision with all affected packages. Run both long test selections on that revision, first `nucleus lince-stage` and then `lince-interface nucleus`. Use the following package selection for the debug run.

```text
lince-interface lince-stage lince-dynamics lince-content lince-wire lince-cell lince-cell-services lince-controls lince-components lince-sync lince-utils lince-workspace lince-journal lince-scene nucleus transport engine lince store protein lince-sands lingua
```

Before merging, fetch main and check out the tested revision. The checker compares the paired baseline against the local `origin/main` reference. With GitHub CLI access to the Actions logs, run the following command with the three workflow run IDs in that order.

```sh
python3 -B .github/scripts/workspace-acceptance.py "$tests" "$paired" "$desktop"
```

The [checker](.github/scripts/workspace-acceptance.py) requires successful runs from one commit, all six debug test jobs, 112 named regression tests, paired baseline data and measurements from each of the five routes before and after undo. A missing or skipped required test fails the check. Review remaining ignored targets and advisory Clippy separately.

## Measurements

### Canvas and Stage

The paired job alternated five optimized rounds on one runner. Each entry below is the median of five p95 measurements for a move through the shared Canvas state handler. It excludes client preparation, engine dispatch, the journal and the file worker. Stage responded on the next frame at p95 and p99 across all sizes. Both versions used the same simulated 240 Hz clock with 4.167 ms intervals. The headless test cannot measure physical display latency or GPU frame times.

| Placements | Main move p95 | Integrated move p95 | Reduction |
|---:|---:|---:|---:|
| 10 | 17.64 µs | 3.97 µs | 77.51% |
| 100 | 143.00 µs | 15.93 µs | 88.86% |
| 1,000 | 1.901 ms | 0.539 ms | 71.65% |
| 10,000 | 17.440 ms | 1.518 ms | 91.29% |

### Native input and storage

The [desktop job](https://github.com/lince-social/lince/actions/runs/52044747985) timed 120 accepted movements per size after 16 warmups. The interval starts at the native queue and ends when the work settles. The test then flushes the journal and verifies the saved position and unrelated placements. Journal growth includes all 136 movements. The style columns measure edits in the Canvas handler.

| Placements | Native p95 | Native p99 | Journal bytes | Theme p95 | Token p95 | Nested edit p95 |
|---:|---:|---:|---:|---:|---:|---:|
| 10 | 0.520 ms | 0.602 ms | 49,860 | 4.61 µs | 4.70 µs | 12.02 µs |
| 100 | 0.577 ms | 0.696 ms | 49,950 | 22.27 µs | 21.07 µs | 25.11 µs |
| 1,000 | 1.294 ms | 1.482 ms | 49,976 | 0.202 ms | 0.199 ms | 0.212 ms |
| 10,000 | 9.108 ms | 9.554 ms | 51,446 | 2.626 ms | 2.690 ms | 2.585 ms |

The [project probe](crates/nucleus/tests/workspace_parts.rs) uses editable notes. Cold times include formatting and validation for the first render, or parsing for a fresh read. Warm times are medians across 12 one-item changes, including validation of the assembled project. The test asserts reuse of every unchanged part. These are in-memory source operations. Source bytes count the manifest and altered parts, excluding the private baseline.

| Placements | Files | Cold render | Fresh read | Warm render | Warm read | Changed source bytes |
|---:|---|---:|---:|---:|---:|---:|
| 10 | Single | 3.01 ms | 1.26 ms | 2.06 ms | 1.00 ms | 2,896 |
| 10 | Split | 2.75 ms | 1.16 ms | 1.43 ms | 0.68 ms | 2,242 |
| 100 | Single | 23.43 ms | 9.52 ms | 20.35 ms | 10.13 ms | 24,188 |
| 100 | Split | 18.46 ms | 9.12 ms | 9.54 ms | 4.74 ms | 12,917 |
| 1,000 | Single | 284.16 ms | 126.93 ms | 249.72 ms | 125.44 ms | 240,094 |
| 1,000 | Split | 181.20 ms | 92.72 ms | 29.70 ms | 14.73 ms | 32,578 |
| 10,000 | Automatic split | 2,223.15 ms | 1,508.52 ms | 80.80 ms | 37.09 ms | 43,053 |

### Five routes with subscriptions

Each entry is the median time in milliseconds to confirm one background edit over three samples. Each sample also verified a refusal, displayed color, journal receipt, undo and recovery. The mounted target is a square. The other placements are in the scene. The Geist and Karma columns start at acceptance of a prepared proposal. Fiote starts after consent. Lingua includes a fresh worker pass with disk reads, reconciliation and the Action. Journal reopen measures local recovery. These operations have different starting points.

| Placements | Inspector | Geist | Fiote | Karma | Lingua | First checkpoint | Journal reopen |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 10 | 3.38 | 10.54 | 1.17 | 5.20 | 5.71 | 5.28 | 0.23 |
| 100 | 3.96 | 10.42 | 2.14 | 5.85 | 42.66 | 44.68 | 0.35 |
| 1,000 | 8.13 | 17.99 | 8.71 | 9.94 | 272.31 | 448.29 | 1.22 |
| 10,000 | 74.53 | 87.13 | 85.37 | 46.25 | 2,298.37 | 4,707.05 | 7.05 |

A large cold checkpoint can take several seconds. Keep file work on the worker. The 10,000-placement run recorded median preparation times of 92.41 ms for Geist, 6.63 ms for simulated Fiote consent and 28.14 ms for Karma. Peak memory for the full test processes was 136 MiB for the file probe, 208 MiB for native movement and 575 MiB for the five-route exercise. These include the test harness and fixtures.

## Run log

- [Earlier integrated tests](https://github.com/lince-social/lince/actions/runs/52020162596) ran 4,353 passing and seven failing desktop and dependency tests. Engine shards ran 1,727 passing tests with one catalog newline failure. Subsequent revisions addressed these cases.
- [Expanded integration](https://github.com/lince-social/lince/actions/runs/52022611738) includes the catalog round-trip fix. Both storage shards passed 578 tests and three engine shards passed 1,732. The desktop and dependencies had 4,533 passing and ten failing tests. The failures included orientation drift on reopen, paint lease revocation and concurrent Record proposals.
- [Geist inventory](https://github.com/lince-social/lince/actions/runs/52024162316) and [optimized desktop](https://github.com/lince-social/lince/actions/runs/52022911159) both stopped at a compile warning in the delegation check. The warning was fixed in `935d4ffd2`.
- [Cell and parser rerun](https://github.com/lince-social/lince/actions/runs/52025800641) passed 602 tests with two optimized cases reserved for long runs. Both Geist inventory checks passed.
- The Nix desktop run on `0511601e2` passed 93 tests, with one optimized case reserved. Dynamics passed 24 tests including the follow-up for interrupted reviews. Separate Nix runs passed the standalone undo authorization test and the repeated style and nested geometry test.
- [Desktop integration](https://github.com/lince-social/lince/actions/runs/52032884065) passed 6,916 tests after fixing the native Geist signature. The [earlier optimized probe](https://github.com/lince-social/lince/actions/runs/52027122068) found that 1,000 stacked native squares could exceed the Lingua syntax budget, even though simple notes passed. We reproduced the error, omitted default placement metadata and split dense layouts earlier without raising parser limits.
- [Dense project regression](https://github.com/lince-social/lince/actions/runs/52036162057) passed all 110 required cases and 6,917 tests across 533 targets. The [paired release comparison](https://github.com/lince-social/lince/actions/runs/52036164995) passed on the same revision.
- [The five-route probe](https://github.com/lince-social/lince/actions/runs/52036159005) passed after the split fix. Its cold reconciliation cost led to caching parts by exact source bytes and owner, with validation of the complete project on every read.
- [The Geist inventory failure](https://github.com/lince-social/lince/actions/runs/52040606466) was intermittent on the [same revision](https://github.com/lince-social/lince/actions/runs/52043844396). A journal read could report completion for a page opened just before the final event. The fix samples command activity before reading and tests the boundary directly. All 18 local terminal tests passed.
