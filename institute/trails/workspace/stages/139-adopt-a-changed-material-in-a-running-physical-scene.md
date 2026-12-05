# Stage 139 — Adopt a changed material in a running physical scene

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-139` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Implementation handoff

Open **Laboratory → Running material**. Revise the 2 kg moving body to 4 kg. Preserve momentum maps velocity using the actual engine mass, then the normal tick integrates it. Restart resets the authored pose and velocity; defer and pin retain mass and epoch. Deliver obsolete data after another revision and inspect the rejected decision, active revision, pose and epoch. The demonstration uses zero drag so momentum can be compared across the displayed ticks. Source and adoption commands replay through the M5 snapshot path. Its state hash includes queued material commands and active planar material decisions. Returning a body to the planar solver restores its adopted areal density.

The verified-by-source scope is a free unheld planar translating body. The backend rejects unsupported engines/states before replacing mass. Static collider adoption remains with stage 032. Contact properties, angular/spatial inertia changes, and physical performance observations are outside this implementation.

Local builds and tests were skipped as requested. The stage branch is ready for remote review.
