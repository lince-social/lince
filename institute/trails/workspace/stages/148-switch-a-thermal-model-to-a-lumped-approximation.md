# Stage 148 — Switch a thermal model to a lumped approximation

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-148` branch cut from origin/main.

## Builder handoff

Thermal model transition maps the spatial slab into a one-section thermal RC ladder, advances on M6 via the 074 boundary service, and fills the thermal domain table. The fine solve continues as a comparison.

**Review replay.** Advance under the default 20 W load, switch, inspect identical mean and energy, advance again and compare against the fine reference. Refine to a uniform spatial field. Set thickness to 0.2 m and film to 20 W/m²K: Bi=0.2 and coarsening must refuse.

**Verification and scope.** The 074 transition service gains a DC capacity restore constructor for absolute time and stored temperature. When merging after 074, retain this constructor. Benchmark, cross-process transfer and higher-order ladders remain open. Spatial refinement retains mean energy and reports discarded spatial deviation. No local compilation or tests were run. See the branch workflow for execution evidence.
