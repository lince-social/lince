# Stage 186 — Pass a saved audio signal through a circuit

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-186` branch from origin/main.

## Method selection

**audio-rc-zoh/1**. Offline mono signed PCM16 WAVE, voltage scale 1 V full scale; a precomputed exact zero-order-hold RC low-pass updates per sample and retains capacitor voltage across blocks.

Independent reference. Choose a half-life of one sample. Unit step outputs 0.5, 0.75, 0.875, 0.9375 V. The first unit impulse decays as 0.5, 0.25, 0.125, 0.0625 V. PCM round-trip tolerance one LSB.

Admission and acceptance. 8–96 kHz; ≤10 s, mono PCM, fixed coefficients, ≤1024 frames per block; reject clipped/invalid input formats and cancel between blocks.

Laboratory → Saved audio circuit → Filter WAV. The reference is a half-scale impulse, so the first expected PCM codes are 8192, 4096, 2048 and 1024 at 48 kHz, with first output one hold interval after initial zero. Replace the first line with a local WAV path to use other input. The second line can name a new output; a blank line chooses a unique temporary WAV. The adjacent saved experiment embeds its PCM revision and RC values. Reopen input uses that record and writes a fresh WAV. Cancel between blocks. The native case workspace-186-offline_circuit.case awaits replay.
