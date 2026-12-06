# Stage 178 — Simulate a strand attached to a rig

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-178` branch from origin/main.

## Selected method and reference, revision 1

One taut synthetic strand with prescribed attachment points and small transverse deflections. Reference STR-178/1 is the tension-dominated string fundamental sin(πx/L) cos(πt√(T/μ)/L), pinned at both ends. Compare a position-space constraint integration against the reference and the discrete normal-mode frequency.

Admitted domain: one taut straight strand, fixed anchors; fixed bending stiffness in the separate linear rod comparison, no contacts or self collision and no haircut modification. The independent reference is an analytic synthetic fixture. The worker reports numerical error from each requested run. Local performance and validation measurements are pending.

## Implementation handoff

Open **Attached strand vibration** in the Store and run the default `rig-strand@1` fixture. Repeat at 32, 64 and 128 edges. Use 0.125 phase cycles for a nonzero reference ordinate. At the exact middle node the string reference for those inputs is 0.0000707107 m. The fixed endpoints remain at zero. The XPBD worker uses four alternating sweeps per step. The second comparison uses a tensioned rod with EI = 0.0001 TL²/π² and its own analytic fundamental frequency. The saved result names both anchor coordinates, edge count, time step, workspace bytes and both errors. The example covers one fixture strand. Linking arbitrary hairstyle geometry or animated rig joints is outside this revision.

The confined native worker requests one core, 256 MiB, four processes and 30 seconds. Successful runs report elapsed time, sealed input bytes and peak memory when available. For recovery replay, cancel a run and reopen the last successful result. Submit overlapping placements past the two-job shared allowance to exercise quota refusal. Sources are under `crates/laboratory/src` and the Store placement is under `crates/interface/src/driver`. Build, desktop replay, resource measurements and numerical tolerances await reviewer validation.
