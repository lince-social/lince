# Lingua workspace acceptance

A green test on an earlier revision establishes regression coverage. Sign off each gate on the integrated commit after addressing any failures. Check both test results and the source inventory. A successful workflow can still report an advisory lint failure.

| Gate | Main checks and fixtures | Evidence and remaining checks |
|---|---|---|
| A. Common Actions | [Five routes](crates/interface/src/geist/coverage_tests/appearance_tests/acceptance/routes.rs) drives a mounted square through manual editing, Geist, Fiote, Karma and a Lingua edit. It checks refusals, displayed color, attribution, persistence, undo, reopen and query counts. [Native input](crates/interface/src/window/native.rs) covers coalescing, capacity and the journal. | Native receipts, typing, pressure, pin, transfer, stack undo and all five desktop routes passed locally. Subscription timing pending. |
| B. Authority | [Canvas](crates/engine/tests/canvas.rs) checks host admission, scoped origins, registered local editors and replay after revocation or host replacement. [Slots](crates/cell/src/geist/canvas_slots.rs) covers nested substitutions and owner-only edits. [Desktop acceptance](crates/interface/src/geist/coverage_tests/appearance_tests/acceptance.rs) checks operator-only controls, protected approvals and Fiote escalation. | Standalone undo, origin revocation, protected controls, grant scope and the Geist inventory passed. Integrated repeat pending. |
| C. Composition | [Native editing](crates/interface/src/canvas_host/desk/tests.rs), [batch guards](crates/nucleus/tests/canvas_authoring.rs), [copy](crates/nucleus/tests/workspace_declaration.rs) and [Castle restoration](crates/interface/src/store.rs) cover scoped parts, equivalent labels, cycles, links, copy, guarded undo and reopening. | Native parts, guarded edits and restored Castles passed locally. Recheck the attached desktop suite and grouped lights. |
| D. Record effects | [Preview and replay](crates/engine/tests/area_transition.rs) checks overlapping recipes, exact quantity, stale state and access. [Pending effects](crates/interface/src/adapter/areas/pending/tests.rs) checks interruption before and after Record commit. [Host crash](crates/engine/tests/workspace_crash.rs) kills a process inside a reviewed transaction. | The integrated drag, preview, denial, revoked release, stale state, interrupted journal and silent undo passed locally. Repeat with supersession and removal. |
| E. Owner state | [Field contracts](crates/nucleus/src/canvas/declaration/fields/contract.rs), [desktop capture](crates/interface/src/canvas_host/checkpoint/capture.rs) and [factories](crates/interface/src/canvas_host/factories.rs) check geometry, native state, settings, theme choices, missing apps, launch commands and private omissions. | All twelve required owner cases passed on the expanded integration. Recheck on the combined revision. |
| F. Reconciliation | [Worker](crates/interface/src/canvas_host/checkpoint.rs) and [project](crates/nucleus/tests/workspace_parts.rs) check disjoint edits, conflict recovery, missing and malformed files, links, interrupted splits, renames and reassembly. [Source layout](crates/lingua/src/extension/layout.rs) checks order and spelling. | Local tests passed for rename, duplicate paths, links, split, combine, conflicts and hand edits. Repeat with the migration marker. |
| G. Lifetimes | [Temporary journal](crates/journal/src/temporary.rs) and [desktop history](crates/interface/src/canvas_host/history.rs) isolate temporary edits and undo. [Encrypted backup](crates/cell/src/owner_backup.rs) checks fresh destinations, private material, referenced parts and inert restore. | All seven journal and backup cases passed on the expanded integration. Repeat with the latest host. |
| H. Portable setup | [Setup](crates/interface/src/workspace/config/import/setup.rs) and [import tests](crates/interface/src/workspace/config/import/tests.rs) exercise named inputs, authorized results, atomic copies, changed source bytes, withdrawn grants, stable IDs, preserved overrides and deletion. | Setup, refresh and folder review passed locally. The 10,000-item project passed on the Cell and parser run. |
| I. Appearance | [Theme switching](crates/controls/tests/theme_switch.rs) and [paint](crates/interface/src/geist/coverage_tests/appearance_tests.rs) cover inheritance, consumer counts, profile decisions, pause, stale leases and release. [Karma](crates/cell/tests/geist_karma.rs) checks events and review. | Manual precedence, later corrections, semantic tokens, live authorization loss, reset and all five paths passed locally. |
| J. Collaboration | [Host](crates/engine/tests/workspace_sync.rs), [live transport](crates/transport/tests/workspace_live.rs) and [publication](crates/interface/src/adapter/sync/workspace/publication.rs) cover filtered guests, denied delegation, proposal review, revocation, reconnect, concurrent moves, retries and independent listings. | Host rebase and independent catalog tests passed. Verify the complete live network exercise with concurrent reviewed moves. |
| K. Performance | [Paired baseline](.github/scripts/workspace-timing.sh) checks p95 and p99 Stage intervals, next-frame feedback and p95 move receipts within 5% of main. [Desktop](.github/scripts/workspace-desktop.sh) measures accepted input, journal, active subscriptions, setup, file work and reopen. | Preliminary paired run passed. Native, theme, file and final baseline measurements pending. |
| L. Integration | Run affected packages and inspect warnings and skipped tests. Verify against current main with no unrelated changes. | Open until all applicable gates pass together. |

## Reproducing the acceptance check

Dispatch the manual Stage checks workflow on a single branch revision with all affected packages. Run both long test selections on that revision, first `nucleus lince-stage` and then `lince-interface nucleus`. Use the following package selection for the debug run.

```text
lince-interface lince-stage lince-dynamics lince-content lince-wire lince-cell lince-cell-services lince-controls lince-components lince-sync lince-utils lince-workspace lince-journal lince-scene nucleus transport engine lince store protein lince-sands lingua
```

Retrieve fresh main and check out the tested revision. With GitHub CLI access to the Actions logs, run the following command with the three workflow run IDs in that order.

```sh
python3 -B .github/scripts/workspace-acceptance.py "$tests" "$paired" "$desktop"
```

The [checker](.github/scripts/workspace-acceptance.py) requires successful runs from one commit, all six debug test jobs, 112 named regression tests, paired baseline data and measurements from each of the five routes before and after undo. A missing or skipped required test fails the check. Review remaining ignored targets and advisory Clippy separately.

## Measurements

The [initial paired run](https://github.com/lince-social/lince/actions/runs/52018860792) compared main `86188e673` to `551610570` in five alternating optimized rounds on one runner. Headless Stage reported one frame of feedback at p95 and unchanged simulated 240 Hz intervals. The clock is simulated. These numbers do not establish physical display or GPU performance. The receipt measurement below is the common Canvas state handler, excluding consent, journal and file I/O.

| Placements | Main move p95 | Branch move p95 |
|---:|---:|---:|
| 10 | 23.60 µs | 5.00 µs |
| 100 | 184.48 µs | 20.21 µs |
| 1,000 | 2.476 ms | 0.751 ms |
| 10,000 | 25.230 ms | 3.553 ms |

## Run log

- [Earlier integrated tests](https://github.com/lince-social/lince/actions/runs/52020162596) ran 4,353 passing and seven failing desktop and dependency tests. Engine shards ran 1,727 passing tests with one catalog newline failure. The failing cases are tracked above and in the subsequent runs.
- [Expanded integration](https://github.com/lince-social/lince/actions/runs/52022611738) includes the catalog round-trip fix. Both storage shards passed 578 tests and three engine shards passed 1,732. The desktop and dependencies had 4,533 passing and ten failing tests. The failures included orientation drift on reopen, paint lease revocation and concurrent Record proposals.
- [Geist inventory](https://github.com/lince-social/lince/actions/runs/52024162316) and [optimized desktop](https://github.com/lince-social/lince/actions/runs/52022911159) both stopped at a compile warning in the delegation check. The warning was fixed in `935d4ffd2`.
- [Cell and parser rerun](https://github.com/lince-social/lince/actions/runs/52025800641) passed 602 tests with two optimized cases reserved for long runs. Both Geist inventory checks passed.
- The Nix desktop run on `0511601e2` passed 93 tests, with one optimized case reserved. Dynamics passed 24 tests including the follow-up for interrupted reviews. Separate Nix runs passed the standalone undo authorization test and the repeated style and nested geometry test.
- [Desktop integration](https://github.com/lince-social/lince/actions/runs/52032884065) passed 6,916 tests after fixing the native Geist signature. The [earlier optimized probe](https://github.com/lince-social/lince/actions/runs/52027122068) found that 1,000 stacked native squares could exceed the Lingua syntax budget, even though simple notes passed. We reproduced the error, omitted default placement metadata and split dense layouts earlier without raising parser limits.
- [Dense project regression](https://github.com/lince-social/lince/actions/runs/52036162057) passed all 110 required cases and 6,917 tests across 533 targets. The [paired release comparison](https://github.com/lince-social/lince/actions/runs/52036164995) passed on the same revision.
