# Stage 029 — Preview a topology edit before committing it

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-029` branch cut from origin/main.

## Codex implementation handoff

The nucleus room API exposes Wall::drag, Drag::preview and Drag::commit. A final request checks the captured wall revision, produces one reversible edit and uses shared indices for the jambs, lintel and adjacent triangles. The source replay exercises intermediate, final, late and undo requests. Stage 028 has no editable wall boundary representation on this base. Connecting this API to its room tool and journal is pending. The replay has not run locally.

## Codex implementation handoff

The Topology Castle now exposes Left jamb, Right jamb and Lintel height on a native room wall. Drag previews use its indexed boundary synchronously and Cancel restores the accepted dimensions. Commit checks the captured scene version and updates the three real room wall members and their persistent source parameters as one existing journal batch. Subsequent edits reuse the jamb and lintel ids. Undo and Redo use the existing scene commands. UI previews currently report numeric dimensions; a rendered 3D overlay while dragging and end-to-end replay remain pending.
