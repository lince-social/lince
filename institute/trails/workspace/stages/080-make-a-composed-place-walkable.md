# Stage 080 — Make a composed place walkable

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-080` branch cut from origin/main.

## Codex handoff

Place **Walk a composed place** from the Castle store. Walk from the starting point through the underpass and protected opening onto the step. Set the destination to `[6,0]` and walk again. The imagery beyond the end of the ground supplies no support and the feet remain at the last supported sample. Inspect at `[0,0,0]` to see the bridge and underpass spans independently. Edit source boxes, walk limits and dimensions, then reopen the saved Castle.

The composition uses the existing sparse distance field, Surface Nets collision products, span queries and capsule walker. The fixture uses rectangular authored support volumes. Automatic ingestion of existing place layers, a first-person viewport and timed interactive measurements remain open. The replay source is in `crates/interface/src/composed_walk.rs`. Compilation and execution are deferred to CI.
