# Stage 164 — Measure a circuit’s layout parasitics

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-164` branch from origin/main.

## Selected method and reference

B43 copper route revision 1. Uniform rectangular top-copper track at DC, 20 °C, authored 35 µm thickness and resistivity 1.724e-8 Ω·m. Independent sheet-resistance comparison using the pinned fixture dimensions. The accepted range excludes vias, AC effects and bottom tracks.

## Implementation handoff

Place **Routed trace resistance** from the store. Run the default conditions, change one input, then cancel or give an out-of-range input. The last accepted receipt reopens with its method, source hash, inputs and resource measurements. Track 4 is the 5 mm × 0.30 mm TIMER segment. At 35 µm it contributes approximately 0.00821 Ω. Track 6 exercises the via refusal. The default comparison assumes a purely resistive series load at DC.

Only source and Git were inspected locally. Numerical results, runtime measurements and the native replay await CI or reviewer execution.
