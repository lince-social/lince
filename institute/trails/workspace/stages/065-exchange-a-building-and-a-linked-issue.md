# Stage 065 — Exchange a building and a linked issue

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-065` branch cut from origin/main.

## Codex implementation handoff

The building-exchange CLI reads bounded IFC STEP DATA and an optional BCF 2.x archive. It resolves selected component GlobalIds to elements, quantities to related objects, and reports unsupported entity classes by STEP id. Original IFC text is retained for byte-preserving re-export. Unit declarations and explicit quantity unit references are preserved. This path ships zero additional geometry kernels. A stage 059 kernel selection, geometry and void relationships, inherited unit conversion, authoring/export of modified IFC and BCF, sandboxed worker registration and end-to-end verification remain open.
