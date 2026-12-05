# Stage 075 — Let a device adapt its simulation cost

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-075` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Handoff

Simulation cost in the Laboratory controls the verified 074 RC pair. Each occurrence resolves required numerical-step observables, accuracy, pin, pressure hysteresis (55/85 percent), five-millisecond dwell and peak admission. The handoff reserves both backend slots during transfer, preserves the physical boundary and single writer, and pauses an affected request when the required fidelity cannot fit. The observer retains a scalar observation without allocating an evaluator. Offline restore validates model, writer and boundary before resuming. Transition history is bounded to 32 records.

The automatic_dwell_admission_and_offline_restore and native replays check chatter, authority, continuity and an upgrade refused for peak resources. This package demonstrates the native DC timer pair; full hosted transport, persistent offline packaging and performance measurements still require verification.

Save offline package now writes a private JSON artifact with exact model profile, revision, writer, physical state, pending event, observable policy, dwell boundary and bounded transition history. Reopen offline reads that artifact under a 64 KiB cap and verifies the admitted writer before reconstructing the solver. Weak-client observation uses the read-only snapshot path.
