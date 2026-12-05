# Stage 151 — Inspect an electronic-structure result

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-151` branch from origin/main.

## Selected method and acceptance bounds

Import a computed fixed-nuclei H2+ result, with units and source. Evaluate the nonorthogonal two-orbital one-electron Hamiltonian at 2 bohr. Compare total energy to published −0.602634 hartree. Pin a 0.06 hartree minimal-basis error budget, single occupied ground-state orbital. One local CPU core, 128 MiB, four tasks and 40 s wall time. Input limit 512 KiB. Report limit 192 KiB. [Reference](https://www.qcri.or.jp/lab/wp-content/uploads/2011/07/p360.pdf)

## Builder handoff

Open **Inspect electronic structure**. Run the included computed-result record or choose a local JSON file with its source, method and convergence flag. Compare the retained imported energy, generalized eigenpair residual and fixed-nuclei total with their published reference. Change a nucleus to He or the separation to 3 bohr to exercise coverage refusal. The two-centre matrix has an exact parity decomposition and therefore needs no SCF loop. The independent comparison uses the published H₂⁺ energy. A CCCBDB database adapter and general tight-binding parametrization remain open. No local build, test or desktop replay was performed.
