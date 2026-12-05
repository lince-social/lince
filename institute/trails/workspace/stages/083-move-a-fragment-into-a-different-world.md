# Stage 083 — Move a fragment into a different world

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-083` branch cut from origin/main.

## Codex handoff

**Move a place fragment** opens an existing packed workspace offline. Select a metre box and rebasing origin and save to a fresh package. In a different local scene package place a shared instance, then use that result as destination for an editable copy. Shared placements retain definition revisions. Copies remap part/revision IDs and their payload ownership. Destination and source documents remain untouched. Package closure and attribution use the existing exporter and verified one-store chunks.

Selection uses placement origins and keeps entire selected objects. Global terrain and textures without per-object bounds cannot be cropped through a source boundary yet. The destination output is a standard reopening package. Independence regression source is in `crates/interface/src/place_fragment.rs`; no local compilation or tests were run.
