# Stage 116 — Find a wiring discrepancy on a prototype

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Build it on its own `stage-116` branch from origin/main, or from the branch of the earlier stage it depends on in the same strip (see the list in Workspace-Development.md §7, "Who builds which stage").

## Handoff

Physical prototype now compares the live 115 assembly with its intended schematic. Seat U1 and U2, inspect SIGNAL’s open and probe the named terminal, contact, footprint pad and board coordinates. Connect bb.A1 to socket.post1 to restore continuity. Reconnecting to the wrong socket post recreates the open and identifies the incidental contact. The comparator groups splits, shorts and contacts involving unassigned pins, refuses unauthorized reads, and fences stale source/prototype revisions. The comparison itself cannot edit either design.

The native case workspace-116-wiring runs through the existing editable prototype. named_open_and_unexpected_pad_locate_the_contact covers denied access, stale findings, restored wiring and a displaced endpoint. Local compilation and execution were deferred.
