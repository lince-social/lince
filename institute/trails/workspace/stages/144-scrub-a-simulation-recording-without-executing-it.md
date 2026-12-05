# Stage 144 — Scrub a simulation recording without executing it

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-144` branch cut from origin/main.

## Implementation handoff

The Laboratory Motion replay records a selected dynamics body crossing an Area. Scrub, play, pause, compare with the retained live pose, export a private temporary JSON file and reopen it. Pose commands apply to a detached observation vector, starting at the nearest stride-eight checkpoint. A missing checkpoint makes the interval unavailable until the next snapshot. Readout includes simulated time, encoded bytes, bytes per body-second and the number of delta commands stepped.

The replay scrub_restores_only_inert_poses_and_never_replays_a_live_command checks backward seeks, coverage gaps and unchanged world state. The native case drives the controls. The bounded format carries orientations as well as positions. Articulated-joint recording from 143 and the full authorized artifact publication workflow remain pending on this base.
