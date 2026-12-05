# Stage 146 — Calculate steady heat flow

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-146` branch cut from origin/main.

## Builder handoff

Native steady slab inspector. It solves both face balances with combined convection and nonlinear radiation, and samples the exact interior linear field.

**Review replay.** Open Steady heat flow. The default fixed 400 K face and film at 300 K give 350 K at the outlet, flux 1000 W/m² and 200 W integrated power. Change mesh from 8 to 32 and inspect matching values. Two insulated faces are refused.

**Verification and scope.** Constant isotropic 1-D slab, no volumetric generation. Native samples use the typed source region, without an M7 viewport overlay. No local compilation or tests were run. See the branch workflow for execution evidence.
