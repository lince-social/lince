# Stage 161 — Inspect a bounded acoustic response

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-161` branch from origin/main.

## Selected method and reference, revision 1

Lossless 1-D rigid-ended duct. Initial modal pressure is cos(πx/L), initial velocity zero. Independent AD-161/1 receiver pressure is cos(πx/L) cos(πct/L) Pa; compare centered second-order time/space differences at an interior microphone.

Admitted domain: single longitudinal mode, reflecting ends, homogeneous air at c=343 m/s, 0.001–2 periods; no wall losses. The independent reference is an analytic synthetic fixture. The worker reports numerical error from each requested run. Local performance and validation measurements are pending.

## Implementation handoff

Open **Acoustic duct response** from the native store. Use `1 0.25 0.375` and 32 subdivisions for the default case. For the default mode, the analytical receiver pressure is −0.5 Pa. Each run compares the interpolated receiver pressure at two mesh resolutions, records time, position, error, step count and memory extent. Vary the receiver fraction and phase to sample elsewhere in the same bounded duct.

Each accepted result retains the method version, source revision, inputs and output on the placement. The confined worker admits 4–128 subdivisions, one core, 256 MiB, four tasks and 30 seconds. It reports measured elapsed time, input bytes and the kernel memory peak when available. For the desktop replay, cancel a running request and reopen the placement to check its last accepted result. Start three overlapping specialist jobs to exercise the two-lease cap.

The numerical values above are reference expectations. Local compilation, execution, desktop replay and timing were deferred to the merger’s CI and desktop review.
