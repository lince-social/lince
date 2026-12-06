# Stage 183 — Measure a circuit’s AC response

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-183` branch from origin/main.

## Method selection

**m6-ac/1**. Complex modified nodal AC superposition around a named reference. Admit R, C, L, DC voltage/current sources and a fixed switch. A 1 V differential source excites a bounded logarithmic sweep. Refuse nonlinear active devices.

Independent reference. For R=1000 Ω and C=1 µF, the exact filter 1/(1+jωRC) at 0.1, 1 and 10 times the pole has magnitudes 0.9950371902, 0.7071067812, 0.0995037190 and phases −5.710593°, −45°, −84.289407°.

Admission and acceptance. 1–512 points, at most 32 complex unknowns, 0.001 Hz–1 GHz, magnitude tolerance 1e−7, phase tolerance 1e−5°; cancellation between frequencies.

Open Laboratory → AC response → Run sweep. The editable default produces the three rows above using the connected group's M6 LU. Compare the displayed maximum residual against the stated tolerances. Check diode refusal exercises the model boundary. Set the point count to 513 to exercise quota refusal. Cancel a running sweep to discard its rows. The native case is workspace-183-ac_sweep.case. These checks await CI and desktop replay.
