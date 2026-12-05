# Stage 091 — Drape a registered image on terrain

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-091` branch cut from origin/main.

## Codex handoff

In **Drape a registered terrain image**, supply a PNG/JPEG and a local height-grid JSON object with `origin`, `spacing`, `width`, `height` and row-major `metres` (null for missing). Enter a known pixel-centre affine or choose `controls` with local XY ties. The estimator is identical to stage 077. Preview reports withheld errors; save publishes a new glTF candidate and reopen invokes the normal model loader. The glTF preserves the registration, terrain origin and check results in extras. Transparent image cells, missing heights and out-of-range terrain receive no appearance triangles.

The bounded implementation samples pixel colour into mesh vertices and retains measured heights. The cancellation callback is checked by row. Native discard acts between previews; interrupting an in-progress UI operation and scene overlay comparison remain open. Replay source in `crates/interface/src/terrain_drape.rs` checks cancellation, an edge hole and reopening through the importer. No local compilation or test was run.
