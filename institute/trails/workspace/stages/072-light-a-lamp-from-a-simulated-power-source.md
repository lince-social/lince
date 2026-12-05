# Stage 072 — Light a lamp from a simulated power source

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-072` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Handoff

The B44 Powered lamp panel advances the stage-070 sensor, 10 ms native M6 RC, sampled Schmitt gate, driver, supply, load and return. Pass the sensor, change the load, disconnect the supply or return, and inspect load volts, mA, watts, supply availability and the independent authored light. Each electrical occurrence owns its group. Sampling is 1 ms, with 3.0/1.5 V switching thresholds and a 0.25 W full-scale output law. The open contact uses 1 TΩ leakage. The light is a functional emission readout without an optical or thermal transducer model.

The native replay and supplied_lamp_reacts_to_gate_and_loses_current_on_open_return cover transition, independent electrical current and dark output. Native replay, timing and performance verification await review.
