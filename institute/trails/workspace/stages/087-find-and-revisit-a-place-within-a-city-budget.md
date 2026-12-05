# Stage 087 — Find and revisit a place within a city budget

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-087` branch cut from origin/main.

## Codex handoff

**Find an offline city place** builds immutable local indexes from newline-delimited rows or a deterministic 100,000-feature fixture. Search the memory-mapped finite-state name dictionary or Hilbert-packed R-tree. Bookmark a result, reopen and revisit it. A supplied directory map pack can provide a verified fine tile or its named coarse fallback. Index publication writes a temporary file and commits only a completed index to a new name.

The regression source in `crates/world/src/city_index.rs` compares exact point and name search and asserts an encoded fixture under 3.2 MB. Measured peaks, the 30-minute navigation run, disk-full injection, an interruptible native build and authorized live deltas remain open. Local builds and test execution are deferred to CI.
