# Stage 030 — Edit a chosen group of mesh copies

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-030` branch cut from origin/main.

## Codex implementation handoff

World mesh_variants captures slots by selected or shared-definition scope, guards each input, applies uniform scaling or vertex colour to MeshData and reuses products by source revision and exact operation sequence. The B40-style source replay checks sharing, unselected geometry, undo, redo and collection. Normal selection UI, document recipe persistence and reopen still need the durable model seam. No replay was run locally.
