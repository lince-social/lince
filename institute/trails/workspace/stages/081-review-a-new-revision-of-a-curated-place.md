# Stage 081 — Review a new revision of a curated place

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-081` branch cut from origin/main.

## Codex handoff

Use **Review curated place revisions** in the Castle store. Compare, close and reopen offline with the candidate pending. Adopt it and check that the pinned photo and fixed marker stay put while the attached lamp rises 1 cm with the followed survey. Undo restores both manifest and placement values. Reject discards the candidate. Removing the deck requires a named repair or fixing the lamp at its retained pose. The source replay is in `crates/interface/src/curated_revision.rs`.

The Castle persists a locally supplied manifest, placement overlay and undo snapshot together through scene settings. The review reports capture revisions, support values and declared resident bytes. Remote provider synchronization, measured byte counts and a renderer cutover are outside this implementation. No local build or tests were run.
