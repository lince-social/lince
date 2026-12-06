# Stage 152 — Compare a molecular reaction result

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-152` branch from origin/main.

## Selected method and acceptance bounds

Locate the diabatic crossing barrier of a two-state harmonic electron-transfer toy model by bisection. Independent Marcus solution (lambda+deltaG)^2/(4 lambda), energies eV. Bound 80 iterations, numerical error 1e-9 eV and extrema under input uncertainty. One local CPU core, 128 MiB, four tasks and 40 s wall time. Input limit 512 KiB. Report limit 192 KiB. [Reference](https://doi.org/10.1063/1.1742723)

## Builder handoff

Open **Compare a reaction observable** and run the default equal-curvature states. The crossing lies at 5/12 along the normalized solvent coordinate, with barrier 0.2083333333 eV. Inspect its two input-uncertainty endpoints and the independently evaluated analytic barrier. Choose identical states, remove reorganization energy, or extend the uncertainty past the supported normal region to exercise refusals. The result describes this classical model only. The worktree received static source and diff checks. Runtime bounds, native cancellation, quota and desktop replay remain unmeasured.
