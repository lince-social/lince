# Stage 086 — Download a chosen city region for offline use

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-086` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Codex handoff

Use the existing map Region acquisition in its native Navigation controls. Select a bounded real-city definition, configured source and writable output folder. Cancellation or process interruption preserves BLAKE3-verified tile checkpoints bound to the region, source settings and destination. Retry using the same choices; only missing/damaged tiles require acquisition. Final publication renames a completed directory, which remains an offline pin outside the evictable cache. Coverage metadata includes compact conservative cube-face cell ranges and unknown source tiles. The native cost card reports encoded bytes per square kilometre per zoom, using spherical area including wrapped longitude.

The current upstream provider addresses downloads as Web Mercator XYZ, so the persisted cube covering is a conservative selection index, not the remote address format. Transfer resumes at verified tile boundaries. No real network capture, compilation or tests were run locally.
