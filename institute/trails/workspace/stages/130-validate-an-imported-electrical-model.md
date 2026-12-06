# Stage 130 — Validate an imported electrical model

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-130` branch cut from origin/main.

## Implementation handoff

The native Laboratory runs the catalogue’s OPA2-DIP8 rev 2 unloaded DC experiment through a confined sealed-input worker. The evaluator admits the exact licensed 113 model and reads its two E sources plus the symbol’s Sim.Pins mapping. The two inputs should produce 2 V and −1 V. Swapping package pins 2 and 3 reverses the first output. Run Validate OPA2-DIP8 to restore the catalogue map. A refusal to confine the job remains visible.

The repaired_pins_match_independent_dc_values replay checks both outputs and revision refusal. These are analytic DC controls. The native passive dialect has no VCVS stamp, so a second native VCVS solve and prototype cross-probing remain open. CI verification pending.
