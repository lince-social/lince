# Stage 155 — Inspect failure under a selected material model

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-155` branch from origin/main.

## Selected method and reference, revision 1

Irreversible bilinear mode-I cohesive traction on a unit planar interface. Independent reference CZ-155/1: tensile strength 1000 Pa, peak opening 1 mm, full separation 4 mm, giving fracture energy 2 J/m² by triangle area. Integrate opening work and compare with the envelope integral. A checkpoint requires peak opening.

Admitted domain: monotonic opening with a secant unloading/reloading branch, no mixed-mode crack initiation or moving crack topology. The independent reference is an analytic synthetic fixture. The worker reports numerical error from each requested run. Local performance and validation measurements are pending.

## Implementation handoff

Open **Cohesive opening** from the native store. Use `4 0.01` and 32 subdivisions for the default case. The reference work for the default area is 0.02 J at complete separation. Use 15 and 30 subdivisions to move the peak between grid points and inspect the work error. Paste the returned maximum opening after a vertical bar for a subsequent unload/reload. Replacing it with `null` must refuse the transfer.

Each accepted result retains the method version, source revision, inputs and output on the placement. The confined worker admits 4–128 subdivisions, one core, 256 MiB, four tasks and 30 seconds. It reports measured elapsed time, input bytes and the kernel memory peak when available. For the desktop replay, cancel a running request and reopen the placement to check its last accepted result. Start three overlapping specialist jobs to exercise the two-lease cap.

The numerical values above are reference expectations. Local compilation, execution, desktop replay and timing were deferred to the merger’s CI and desktop review.
