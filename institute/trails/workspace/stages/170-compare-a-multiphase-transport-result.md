# Stage 170 — Compare a multiphase transport result

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-170` branch from origin/main.

## Selected method and acceptance bounds

Two closed well-mixed phases exchange a passive tracer across a fixed interface. Conservative backward Euler at two steps and exact exponential solution. Units mol, m³, m², m/s and s. Pin 8192 steps and relative balance tolerance 1e-12. Spatial coupled-physics exports remain unverified on this base. One local CPU core, 128 MiB, four tasks and 40 s wall time. Input limit 512 KiB. Report limit 192 KiB.

## Builder handoff

Open **Compare multiphase transport**. Run the default closed liquid phases, examine the transferred amount, fine and coarse errors, time series, conservation and direction. Reverse the initial tracer gradient to observe reverse flow. Omit a phase volume, or supply a zero partition coefficient, to exercise refusal. This calculation is a local bounded lumped reference. The separately selected spatial coupled-physics export is absent at the base and spatial transfer/restart remains pending. Native and worker runtime, quota and desktop measurements await CI.
