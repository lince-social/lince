# Stage 102 — Exchange a toleranced manufacturing drawing

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-102` branch cut from origin/main.

## Builder handoff

A persistent Manufacturing drawing Castle derives distance and tolerance limits from an accepted planar edge. It publishes and reopens a dimensioned, millimetre SVG with source feature/revision metadata.

**Review replay.** Use the default 60 × 80 mm edge, publish and paste into Reopen SVG. Expect feature plate-edge@1, nominal 100 mm and limits 99.8–100.3 mm. Mutating a published coordinate alone must fail.

**Verification and scope.** The exchange supports the canonical single-edge SVG subset and local feature references. External CAD feature resolution and other dimensions are outside this implementation. No local compilation or tests were run. See the branch workflow for execution evidence.

The native exchange path opens existing files and publishes new files through a background job. A stale open preserves newer edits. Published files can be reopened by path.
