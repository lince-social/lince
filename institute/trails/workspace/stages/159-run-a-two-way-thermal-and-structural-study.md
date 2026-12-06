# Stage 159 — Run a two-way thermal and structural study

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-159` branch from origin/main.

## Selected method and reference, revision 1

Linear adiabatic thermoelastic bar and external axial spring under a linearly ramped axial load over one second. Coupled unknowns are strain and temperature. Independent reference TC-159/1 eliminates temperature from C·ΔT+βT0·Δe=0 and K·e−βΔT=force, giving e=force/(K+β²T0/C). Both domains accept or reject the same candidate.

Admitted domain: one axial normalized-volume linear reversible element, constant coefficients, small strain; no contact or heat flux. The independent reference is an analytic synthetic fixture. The worker reports numerical error from each requested run. Local performance and validation measurements are pending.

## Implementation handoff

Open **Coupled thermoelastic bar** from the native store. Use `100 32 0.0000000001` and 32 subdivisions for the default case. The exact final strain for the linear 1 s ramp is 100/12400. Append `| 4` to exhaust step 4’s iteration allowance and retry that step from the previous accepted thermal and mechanical state. Compare the recovered result with the uninterrupted run and inspect the energy balance. Set the iteration cap to 1 to exercise a terminal failure.

Each accepted result retains the method version, source revision, inputs and output on the placement. The confined worker admits 4–128 subdivisions, one core, 256 MiB, four tasks and 30 seconds. It reports measured elapsed time, input bytes and the kernel memory peak when available. For the desktop replay, cancel a running request and reopen the placement to check its last accepted result. Start three overlapping specialist jobs to exercise the two-lease cap.

The numerical values above are reference expectations. Local compilation, execution, desktop replay and timing were deferred to the merger’s CI and desktop review.
