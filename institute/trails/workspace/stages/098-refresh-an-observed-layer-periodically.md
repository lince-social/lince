# Stage 098 — Refresh an observed layer periodically

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-098` branch cut from origin/main.

## Codex handoff

Place **Refresh an observed layer** and select a local JSON capture manifest. Entries have `camera`, shared registered image-space `frame`, `unix_seconds` and an image path relative to the manifest. Start a bounded native timer, then change two source images on separate updates. The derived layer reports an actual 8×8 luma grid and a distinct digest when the capture changes. Manual cells remain separately editable. Lose one view or let it expire to retain the last valid observation with an explicit coverage reason. Stop cancels the timer and invalidates its generation.

History keeps the latest 60 revisions, one per hour within a day and up to 16 explicit pins. A session stops after 1,440 scheduled runs. Reopening restores observations and authored edits, with scheduling stopped until explicitly restarted. The regression source advances 1,440 minute updates. This is an image-space derived model over pre-registered views, without metric 3D inference or Fiote query integration. No local compilation or tests were run.
