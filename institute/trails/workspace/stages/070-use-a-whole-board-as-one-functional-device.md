# Stage 070 — Use a whole board as one functional device

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-070` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Handoff

Movement module in the Laboratory binds the B43 movement connector and OUT to the kernel’s typed signal interface. A versioned movement model uses M5’s analytic crossing time and a 100 ms output hold. Each occurrence has its own time and latch and can operate while the editable source is unloaded. Open OUT to inspect the bound schematic pin, board pad, net and position. Board edits require a resolved grant and an accepted source revision. Offline packages retain the board and validate the implementation digest, port map and model version before reopening. A changed board requires renewed binding evidence.

The native case and independent_occurrences_reopen_and_cross_probe cover unloaded behavior, independent state, denied edits, export/reopen and stale association. The fixture resolves hosted permission locally. Remote transport, procurement posting and third-party source updates remain separate integrations.
