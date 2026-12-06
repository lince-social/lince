# Stage 174 — Inspect a coupled power and heat reference

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-174` branch from origin/main.

## Selected method and reference

Normalized stable thermal-response fixture revision 1. Source-driven subcritical one-mode point kinetics and a single heat capacity on M6. Synthetic relaxation of normalized power, one-way deposition, fixed ambient, no reactor-specific constants. Independent convolution of two exponentials and an energy integral.

## Implementation handoff

Place **Power and heat response** from the store. Run the default conditions, change one input, then cancel or give an out-of-range input. The last accepted receipt reopens with its method, source hash, inputs and resource measurements. Both source rows share one M6 group, adaptive integration, group checkpoint and Newton/LU system. A deliberately invalid candidate exercises the rollback guard. The power and loss integrals use the displayed number of output intervals. Physical field transfer outside this bounded fixture is unverified.

Only source and Git were inspected locally. Numerical results, runtime measurements and the native replay await CI or reviewer execution.
