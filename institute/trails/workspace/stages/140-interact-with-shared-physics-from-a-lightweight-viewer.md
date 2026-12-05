# Stage 140 — Interact with shared physics from a lightweight viewer

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-140` branch cut from origin/main.

## Implementation handoff

Shared Area in the Laboratory separates a fenced Dynamics host from a viewer that retains a single timestamped observation and owns no physics. Inputs cross a real Area at the next physical step. Repeated requests return their prior acknowledgement, rejected conflicting or out-of-order inputs leave the domain unchanged, and restarting authority fences old epochs. Offline viewers retain their last observation and explicitly reconnect. The local session admits at most 64 participants.

The native case workspace-140-shared_area and stale_and_duplicate_requests_never_repeat_an_area_action exercise replay, grants, host loss and old epochs. The interaction runs as a local session with the same command and observation boundary. Remote transport, grant negotiation and authority migration across hosts remain integration work. CI pending.
