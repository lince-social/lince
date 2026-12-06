# Stage 165 — Inspect an electromagnetic field on a device

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-165` branch from origin/main.

## Selected method and reference

Concentric electrodes revision 1. Axisymmetric homogeneous electrostatic dielectric between perfectly conducting concentric cylinders. Conservative radial finite-volume solve versus the analytical logarithmic potential and line charge. No end fringing.

## Implementation handoff

Place **Coaxial electric field** from the store. Run the default conditions, change one input, then cancel or give an out-of-range input. The last accepted receipt reopens with its method, source hash, inputs and resource measurements. The radial profile prints source radius and potential at five locations. Halving the interval size changes the finite-volume field error relative to the exact logarithmic solution. The method excludes axial variation and edge fields.

Only source and Git were inspected locally. Numerical results, runtime measurements and the native replay await CI or reviewer execution.

The accepted receipt also stores the rendered source cross-section. The dielectric colour scale uses the solved nodal potential interpolated at each radius. A refused or canceled run preserves the last accepted picture.
