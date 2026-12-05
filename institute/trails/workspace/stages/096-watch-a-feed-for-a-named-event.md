# Stage 096 — Watch a feed for a named event

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-096` branch cut from origin/main.

## Codex handoff

**Watch for a named event** accepts an offline recording JSON array of `camera`, `domain`, `ms`, `image` records (image names resolve beside the recording). Select the target and optional required views, typed predicate, destination, cadence, model and confirmation cap. Replay, stop, then replay to verify refusal before decode. An optional model name reads its recorded confidence from each candidate's `confirmations` map. Incomparable clocks and missing/skewed views remain explicit.

The AV service accepts real shared camera taps, normalizes downsampled luma, finds connected components and tracks overlaps with a position/velocity filter. It admits costly confirmation only on a rising predicate and under budget. The native replay uses detector or recorded confirmations. Live Fiote model dispatch, a native camera start/stop binding and external event delivery remain open. The hour replay source is in `crates/av/src/vision_watch.rs`; no local build/test was run.
