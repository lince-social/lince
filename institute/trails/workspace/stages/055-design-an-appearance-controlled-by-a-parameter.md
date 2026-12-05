# Stage 055 — Design an appearance controlled by a parameter

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-055` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Codex implementation handoff

The editable hatch exposes normalized origin, radius and period, with preview, cancel, save and captured-time replay. Accepted parameters live in the hatch settings; time is evaluated by the Stage shader without a Content frame loop. Existing shader availability and reduced-motion controls apply. No local execution, GPU timing or frame-upload measurements were taken.
