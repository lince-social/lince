# Stage 182 — Measure a simulated tissue response

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-182` branch from origin/main.

## Selected method and reference, revision 1

An inert tissue-mimicking uniform elastomer bar under prescribed axial traction. Uses NSM-154/1 from stage 154. Reference TIS-182/1 computes equilibrium and creep from the constitutive potential; at equilibrium q=0 and E·e+B·e³=applied stress, so 51.25 Pa yields 0.05 strain in the reference uniform layer.

Admitted domain: synthetic material, zero subject data, one-dimensional constant traction, no identification of actual biological parameters. The independent reference is an analytic synthetic fixture. The worker reports numerical error from each requested run. Local performance and validation measurements are pending.

## Implementation handoff

Open **Synthetic tissue relaxation** and run `synthetic-phantom@1` with the default traction of 51.25 Pa, a 10 mm bar and 1 s hold. The 32-step and 64-step solutions should approach the independently integrated creep displacement, between the initial elastic response and the 0.5000000 mm relaxed limit. The time-refinement errors and the ±5% modulus sensitivity interval are displayed separately. Reopen to recover the fixture revision, public synthetic provenance, parameters and result. Only a uniform one-dimensional synthetic bar and constant axial traction are admitted. Layered geometries and subject-specific data remain outside this revision.

The confined native worker requests one core, 256 MiB, four processes and 30 seconds. Successful runs report elapsed time, sealed input bytes and peak memory when available. For recovery replay, cancel a run and reopen the last successful result. Submit overlapping placements past the two-job shared allowance to exercise quota refusal. Sources are under `crates/laboratory/src` and the Store placement is under `crates/interface/src/driver`. Build, desktop replay, resource measurements and numerical tolerances await reviewer validation.
