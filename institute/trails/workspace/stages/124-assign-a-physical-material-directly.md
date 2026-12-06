# Stage 124 — Assign a physical material directly

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-124` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Implementation handoff

In **Topology**, choose a local rod or region placement and assign the steel or wood coupon. The ordinary guarded scene transaction journals a physical setting on that occurrence. Its visual material setting is independent. Reopen the workspace to inspect density, units, conditions and source. Enter a second mass and volume reading to compare; accept changes the chosen evidence explicitly.

The illustrative steel coupon gives 7850 kg/m³ from 78.5 g / 10 cm³; wood gives 650 kg/m³. The forward-mode quotient gradient propagates two input standard uncertainties and their optional correlation. Two independent readings at matching conditions are compared using a stated 95% normal difference interval. This implementation covers density, with explicit normal uncertainty and without inferred contact coefficients or a microscopic specimen.

Local builds and tests were skipped as requested. The stage branch is ready for remote review.
