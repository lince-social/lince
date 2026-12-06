# Stage 158 — Apply a temperature field to a structural study

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-158` branch from origin/main.

## Selected method and reference, revision 1

A source-free one-dimensional slab field from stage 146 is linearly interpolated onto a free axial bar. Independent reference TE-158/1 is ΔL=α L((Tleft+Tright)/2−Tref). L=1 m, α=12e−6/K, 300 to 400 K and reference 300 K yield 0.0006 m.

Admitted domain: common local metre axis and kelvin, monotone coincident endpoints, free expansion with a single fixed datum. The independent reference is an analytic synthetic fixture. The worker reports numerical error from each requested run. Local performance and validation measurements are pending.

## Implementation handoff

Open **Thermal bar expansion** from the native store. Use `1 300 400 300 0.000012 1` and 32 subdivisions for the default case. The stage 146 steady-heat solver supplies the nodal temperatures for the bar. The exact free expansion is 0.0006 m. Compare the transfer and displacement errors at 16 and 64 structural cells. Change the final length to 1.1 m to refuse an incompatible mesh extent before solving the temperature field. The transfer supports a common one-dimensional local axis.

Each accepted result retains the method version, source revision, inputs and output on the placement. The confined worker admits 4–128 subdivisions, one core, 256 MiB, four tasks and 30 seconds. It reports measured elapsed time, input bytes and the kernel memory peak when available. For the desktop replay, cancel a running request and reopen the placement to check its last accepted result. Start three overlapping specialist jobs to exercise the two-lease cap.

The numerical values above are reference expectations. Local compilation, execution, desktop replay and timing were deferred to the merger’s CI and desktop review.
