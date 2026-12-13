# Geist verification record

The [active plan](../../institute/trails/Geist.lingua) specifies the fixtures, assertions and versioned examples. Each result below belongs to the revision shown. Inspect a newer run's own reports before applying its findings to a deployment.

## Completed checks

| Scope | Revision | Evidence | Result |
| --- | --- | --- | --- |
| Product compilation | `cb0f6660c` | [Actions build](https://github.com/lince-social/lince/actions/runs/49041077708) | Linked the Linux desktop and Facade, worker and selected test programs. Checked the headless configuration. The later standalone reference link failed. |
| Database compatibility | `93af70185` | [Local populated upgrade](../store/tests/geist_upgrade.py) | Applied all 52 prior migrations and 0053. Verified retained ancestry, consumer progress, event immutability, trigger delivery, rollback, integrity and foreign keys. |
| Example provider protocol | `93af70185` | [Local Unix socket exercise](../laboratory/tests/geist_provider.py) | Verified private socket permissions, framed predictions and decisions, continuation into epoch two, deterministic retries, and refusal of another task's checkpoint and an unknown request. |
| Previous integrated baseline | `8736ee4fb` | [Prebuilt programs](https://github.com/lince-social/lince/actions/runs/49046182194) | Locally repeated all 32 worker trials across 16 stages with matching traces. Of 1,050 comparisons, 980 passed, 66 missed their targets and four lacked a measurement. The separate Laboratory unit run failed chair and linkage checks. |
| Desktop and headless integration | `6d34eec9c` | [Joined build and rendered desktop](https://github.com/lince-social/lince/actions/runs/49109473501) | All 31 regular checks passed, including 539 Rust test cases. Discovery described 666 headless operations and identified 506 client operations. Local inspection with both clients attached reconciled all 1,172 source entries. A private worker resumed training after a process restart, rejected stale requests and completed three epochs. |
| Optimized studies | `6d34eec9c` | [Release integration and learning programs](https://github.com/lince-social/lince/actions/runs/49109473501) | All 26 local tests passed, with matching traces for 32 trial pairs. The chair passed all eight stronger pushes. Of 1,050 comparisons, 984 passed, 62 missed and four had no measurement. The learned swing policies reached 37 and zero of 48 starts respectively. Both recommended the energy controller, which reached all 48. The allocation meter counted no warm decision allocations across 30 batches. |

## Repeat the checks

Use the [integration workflow](../../.github/workflows/geist.yml) and the [download instructions](../../institute/trails/geist/16-verification.lingua) with the exact revision. Run from that revision's sources. The runner verifies the binary hashes before any relocation. Extract a fresh copy for each relocated run. Each evidence directory must be empty and under `target/`.

The regular bundle includes the desktop executable with Facade, a separate server executable built without interface features, the bounded worker, native tests and reference programs. The full run exercises the desktop and server independently. The `worker` case submits a training block over a private socket, restarts the server, then verifies retry, isolation and completion. The `scheduler` case enables a finite schedule from a command, checks both ticks under `--serve`, reopens the Cell and replays both tickets. The software-rendered desktop run in Actions checks the pixels skipped by the null host.

For independent release measurements, include `[measure]` in an integration push. Extract the matching `geist-release-REVISION` artifact in its own directory. Use the same runner with `--performance --only test-laboratory-geist_allocations --only test-laboratory-geist_timing --only test-laboratory-geist_seeds` on that bundle. The manual workflow's measurement option also supports one combined bundle. Compare elapsed times only with the host, build profile, sample counts, deadlines and scheduler conditions recorded.

## Reading the results

The standalone checks use isolated data. The provider result covers the shipped Python example. A successful training and deployment through a Cell requires the separate headless journey. Hardware timing requires the specified reference host and workload.

The [combined runner](../laboratory/tests/geist_product.py) records the exact revision, individual Rust case verdicts and log digests. The full run retains the worker matrix with the tested authority, input and trace digests, seed, elapsed time, expected values, tolerances and outcomes for each trial. Review the measured rows before closing a point. A passing protocol test may contain an infeasible design or a controller that missed its target.
