# Stage 157 — Evaluate a civil ground-response case

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-157` branch from origin/main.

## Selected method and reference, revision 1

Single-drained 1-D Terzaghi consolidation of a uniform saturated layer under a step surcharge. Independent reference CONS-157/1 uses the separated Fourier solution U=1−Σ8 exp[−(2m+1)²π²Tv/4]/[(2m+1)²π²]. Tv=0.2 gives approximately 50.4% average consolidation.

Admitted domain: one surveyed section, uniform layer and instantaneous load, synthetic parameters only; no lateral soil transport or design capacity. The independent reference is an analytic synthetic fixture. The worker reports numerical error from each requested run. Local performance and validation measurements are pending.

## Implementation handoff

Open **Corridor settlement** from the native store. Use `20 2 50 0.5 0.2 0.1` and 32 subdivisions for the default case. In the corridor form, choose station 20 m in the default survey, accept the corridor and select **Study accepted corridor section**. The independent default settlement is about 25.2 mm. The linked result records survey elevation and uncertainty and reopens with the same accepted geometry. Accept station 60 m to exercise the survey gap. Enter `?` for a soil property to refuse an unknown observation. Compressibility uncertainty is supplied by the user. Survey height uncertainty is reported separately.

Each accepted result retains the method version, source revision, inputs and output on the placement. The confined worker admits 4–128 subdivisions, one core, 256 MiB, four tasks and 30 seconds. It reports measured elapsed time, input bytes and the kernel memory peak when available. For the desktop replay, cancel a running request and reopen the placement to check its last accepted result. Start three overlapping specialist jobs to exercise the two-lease cap.

The numerical values above are reference expectations. Local compilation, execution, desktop replay and timing were deferred to the merger’s CI and desktop review.
