# Stage 176 — Run a bounded astronomical dynamics study

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-176` branch from origin/main.

## Selected method and reference

Planar bound Kepler orbit in canonical units revision 1. Heliocentric inertial two-body orbit with GM=a=1. Exact elliptic Kepler drift for the unperturbed Wisdom–Holman split, with a separate adaptive extrapolated RK4 integration and a tabulated apsidal reference. Excludes close encounters, relativity and cosmology.

## Implementation handoff

Place **Orbital dynamics** from the store. Run the default conditions, change one input, then cancel or give an out-of-range input. The last accepted receipt reopens with its method, source hash, inputs and resource measurements. The independent half-period apocentre is (−1−e, 0). The two-body WH implementation uses only its exact elliptic drift. The second tier uses adaptive Richardson-extrapolated RK4. The receipt compares both with the apocentre geometry; planetary interactions and full many-body splitting are outside the pinned model.

Only source and Git were inspected locally. Numerical results, runtime measurements and the native replay await CI or reviewer execution.
