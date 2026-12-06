# Stage 168 — Inspect a chemical equilibrium result

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-168` branch from origin/main.

## Selected method and acceptance bounds

Ideal-gas Gibbs minimization by reaction extent for O2 ⇌ 2 O with NASA7 data from GRI-Mech 3.0. Compare to independent mass-action solution and oxygen atom balance. Pin 1000–3500 K, 0.1–10 atm, 1e-7 mole fraction error. Two neutral species in a fixed-pressure isothermal vessel. One local CPU core, 128 MiB, four tasks and 40 s wall time. Input limit 512 KiB. Report limit 192 KiB. [Reference](https://github.com/Cantera/cantera/blob/v3.0.0/data/gri30.yaml)

## Builder handoff

Open **Inspect chemical equilibrium**, run the 3000 K, 1 atm oxygen vessel and compare mole fractions, Gibbs gradient and oxygen-atom balance. Rerun at 999 K or with an unregistered neutral species to exercise refusal. Reopen the panel to inspect the retained report. For a second-engine reference, load only O and O₂ from Cantera 3.0.0 gri30.yaml into an ideal-gas phase, set TPX to the captured values and call equilibrate("TP"). The shipped independent calculation solves mass action in closed form. External Cantera/NASA CEA comparison, quota and desktop replay remain unmeasured.
