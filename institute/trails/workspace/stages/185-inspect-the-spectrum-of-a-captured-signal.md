# Stage 185 — Inspect the spectrum of a captured signal

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-185` branch from origin/main.

## Method selection

**spectrum-radix2/1**. Real uniformly sampled finite record, radix-2 FFT, periodic Hann or rectangular window and one-sided peak amplitude with coherent gain correction. Retain channel, sampling and time provenance.

Independent reference. N=1024, Fs=8000 Hz, 0.75 V peak sinusoid at 500 Hz has amplitude 0.75 V at bin 64. A 4500 Hz tone aliases to bin 448. Periodic Hann spreads a bin-centred tone into its two adjacent bins at half the peak.

Admission and acceptance. Power-of-two lengths 8–65536, finite samples, relative amplitude tolerance 1e−8; cancellable per FFT stage.

Laboratory → Capture spectrum → Rectangular FFT samples the editable voltage source through the instruments bench; bin 64 should read 500 Hz and 0.75 V peak. Select Periodic Hann FFT and inspect neighboring bins. Enter 4500 Hz for bin 448 via aliasing. The channel API also accepts other completed uniformly sampled scope captures. Reject 65537 samples; Cancel interrupts acquisition or transformation. Desktop case workspace-185-capture_fft.case awaits CI replay.
