# Stage 184 — Estimate noise over a frequency band

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-184` branch from origin/main.

## Method selection

**johnson-rc/1**. One-sided, classical equilibrium thermal voltage noise of one resistor with optional unloaded parallel capacitance, across the named terminals. Integrate power spectral density exactly over a finite positive-frequency band.

Independent reference. A 1 kΩ resistor at 300 K has 1.6567788e−17 V²/Hz and RMS 1.2871592e−7 V over 1 kHz. For a single RC pole the integral from DC to the pole is π/4 times the flat-band variance.

Admission and acceptance. 0–1 GHz, 1–2000 K, ≤512 displayed bins; relative reference tolerance 1e−5, no shot noise or correlated sources.

Laboratory → Thermal noise → Integrate band shows the source terminals, density rows, variance and RMS. Double bandwidth at C=0 increases RMS by √2. With C=1 µF, compare the 0–159.154943 Hz variance with π/4 times the flat result. Request 513 bins for refusal, or Cancel a running job. The native case is workspace-184-noise_band.case. No result has been observed locally.
