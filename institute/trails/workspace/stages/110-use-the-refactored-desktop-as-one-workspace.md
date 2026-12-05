# Stage 110 — Use the refactored desktop as one workspace

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-110` branch cut from origin/main.

## Codex implementation handoff

Run cargo xtask workspace acceptance <matrix.json>. The matrix contains session (a file reference) and workflows (workflow, owner, evidence reference). Every reference contains repo-relative path and lowercase sha256. Session JSON contains profile, budget reference, memory_peak in bytes, postings, occurrences and scales. The budget JSON supplies profile, memory_limit and max_slowdown by workflow. Each evidence JSON supplies profile, contracts and fixtures (file-reference lists), assertions (name, owner, passed), and cold_ns, warm_ns and mixed_ns. The gate checks all 15.W01–15.W10, SHA-256 freshness, measured ratios, session high-water and declared stress counts. It prints findings by owner and exits unsuccessfully on any open row. No mixed or cold/warm session, editor/visitor or offline runs were performed locally; no performance claims or passing populated matrix are supplied.
