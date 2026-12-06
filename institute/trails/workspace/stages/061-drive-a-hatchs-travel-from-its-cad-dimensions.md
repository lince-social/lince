# Stage 061 — Drive a hatch’s travel from its CAD dimensions

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-061` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Implementation handoff

Place **CAD-bound hatch**. Preview 90 cm and commit. The four 40 mm-deep frame prisms, travel and detector interval use the same 900 mm opening. Open, close and detect at 901 mm; the retained construction revision and frame remain constant while pose and action count change. A shrinking preview cannot replace a live pose outside its travel. Removing the named binding refuses motion; undo restores it. Saved placements retain independent source, preview and motion state.

The bounded OA hatch uses a local length frame and rectangular construction. General expressions, federated edit permissions, frame rotations and continuous motor forces are outside the demonstrated path.

Local builds and tests were skipped as requested. The stage branch is ready for remote review.
