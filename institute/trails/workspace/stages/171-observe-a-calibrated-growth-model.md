# Stage 171 — Observe a calibrated growth model

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-171` branch from origin/main.

## Selected method and acceptance bounds

Fit changes in log size of Sitka spruce in control and ozone conditions. Independent held-out trees, empirical interval and observed endpoint from the 1988 Sitka data. Trial days and log(height × diameter²) in source units. Predictions restricted to measured interval and two chamber treatments. One local CPU core, 128 MiB, four tasks and 40 s wall time. Input limit 512 KiB. Report limit 192 KiB. [Reference](https://stat.ethz.ch/R-manual/R-devel/library/MASS/html/Sitka.html)

## Implementation handoff

Place **Observe spruce growth** and run the default control tree 60 at day 227. The worker compares four withheld observations with a treatment-specific mean and an empirical 10th–90th percentile band. The first measured size fixes the baseline. Every tree with an ID divisible by five is excluded from fitting at all times. Ozone tree 5 provides the second treatment replay. Query day 200 to see an interpolated prediction with no observed point, then choose day 259 to exercise the coverage refusal. The saved study retains its input, dates, calibration and data hash separately from the authored appearance.

The data asset transcribes the 395 log sizes from the MASS/Rdatasets 1988 trial into 79 time series. The downloaded CSV had SHA-256 `1763b8e232f61046d0794fab01799dc3448f74a4d705ab4c8c66f8c5bb8bd1f3`. [CSV source](https://vincentarelbundock.github.io/Rdatasets/csv/MASS/Sitka.csv)

The scope is treatment-conditioned growth in this measured interval. Other species, doses, climates and extrapolation require calibration data. Source-level review only; builds, tests and runtime measurements are pending.
