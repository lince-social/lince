# Stage 167 — Inspect the result of a modeled fabrication step

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-167` branch from origin/main.

## Selected method and reference

Oxide coupon revision 1. Isothermal planar Deal–Grove law with authored A=0.20 µm, B=0.01 µm²/h. Integrate linear-parabolic growth with explicit midpoint, compare the positive quadratic root. Constants model a teaching coupon only.

## Implementation handoff

Place **Oxide growth** from the store. Run the default conditions, change one input, then cancel or give an out-of-range input. The last accepted receipt reopens with its method, source hash, inputs and resource measurements. The 10 × 10 µm authored coupon retains its named oxide layer and process revision. The initial thickness, process duration, final thickness, volume, and coarse/fine residual reopen in the receipt. Other processes are rejected.

Only source and Git were inspected locally. Numerical results, runtime measurements and the native replay await CI or reviewer execution.

The accepted receipt also stores the rendered source cross-section. The section distinguishes substrate, original oxide and the computed growth at the original surface. A refused or canceled run preserves the last accepted picture.
