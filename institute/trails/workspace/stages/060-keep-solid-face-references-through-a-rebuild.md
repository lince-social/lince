# Stage 060 — Keep solid-face references through a rebuild

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-060` branch cut from origin/main.

## Codex implementation handoff

The CAD history adapter consumes explicit per-operation face maps, distinguishes exact/split/removed/unknown and accepts only a listed split candidate for repair. It caches content-addressed feature prefixes under a byte cap and isolates cancelled or failed results. The replay source edits feature ten and expects one evaluation. Stage 059 has no selected geometry kernel or running CAD worker adapter on this base. Real bracket rebuild, editor repair, worker/crash replay and STEP evidence remain pending.
