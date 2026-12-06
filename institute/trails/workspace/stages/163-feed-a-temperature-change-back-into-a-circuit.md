# Stage 163 — Feed a temperature change back into a circuit

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-163` branch from origin/main.

## Selected method and reference

B44 teaching load in the one-node stage 148 thermal ladder. Positive linear temperature-coefficient resistor at a bounded DC voltage step. Solve voltage, current and thermal rise in one implicit M6 group. Compare the fixed point with the independent quadratic root, and the one-way time trace with its exponential.

## Implementation handoff

Place **Electrothermal feedback** from the store. Run the default conditions, change one input, then cancel or give an out-of-range input. The last accepted receipt reopens with its method, source hash, inputs and resource measurements. Both source rows share one M6 group, adaptive integration, group checkpoint and Newton/LU system. A deliberately invalid candidate exercises the rollback guard. The panel also reads the accepted M6 DC solution and displays it beside the closed-form feedback root. The power and loss integrals use the displayed number of output intervals. Physical field transfer outside this bounded fixture is unverified.

Only source and Git were inspected locally. Numerical results, runtime measurements and the native replay await CI or reviewer execution.
