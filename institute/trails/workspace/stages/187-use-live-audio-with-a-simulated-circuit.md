# Stage 187 — Use live audio with a simulated circuit

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-187` branch from origin/main.

## Method selection

**audio-rc-live/1**. Use the offline block transfer only after its numerical reference preflight; require explicit grants and admission for the microphone and output. A rate mismatch is refused, bounded queues drop late input.

Independent reference. Before the device opens, the same zero-order-hold kernel must reproduce the stage-186 half-life reference within 1e−10. A zero-input stream after reset produces zero.

Admission and acceptance. 8–96 kHz, fixed block/depth bounds, measured latency is software queue delay. Hardware loopback evidence awaits permission on the target device.

## Handoff

The laboratory's “Check offline transfer” verifies the stage-186 filter before any device admission. “Grant microphone and output for 5 s” permits a single run. “Pause and revoke” stops it and drops both handles. Live admission is 48 kHz mono capture, stereo 48 kHz mixer, 256 frames per processing block and 1024 queued frames per direction. Backlogged blocks advance the filter and discard their late output. The summary reports peak software queue delay, lost capture, discarded output and starved frames. A different capture rate, failed device or unconfirmed output returns a diagnostic. Replay the desktop case workspace-187-live_circuit, then grant hardware explicitly to measure latency and release. Hardware and CI acceptance remain pending.
