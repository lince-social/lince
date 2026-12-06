# Stage 129 — Drive a mechanical load with a simulated motor

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-129` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Codex implementation handoff

Place Motor and rigid load. Reset free, advance at 5, 10 or 20 ms, then change opposing torque to 0.08 N·m and compare winding current, back-EMF, shaft and actual rigid-body angular speed. Reset locked to observe winding current approaching 3 A. The M6 network includes rotor and load inertia, drag and load current. Each mechanical boundary emits exactly one net load impulse to the Rapier world. Metered supply, loss, external work and stored-energy change give the displayed energy residual. Source-level checks in network-solver/src/motor.rs exercise the three step sizes and analytic steady values. The bounded panel uses an isolated rigid world with one constant-inertia shaft. General joints/contact reaction coupling, worker dispatch and measured runtime remain open. No local compilation or replay.
