# Stage 101 — Author a repeated material structure

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-101` branch cut from origin/main.

## Handoff

Choose **Laminate layup** in the component store. Supply the trimmed footprint, repeat count and ordered plies with source keys, material references, thickness and fibre orientation. Regeneration validates the complete candidate before saving it. The card rebuilds the same bounds and material assignments when reopened. Each generated region exposes eight corners and its in-plane fibre vector. The bounded profile supports planar laminates with at most 4096 plies.

Replay `cargo test --locked -p lince-world repeated_geometry_preserves_ply_identity` in CI. The independent three-ply fixture doubles one thickness and checks the top face, fibre and source assignment. The production fixture starts at 100 × 50 × 4 mm. The native component and tests were not run locally.
