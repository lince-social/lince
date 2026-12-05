# Stage 147 — Follow heating or cooling over time

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-147` branch cut from origin/main.

## Builder handoff

Native transient heat history uses implicit conduction, boundary radiation/convection and uniform source power. It displays mean/core/surface temperatures, energy balance and the low-Biot cooling reference.

**Review replay.** Advance the default cooling case 20 steps, compare against the exponential and repeat at half dt for the same duration. Edit a revision and verify advance is refused before reset. Cancel then attempt another step. The insulated constant-source test uses ΔT = Q/(m cp).

**Verification and scope.** Bounded inline steps are atomic. Cancel prevents future steps and preserves history; there is no interrupt inside an individual inline step. History retains 128 samples. No local compilation or tests were run. See the branch workflow for execution evidence.
