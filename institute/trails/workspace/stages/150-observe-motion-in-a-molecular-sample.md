# Stage 150 — Observe motion in a molecular sample

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-150` branch from origin/main.

## Selected method and acceptance bounds

Periodic reduced-unit monoatomic Lennard–Jones sample, velocity Verlet with Langevin splitting and cubic cell lists. Compare kinetic temperature with equipartition and halve the step. Up to 216 particles and 12000 steps, eight sampling blocks. Represented moles stay independent of sample count. One local CPU core, 128 MiB, four tasks and 40 s wall time. Input limit 512 KiB. Report limit 192 KiB. [Reference](https://www.nist.gov/mml/csd/chemical-informatics-group/lennard-jones-fluid-properties)

## Builder handoff

Open **Observe molecular motion**, run the default conditions, inspect coarse and fine means, eight-block standard errors, temperature trace, integration steps, clock and seed. Change only represented moles and rerun to exercise sample independence. A cube shorter than five sigma or an unregistered element must give a visible refusal. NIST bulk-fluid thermodynamic state-point replication and biomolecular OpenMM integration are outside this small sample. The reference observable is canonical equipartition. Local verification was static. Statistical accuracy, resource limits and native cancel/reopen await CI.
