# Stage 059 — Make a dimensioned solid from a sketch

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-059` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Implementation handoff

Place **Dimensioned solid**. Constrain the rectangle, set extrusion and bore, optional rounded corners, open-top shell and homothetic loft. The live slider updates the centre section without starting a worker. Accept runs the versioned confined M8 evaluator. Closed-form volume and centroid are independent of the signed tetrahedral sum of the triangulated surface. Face classes survive dimension edits. A failed or superseded candidate cannot replace the accepted source and solid; both reopen together.

For the default 80 × 40 × 8 mm bracket with a 10 mm bore, compare against (3200 − 25π) × 8 mm³. Add a conflicting width, then return to 80 mm.

Scope is the bounded bracket family. The editor also opens a triangular FACETED_BREP in millimetres in a confined worker. Choose **Inspect and heal STEP** with a blank path to load the bundled 10 mm tetrahedron. The reference has one duplicate point displaced by 0.000001 mm, one expected weld and an enclosed volume of 1000/6 mm³. The reader checks oriented edge pairing and connectedness and rejects ambiguous welds. Its scope excludes curved B-reps and self-intersection certification.

Product-wide general constraint solving and the OCCT/truck/SolidCraft comparison remain outstanding. Those named kernels are absent from Cargo.lock; no unpinned kernel was introduced. No measured performance figures are claimed.

Local builds and tests were skipped as requested. The stage branch is ready for remote review.
