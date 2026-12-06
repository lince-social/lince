# Stage 190 — Inspect a bounded RF circuit response

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-190` branch from origin/main.

## Method selection

**two-port-series/1**. Lumped linear series R–L two-port, differential through connection, calibrated real equal reference impedances. Excite one port with the other matched and report complex S parameters at the terminal planes.

Independent reference. For 50 Ω ports, series 50 Ω and 1 µH at f=50/(2π·10⁻⁶) Hz, S21=0.6−0.2j and S11=0.4+0.2j. Reciprocity and symmetry give S12=S21 and S22=S11.

Admission and acceptance. 1 kHz–100 MHz, ≤512 points, 1e−7 complex error; exclude radiation, electrically long structures, unequal calibration planes and active devices.

Laboratory → RF network → Measure two-port drives both matched M6 fixtures independently and displays all four complex coefficients, solve count, maximum analytic error and elapsed time. The initial input reproduces the pinned row. Sweep 513 points for quota refusal. A sweep outside the stated band is refused. Cancellation discards the active result. The native case is workspace-190-rf_ports.case. Numerical and desktop replay await CI.
