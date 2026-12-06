# Stage 069 — Export fabrication files for a board revision

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-069` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Handoff

Board fabrication in the Laboratory exports the accepted B43 revision to a new directory, then independently opens the exported IPC-D-356 electrical test records. The fabrication API accepts any validated source in the bounded profile. It supplies Gerber X2 top/bottom copper with net/pin attributes, matched mask openings, tented vias, the rectangular profile, plated XNC holes, IPC netlist, placement and a grouped bill of materials. Unsupported field sizes or micrometre rounding refuse the entire package. Geometry uses the board’s unmirrored top-view origin. Apertures are circular and rotations are counterclockwise quarter turns.

The source check pcb_export_roundtrip compares all design terminal nets against a separately parsed IPC file plus a known hole and Gerber net attribute. Native replay is workspace-069-fabrication. The independent IPC parser handles the emitted electrical subset. A third-party CAM preview and release for manufacture await reviewer verification. [Gerber X2](https://www.ucamco.com/en/gerber/demo-1)
