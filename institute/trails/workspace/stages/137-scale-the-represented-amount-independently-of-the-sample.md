# Stage 137 — Scale the represented amount independently of the sample

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-137` branch cut from origin/main.

## Builder handoff

Protein study now persists represented specimen equivalents separately from its simulated sample. The inspector shows model size, rendered profile, requested replicas and size-dependent worker budget.

**Review replay.** Run the bundled sample and retain the result. Increase represented amount and reopen it. Request one replica, run again and inspect the worker output and replica line. Undo counts, save and reopen. Existing saved replica selections retain their meanings.

**Verification and scope.** Count undo retains the last 32 edits during the open session. Represented amount is expressed in specimen equivalents. No local compilation or tests were run. See the branch workflow for execution evidence.
