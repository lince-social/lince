# Stage 050 — Edit a periodic crystal cell

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-050` branch cut from origin/main.

## Implementation handoff

Add **Periodic crystal cell** from the native component store. The nonorthogonal CIF fixture opens with stable asymmetric-site labels. Apply a fractional-coordinate, occupancy or lattice edit, then preview a bounded supercell. The result lists each image’s originating site, operator, tile and Cartesian position in ångströms. The card persists accepted source patches and repeat counts in placement settings. It exposes 64 image rows from at most 4096 generated images.

The form uses the merged 049 exchange and cell validation, including orbit deduplication and source-preserving CIF export. Replay the stage form case with `cargo test --locked -p lince-interface supercell_retains_source_across_reopen` and the crystal reference cases with `cargo test --locked -p lince-specimen`. A 2 × 3 × 1 preview of the initial fixture has 18 images. Runtime and visual verification belong to CI.

The native exchange path opens existing files and publishes new files through a background job. A stale open preserves newer edits. Published files can be reopened by path.
