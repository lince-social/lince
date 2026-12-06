# Stage 180 — Predict motion for a specified articulated model

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-180` branch from origin/main.

## Selected method and reference, revision 1

A single synthetic pin joint under linear torsional stiffness with known inertia and initial angle at rest. Independent FW-180/1 is θ(t)=θ0 cos(t√(k/I)), with θdot=−θ0√(k/I)sin(t√(k/I)). Compare velocity-Verlet motion and kinetic/elastic energy.

Admitted domain: single rotational freedom, ideal spring and no gravity/contact; no subject measurements. The independent reference is an analytic synthetic fixture. The worker reports numerical error from each requested run. Local performance and validation measurements are pending.

## Implementation handoff

Open **Forward hinge motion**, retain the default `synthetic-hinge@1` inputs, and run at 32 then 64 subdivisions per cycle. At the default quarter-period the reference angle is zero and angular velocity is approximately −1.26491 rad/s. Compare the sampled angles, maximum angle and speed errors, energy change and the two frequency derivatives. The rotation axis is the synthetic hinge’s local z axis. The result and original inputs persist per placement. Import of an authored joint hierarchy and validation against a measured rig trajectory remain open.

The confined native worker requests one core, 256 MiB, four processes and 30 seconds. Successful runs report elapsed time, sealed input bytes and peak memory when available. For recovery replay, cancel a run and reopen the last successful result. Submit overlapping placements past the two-job shared allowance to exercise quota refusal. Sources are under `crates/laboratory/src` and the Store placement is under `crates/interface/src/driver`. Build, desktop replay, resource measurements and numerical tolerances await reviewer validation.
