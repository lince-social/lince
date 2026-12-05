# Stage 051 — Open a protein as its own workspace

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-051` branch cut from origin/main.

## Implementation handoff

The **Macromolecular specimen** store entry opens an independent structure from the bundled hairpin or a selected PDBx/mmCIF file. Pick a projected atom or a sequence entry, inspect alternate and missing sites, rotate the structure, add a residue note, and reopen the saved item. The accepted mmCIF and selected residue identity are placement settings. Source opening runs off the Content thread and an earlier open request cannot overwrite a later one. The existing Protein record filter and its fast replay keep their independent entry point.

The desktop preview draws at most 256 depth-sorted sites. Coordinate and flag columns use 13 bytes per site; keys and retained source are additional. This bounded preview has no measured million-atom frame result. CI should exercise the native placement/reopen workflow alongside `cargo test --locked -p lince-specimen --test exchange`.
