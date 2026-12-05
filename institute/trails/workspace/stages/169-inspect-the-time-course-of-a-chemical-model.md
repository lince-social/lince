# Stage 169 — Inspect the time course of a chemical model

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-169` branch from origin/main.

## Selected method and acceptance bounds

Robertson homogeneous kinetics, M6 SDIRK2, sparse analytic Jacobian and step doubling. Compare dimensionless fractions at 0.4, 4 and 40 s with SUNDIALS CVODE output, check total fraction, bound trials at 20000 and major-species errors at 1e-4. One local CPU core, 128 MiB, four tasks and 40 s wall time. Input limit 512 KiB. Report limit 192 KiB. [Reference](https://github.com/LLNL/sundials/blob/main/examples/cvode/serial/cvRoberts_dns.c)

## Builder handoff

Open **Inspect a chemical time course** and run the canonical Robertson experiment. The bounded worker reports both integrations, accepted/rejected steps, the three SUNDIALS CVODE checkpoints and worst material residual. Change the declared initial composition to exercise reference-coverage refusal. The circuit solver and the chemical residual now use the same SDIRK2 tableau. The chemical worker stamps seven analytic Jacobian nonzeros through M6's pivoted LU. Its three-variable matrix uses the existing dense small-system storage. The numerical replay and electrical regression await CI. [Independent reference output](https://github.com/LLNL/sundials/blob/main/examples/cvode/serial/cvRoberts_dns.out)
