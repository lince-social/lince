# Stage 093 — Regenerate a scene while retaining authored changes

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-093` branch cut from origin/main.

## Codex handoff

Open **Review a regenerated scene** with previous generator, regenerated and edited workspace packs for the same root. Compare stable slots and their individual properties. Resolve a pose conflict with `{"<slot>.pose":"local"}`, adopt to a fresh workspace package, reopen offline and undo to the previous immutable package. The accepted output contains required lineage identifying retained authoring and inferred changes. A stale comparison requires a fresh review. No worker is needed for adoption or reopening.

This handles actual one-store documents and compatible assets. Conflicting external documents and concurrent binary asset changes require separately repinned revisions; direct generation from a worker is upstream. Regression source is in `crates/interface/src/generated_review.rs`. Local compilation and tests were deferred to CI.
