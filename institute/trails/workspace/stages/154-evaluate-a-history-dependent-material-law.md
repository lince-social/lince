# Stage 154 — Evaluate a history-dependent material law

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-154` branch from origin/main.

## Selected method and reference, revision 1

Nonlinear spring and Maxwell branch in parallel. Stored energy is E·e²/2+B·e⁴/4+H·(e−z)²/2 and dz/dt=(e−z)/τ. Under a strain hold the branch strain decays exponentially. Independent reference NSM-154/1: e=0.05, E=1000 Pa, B=10000 Pa, H=400 Pa and τ=1 s give 71.25 Pa just after the step, 51.25+20/e Pa after 1 s. Compare the analytic hold solution, unloading and energy loss with a backward-Euler update resumed from a serialized history state.

Admitted domain: one uniform isothermal synthetic coupon, prescribed strain up to 0.1 and hold time up to 3 s; no spatial localization. The independent reference is an analytic synthetic fixture. The worker reports numerical error from each requested run. Local performance and validation measurements are pending.

## Implementation handoff

Open **Relaxation cycle** from the native store. Use `0.05 1` and 32 subdivisions for the default case. Read 71.25 Pa immediately after loading. The 1 s analytical hold stress is 58.6076 Pa. Compare the backward-Euler stress and hold energy loss at 16 and 64 subdivisions. At the intermediate checkpoint the solver serializes and restores both strains, then compares the retained history and energy with an uninterrupted solve. Append the printed JSON after a vertical bar to reuse the material history.

Each accepted result retains the method version, source revision, inputs and output on the placement. The confined worker admits 4–128 subdivisions, one core, 256 MiB, four tasks and 30 seconds. It reports measured elapsed time, input bytes and the kernel memory peak when available. For the desktop replay, cancel a running request and reopen the placement to check its last accepted result. Start three overlapping specialist jobs to exercise the two-lease cap.

The numerical values above are reference expectations. Local compilation, execution, desktop replay and timing were deferred to the merger’s CI and desktop review.
