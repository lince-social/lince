# Stage 131 — Decode a firmware bus transaction

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-131` branch cut from origin/main.

## Implementation handoff

Bus trace in the native Laboratory captures the two settled open-drain circuit receivers at kernel timestamps. A START triggers bounded retention. Inspect the seven-bit address, direction, ACK or NACK and bytes, or display the exported two-channel VCD. Select 0x48, a wrong address or remove the SDA pull-up. The source replay expects a write to 0x48 carrying 0xa5 and a NACK at 0x49. No MCU provider was present on the base revision, so this fixture drives the actual electrical lines with pinned stimulus. Firmware production of the stream and file reopening remain pending.

Export VCD writes a private, uniquely named file. Reopen VCD validates the two signal declarations, nanosecond clock, file and edge limits, channel completeness and monotonic timestamps, then decodes the read-only archive. The archive replay preserves equal-time edges and explicit truncation and rejects an incomplete channel pair.
