# Stage 082 — Replace a selected region of a place

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-082` branch cut from origin/main.

## Codex handoff

Open **Replace a place region**, preview and commit the footprint. Compare accepted faces and source-face numbers, inspect the fine and coarse splat samples and retained support mount, then undo. Subsequent commits take precedence over earlier material in the overlapping replacement region. The convex prism operator partitions triangles into inside and outside fragments, preserving open boundaries. Clipping and two-level splat regression sources are in `world/src/region_clip.rs` and `interface/src/region_review.rs`.

The native editor operates on supplied product geometry. It persists ordering and per-purpose composition modes. It accepts numeric footprints. Drawing a footprint on an existing viewport, wiring the mask into resident GPU cloud products, preserving UVs and stitching terrain seams remain open. No local compilation or tests were run.
