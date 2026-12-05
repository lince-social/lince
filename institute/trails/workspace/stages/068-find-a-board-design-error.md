# Stage 068 — Find a board design error

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-068` branch cut from origin/main.

## Implementation handoff

Open **Board rules** in the native Laboratory. The accepted B43 revision runs the stage 066 electrical and physical checks synchronously. Disconnect the supply, inspect its schematic coordinate, symbol pin and pad, then reconnect it. Each edit checks its expected revision and recomputes the findings. The native replay is `workspace-068-board-rules.case`. The existing `b43_frame_budget` release fixture measures the board and ten copies. Timing and runtime evidence await CI.
