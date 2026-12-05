# Stage 056 — Add a bounded transient visual effect

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-056` branch cut from origin/main.

## Codex implementation handoff

World effect::trail accepts a supplied mesh, material, tint, sampling period, capacity and lifetime. Its bounded occurrence ring enforces shared per-frame emission budget, keeps monotonic samples, exposes the next expiry and releases actual World objects through the frame fence. A ten-occurrence test source checks saturation and release. Authoring controls, persistence and measured frame costs remain pending.
