# Stage 160 — Inspect a bounded fluid-flow result

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-160` branch from origin/main.

## Selected method and reference, revision 1

Steady plane Poiseuille flow with no-slip walls, constant viscosity and pressure gradient. Independent reference PF-160/1: unit-width flux Q=G H³/(12μ), peak speed G H²/(8μ), inlet/outlet flux difference zero. Compare a tridiagonal finite-difference profile and numerical quadrature under refinement.

Admitted domain: parallel plates, fully developed incompressible laminar flow, unit width, Reynolds number below 1000. The independent reference is an analytic synthetic fixture. The worker reports numerical error from each requested run. Local performance and validation measurements are pending.

## Implementation handoff

Open **Laminar channel flow** from the native store. Use `0.002 0.01 100 1000` and 32 subdivisions for the default case. The default unit-width flux is 6.66667×10⁻⁶ m²/s and the peak velocity is 0.005 m/s. Each run computes the flux error on two grids and the momentum residual. Equal incoming and outgoing mass flux follows from the fully developed assumption. Append `| no-slip 1e-20` for a stringent residual cutoff or `| slip` to exercise unsupported boundaries.

Each accepted result retains the method version, source revision, inputs and output on the placement. The confined worker admits 4–128 subdivisions, one core, 256 MiB, four tasks and 30 seconds. It reports measured elapsed time, input bytes and the kernel memory peak when available. For the desktop replay, cancel a running request and reopen the placement to check its last accepted result. Start three overlapping specialist jobs to exercise the two-lease cap.

The numerical values above are reference expectations. Local compilation, execution, desktop replay and timing were deferred to the merger’s CI and desktop review.
