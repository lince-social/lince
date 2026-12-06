# Stage 121 — Build a reusable electrical subcircuit

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-121` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Codex implementation handoff

Place Reusable electrical subcircuit, leave 1 kΩ, 1 µF, 298.15 K, choose 35% duty and Run both placements. Each line reports PWM and both stored-node voltages beside the independently integrated exponential. Repeat with altered ambient kelvin and lux. The panel saves the typed parameters, instantiates both copies of its generated passive netlist and applies separate photocurrent sources. Unit checks in mixed-signal/src/subcircuit.rs cover the two copies and incompatible terminal order. This bounded editor exposes a fixed terminal map and six samples. Arbitrary schematic placement, reusable library export and worker timing remain open. Static inspection only.
