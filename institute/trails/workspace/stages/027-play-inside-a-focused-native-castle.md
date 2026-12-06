# Stage 027 — Play inside a focused native Castle

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-027` branch cut from origin/main.

## Codex implementation handoff

Place two Kamalie Castles from the store, click one board and use the arrows to reach its diamond. R restarts its seed and Escape releases the board. Drag the header or close the Castle. Each copy owns a scoped room on the retained Content surface, with no timers. The source test covers reachability and deterministic reset across 64 seeds. No local execution or frame-cost measurements were performed.

## Codex implementation handoff

The Castle and stage 112 Area adapter now share lince_workspace::kamalie_room and its reachability replay, including the same seed, walls, movement and finish rule.
