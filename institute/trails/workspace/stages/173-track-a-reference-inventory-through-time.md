# Stage 173 — Track a reference inventory through time

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-173` branch from origin/main.

## Selected method and reference

I-131 parent inventory, EPA 2021 archived half-life table. Single-parent Bateman solution. Adopt the 8.02 d I-131 half-life and aggregate all decayed atoms as daughter inventory. Compare nested half-life checkpoints and an independent numerical matrix exponential approximation. Counts are expectations; Poisson/binomial sampling uncertainty is stated separately. Source https://19january2021snapshot.epa.gov/radiation/radionuclide-basics-iodine_.html

## Implementation handoff

Place **Decay inventory** from the store. Run the default conditions, change one input, then cancel or give an out-of-range input. The last accepted receipt reopens with its method, source hash, inputs and resource measurements. At 8.02 days the expected parent count is one half of the initial count. Daughter output aggregates all decayed atoms. The model covers a closed single-parent inventory and excludes subsequent reactions.

Only source and Git were inspected locally. Numerical results, runtime measurements and the native replay await CI or reviewer execution.
