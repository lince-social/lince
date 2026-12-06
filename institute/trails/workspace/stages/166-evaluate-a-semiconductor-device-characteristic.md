# Stage 166 — Evaluate a semiconductor device characteristic

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-166` branch from origin/main.

## Selected method and reference

LED_RED stage 113 authored SPICE model. Fixture LED_RED model with saturation current, ideality factor and series resistance at 300 K. Bracket the implicit current at a terminal voltage and compare a current sweep with closed-form forward voltage. Excludes breakdown, self-heating and junction capacitance.

## Implementation handoff

Place **LED characteristic** from the store. Run the default conditions, change one input, then cancel or give an out-of-range input. The last accepted receipt reopens with its method, source hash, inputs and resource measurements. Uses the actual reusable LED_RED library card and reports B43 D1 terminal polarity, series resistance, forward current and independently specified current checkpoints. Reference values describe the authored compact model, not a measured commercial LED.

Only source and Git were inspected locally. Numerical results, runtime measurements and the native replay await CI or reviewer execution.

The worker reopens the B43 board document, resolves D1’s DRIVE and GND terminals through the design selection API, and displays each pin, pad, net and position beside its model role. The retained receipt identifies both the board and model revisions.
