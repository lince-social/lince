# Stage 100 — Unfold a sheet-metal part

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-100` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Implementation handoff

Place **Sheet-metal pattern** and unfold the supplied strip. Each of its two 90° bends adds π(4+0.4×2)/2 mm. The blank is 125.07964 × 40 mm. Refold reconstructs the 30, 50 and 30 mm tangent lengths from the flat line stations, returning a neutral-surface section with 5° maximum angular spacing and stable CAD-history face correspondence. Try a 180° hem and reopen the accepted pattern after refusal.

The supported profile is a constant-width strip with parallel cylindrical bends, one K factor and authored tangent lengths. It excludes forming physics, corner relief, intersection checks for complex folded arrangements and intersecting bend axes.

Local builds and tests were skipped as requested. The stage branch is ready for remote review.
