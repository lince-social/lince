# Geist verification record

The [active plan](../../institute/trails/geist/Geist.lingua) specifies the fixtures, assertions and versioned examples. Each result below belongs to the revision shown. Inspect a newer run's own reports before applying its findings to a deployment.

## Completed checks

| Scope | Revision | Evidence | Result |
| --- | --- | --- | --- |
| Product compilation | `cb0f6660c` | [Actions build](https://github.com/lince-social/lince/actions/runs/49041077708) | Linked the Linux desktop and Facade, worker and selected test programs. Checked the headless configuration. The later standalone reference link failed. |
| Database compatibility | `93af70185` | [Local populated upgrade](../store/tests/geist_upgrade.py) | Applied all 52 prior migrations and 0053. Verified retained ancestry, consumer progress, event immutability, trigger delivery, rollback, integrity and foreign keys. |
| Example provider protocol | `93af70185` | [Local Unix socket exercise](../laboratory/tests/geist_provider.py) | Verified private socket permissions, framed predictions and decisions, continuation into epoch two, deterministic retries, and refusal of another task's checkpoint and an unknown request. |
| Previous integrated baseline | `8736ee4fb` | [Prebuilt programs](https://github.com/lince-social/lince/actions/runs/49046182194) | Locally repeated all 32 worker trials across 16 stages with matching traces. Of 1,050 comparisons, 980 passed, 66 missed their targets and four lacked a measurement. The separate Laboratory unit run failed chair and linkage checks. |
| Desktop and headless integration | `6d34eec9c` | [Joined build and rendered desktop](https://github.com/lince-social/lince/actions/runs/49109473501) | All 31 regular checks passed, including 539 Rust test cases. Discovery described 666 headless operations and identified 506 client operations. Local inspection with both clients attached reconciled all 1,172 source entries. A private worker resumed training after a process restart, rejected stale requests and completed three epochs. |
| Optimized studies | `6d34eec9c` | [Release integration and learning programs](https://github.com/lince-social/lince/actions/runs/49109473501) | All 26 local tests passed, with matching traces for 32 trial pairs. The chair passed all eight stronger pushes. Of 1,050 comparisons, 984 passed, 62 missed and four had no measurement. The learned swing policies reached 37 and zero of 48 starts respectively. Both recommended the energy controller, which reached all 48. The allocation meter counted no warm decision allocations across 30 batches. |
| Desktop, server and worker | `a27d8c2b7` | [Integration and software rendering](https://github.com/lince-social/lince/actions/runs/49112863754) | All 34 regular checks passed, including 545 Rust tests. Local rendering passed 7 interface cases, 5 Geist cases and 46 additional cases covering save and restart for all 23 study choices. The server completed 3 epochs across a restart and replayed both scheduled events. |
| Prediction and learning | `a27d8c2b7` | Optimized integration, learning and seed programs from the same run | All 27 tests passed. Of 1,100 measurements, 1,034 passed, 62 missed their targets and four lacked a measurement. Supervised policies reached 37, 48 and 48 of 48 starts for seeds 7, 17 and 27. PPO reached zero for each seed. The energy controller reached all 48. |
| Profile comparison | `a27d8c2b7` | Local matrices and mixed worker replay | Each build separately replayed all 32 pairs. All 1,100 measurements agreed across builds. The 38 unequal trace digests included reordered nested JSON keys and differently rounded deflections. Pairing the optimized harness with the desktop worker exposed mismatches in assembly and occupied site replay. |

## Repeat the checks

Use the [integration workflow](../../.github/workflows/geist.yml) and the [download instructions](../../institute/trails/geist/16-verification.lingua) with the exact revision. Run from that revision's sources. The runner verifies the binary hashes before any relocation. Extract a fresh copy for each relocated run. Each evidence directory must be empty and under `target/`.

The regular bundle includes the desktop executable with Facade, a separate server executable built without interface features, the bounded worker, native tests and reference programs. The full run exercises the desktop and server independently. The `worker` case submits a training block over a private socket, restarts the server, then verifies retry, isolation and completion. The `scheduler` case enables a finite schedule from a command, checks both ticks under `--serve`, reopens the Cell and replays both tickets. The software-rendered desktop run in Actions checks the pixels skipped by the null host.

For a separate optimized build, select `separate_measurements` when dispatching the integration workflow from `main`. Extract the matching `geist-release-REVISION` artifact in its own directory. Use the same runner with `--performance --only test-laboratory-geist_seeds` in CI. Save the reference PC for isolated `--performance --only test-laboratory-geist_allocations --only test-laboratory-geist_timing` runs. The manual workflow's measurement option also supports one combined bundle. Compare elapsed times only with the host, build profile, sample counts, deadlines and scheduler conditions recorded.

### Compare the actual executables

In Actions, use a full run's `matrix.json` as the reference. Run the optimized programs against the desktop executable as well as their own worker. The reference and the executable must come from the same revision. For a local machine that needs relocation, use a fresh extraction of the optimized bundle and pass `--relocate` once. Supply the path to a runnable desktop program.

```sh
python3 -IB crates/laboratory/tests/geist_product.py "$optimized_bundle" \
  --revision "$revision" --full --only test-laboratory-geist \
  --worker "$desktop_program" --compare-matrix "$full_report/matrix.json" \
  --output target/geist-cross-profile
```

The comparison checks inputs, authority, seed, trace digest, step counts, feasibility, replay and every measured field. The two programs may take different amounts of wall time. Preserve both matrices with any mismatches.

The full run also opens each study twice using separate desktop processes with a shared, isolated Cell for each pair. To repeat the study checks with painting enabled on a machine with a software renderer, run the following after the regular interface suite.

```sh
python3 -IB crates/laboratory/tests/geist_studies.py "$desktop_program" \
  --host headless --output target/geist-rendered-studies.json
```

## Reading the results

The standalone checks use isolated data. The provider result covers the shipped Python example. A successful training and deployment through a Cell requires the separate headless journey. Hardware timing requires the specified reference host and workload.

The [combined runner](../laboratory/tests/geist_product.py) records the exact revision, individual Rust case verdicts and log digests. The full run retains the worker matrix with the tested authority, input and trace digests, seed, elapsed time, expected values, tolerances and outcomes for each trial. Review the measured rows before closing a point. A passing protocol test may contain an infeasible design or a controller that missed its target.
