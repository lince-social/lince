# Stage 172 — Inspect a reference radiation-transport result

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-172` branch from origin/main.

## Selected method and reference

NIST liquid water attenuation table, 100 keV row. Monoenergetic narrow-beam uncollided photons in homogeneous water. Score survivor histories with a fixed generator and compare Beer–Lambert transmission. The reported uncertainty is sampling uncertainty only. Source https://physics.nist.gov/PhysRefData/XrayMassCoef/ComTab/water.html

## Implementation handoff

Place **Photon transmission in water** from the store. Run the default conditions, change one input, then cancel or give an out-of-range input. The last accepted receipt reopens with its method, source hash, inputs and resource measurements. Counts uncollided histories, records the deterministic seed and compares the estimate to exact narrow-beam attenuation at the same thickness. The timing and memory are measured only when a user runs the worker.

Only source and Git were inspected locally. Numerical results, runtime measurements and the native replay await CI or reviewer execution.
