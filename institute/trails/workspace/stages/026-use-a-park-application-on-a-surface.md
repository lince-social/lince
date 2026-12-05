# Stage 026 — Use a Park application on a surface

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-026` branch cut from origin/main.

## Codex implementation handoff

The Park Stage now derives Wayland buffer scale from placement and camera zoom across visible outputs. Frame callbacks remain queued while only a covered, distant or back-facing panel shows the client. The existing compositor owns local focus, popup events and surface-tree scale delivery. The null-output replay in crates/stage/tests/outputs_null.rs checks a twofold zoom at fractional output scale. Local builds and runtime measurements were deferred to CI. Remote participant pixel and input grants, damage-only mip generation and an end-to-end spatial panel capture remain outstanding.

## Codex implementation handoff

GitHub run 47531403839 reached the null Stage replay but timed out waiting for 360/120 after a 2× zoom. The compositor previously reported projected scale only after a draw-list rebuild. It now updates the preferred scale on each changed flat-view zoom even when the visible set stays constant or bypasses draw-list building. The original exact 360/120 assertion remains in place; the new CI run is pending.
