# Stage 048 — Play as an object in a temporary trial

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-048` branch cut from origin/main.

## Codex implementation handoff

World possession::Trial runs a bounded private input queue and pose over a captured document placement. Release clears held input, a newer fence resumes, discard consumes the overlay, and Keep rechecks document, source revision, placement and grant before returning one regular guarded DocOp::Move. Test source uses two bracket placements and normal undo. The desktop controller, inspector and grant service still need to call the API. No local replay was run.
