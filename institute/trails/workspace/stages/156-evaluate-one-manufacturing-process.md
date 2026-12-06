# Stage 156 — Evaluate one manufacturing process

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-156` branch from origin/main.

## Selected method and reference, revision 1

Frictionless uniaxial compression of a flat fabricated coupon with the NSM-154/1 nonlinear spring and Maxwell material. Independent reference PRESS-156/1: for a 10 mm coupon at strain −0.05 for 1 s, the exact history z=−0.05(1−exp(−1)) fixes free recovery from E·e+B·e³+H·(e−z)=0.

Admitted domain: isothermal rectangular flat blank, prescribed parallel platens, maximum 10% shortening; no tooling contact, plastic set or industrial prediction. The independent reference is an analytic synthetic fixture. The worker reports numerical error from each requested run. Local performance and validation measurements are pending.

## Implementation handoff

Open **Press and release a coupon** from the native store. Use `10 20 35 0.05 1` and 32 subdivisions for the default case. For the design-linked path, open **Manufacturing drawing**, accept a dimensioned edge, then select **Press coupon along accepted edge**. The worker uses its nominal length, the chosen thickness and width, and the prescribed strain, duration and prior viscous strain. The result names the source feature revision and returns the free height, its independent reference and the final viscous strain. Reopen the drawing to see the result on its original revision. Editing its accepted geometry invalidates the saved link. Only the longitudinal dimension comes from the drawing.

Each accepted result retains the method version, source revision, inputs and output on the placement. The confined worker admits 4–128 subdivisions, one core, 256 MiB, four tasks and 30 seconds. It reports measured elapsed time, input bytes and the kernel memory peak when available. For the desktop replay, cancel a running request and reopen the placement to check its last accepted result. Start three overlapping specialist jobs to exercise the two-lease cap.

The numerical values above are reference expectations. Local compilation, execution, desktop replay and timing were deferred to the merger’s CI and desktop review.
