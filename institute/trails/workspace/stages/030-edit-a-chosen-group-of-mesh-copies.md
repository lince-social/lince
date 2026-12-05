# Stage 030 — Edit a chosen group of mesh copies

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-030` branch cut from origin/main.

## Codex implementation handoff

World mesh_variants captures slots by selected or shared-definition scope, guards each input, applies uniform scaling or vertex colour to MeshData and reuses products by source revision and exact operation sequence. The B40-style source replay checks sharing, unselected geometry, undo, redo and collection. Normal selection UI, document recipe persistence and reopen still need the durable model seam. No replay was run locally.

## Native authoring handoff

Select model placements, open Topology and refresh. Shape size in thousandths of source shows source package ids and target counts for Selected objects and Edit shared definition. Commit either scope to scale model geometry while retaining each placement's orientation, position, instance units, materials and settings. The native path captures the target ids and scene version, writes an immutable self-contained glTF or GLB variant and sends one ordinary guarded scene journal batch. Reopen resolves the saved package. A second matching group references the same content-derived asset id. Enter 1000 to restore the original source. The last live instance releases the World mesh. Durable asset garbage collection across undo history and full B40 UI replay remain unverified.
