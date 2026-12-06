# Stage 181 — Estimate a supported muscle force

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-181` branch from origin/main.

## Selected method and reference, revision 1

One synthetic fixed-angle hinge, documented applied load, and two antagonistic tensile actuators at their optimal isometric length. Synthetic fixture IF-181/1 applies 10 N at 0.2 m, flexor arm 0.04 m and extensor arm 0.03 m. Torque balance gives 50 N when extensor is silent, or 80 N when extensor is 40 N. Return the feasible interval instead of identifying a unique force from net torque alone.

Admitted domain: planar static synthetic rig, bounded forces, positive moment arms, no clinical subjects, tendon wrapping or dynamic activation. The independent reference is an analytic synthetic fixture. The worker reports numerical error from each requested run. Local performance and validation measurements are pending.

## Implementation handoff

Open **Isometric cable force** and run the default `synthetic-hinge@1` fixture. The expected external moment is 2 N·m. The flexor range is 50–110 N and the extensor range is 0–80 N. Increase the load to 100 N to exercise the capacity refusal. Reopen the retained result, select **Share retained force ranges**, and read the published snapshot with the displayed loopback grant. The read-only feed carries the numerical ranges, placement and publication metadata. Actor inputs, raw retained text and the grant do not enter the result field. **Revoke observation** closes the capability. Each grant serves one snapshot and expires when its host controls close. Validation against an independently measured subject or dynamometer dataset remains open.

The confined native worker requests one core, 256 MiB, four processes and 30 seconds. Successful runs report elapsed time, sealed input bytes and peak memory when available. For recovery replay, cancel a run and reopen the last successful result. Submit overlapping placements past the two-job shared allowance to exercise quota refusal. Sources are under `crates/laboratory/src` and the Store placement is under `crates/interface/src/driver`. Build, desktop replay, resource measurements and numerical tolerances await reviewer validation.
