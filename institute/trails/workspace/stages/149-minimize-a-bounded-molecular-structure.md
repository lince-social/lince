# Stage 149 — Minimize a bounded molecular structure

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-149` branch from origin/main.

## Selected method and acceptance bounds

FIRE minimization of two argon 12-6 Lennard–Jones sites. Reference separation is 2^(1/6) sigma, energy minus epsilon, force zero. Pin 10000 iterations, 1e-5 sigma distance and 1e-8 epsilon energy bounds. A licensed universal interatomic potential, required separately for crystal elastic tensors and thermal expansion, is absent. One local CPU core, 128 MiB, four tasks and 40 s wall time. Input limit 512 KiB. Report limit 192 KiB. [Reference](https://doi.org/10.1088/0953-8984/25/3/032101)

## Builder handoff

Open **Minimize a molecular specimen** from the native store. Run the default dimer and inspect the two output coordinates, energy, residual force and comparison. Change an element to He to exercise missing coverage or reduce the iteration cap to one to observe nonconvergence. The original input remains separate from the saved report. The pinned method is unshifted LJ for two argon sites, so a neighbor list provides no reduction. No local compilation, tests, quota replay or latency measurements were performed. D17.3 needs a separately licensed, validated learned potential.
