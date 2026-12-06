# Stage 175 — Locate a body at a specified epoch

**Reserved for Codex.** This stage is coded by the Codex agent, not by the Claude swarm. Its card still marks it deferred until this specific method is selected and its reference data and limits are pinned; Codex records that selection, the reference and the limits in this note before claiming support. Build it on its own `stage-175` branch from origin/main.

## Selected method and reference

NAIF SPK type 2, Earth–Moon barycentre about SSB in J2000. Optional little-endian SPK type 2 file with target 3, center 0, frame 1. Query TDB in integer microseconds past J2000. Compare the simultaneous Horizons geometric vector at the three pinned epochs and expose model differences. Source https://ssd.jpl.nasa.gov/horizons/manual.html and https://naif.jpl.nasa.gov/pub/naif/toolkit_docs/C/req/spk.html

## Implementation handoff

Place **Planetary ephemeris** from the store. Run the default conditions, change one input, then cancel or give an out-of-range input. The last accepted receipt reopens with its method, source hash, inputs and resource measurements. Provide the optional NAIF de440s.bsp file (32,726,016 bytes; SHA-256 c1c7feeab882263fc493a9d5a5b2ddd71b54826cdf65d8d17a76126b260a49f2). The kernel stays outside the product and is opened only on Run. The worker compares all three pinned daily Horizons vectors from JD 2451545 through 2451547 at the same TDB epochs, ICRF axes, EMB relative to SSB. TAI conversion uses 32.184 s plus a two-term periodic correction; UTC, aberration and observer frames are outside coverage. NAIF data is used locally, with no redistribution of its binary. [NAIF kernel](https://naif.jpl.nasa.gov/pub/naif/generic_kernels/spk/planets/de440s.bsp) · [Horizons vectors](https://ssd.jpl.nasa.gov/horizons/manual.html).

Only source and Git were inspected locally. Numerical results, runtime measurements and the native replay await CI or reviewer execution.
