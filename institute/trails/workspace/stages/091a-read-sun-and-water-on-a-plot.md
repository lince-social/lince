# 091a · Read sun and water on a plot

The CPU implementation is in `crates/world/src/site/` at revision `250e907d9`. The public entry points are `sun_direction`, `SunHours::compute`, `SunHours::set_proxy` and `Water::derive`. Supply one local grid with square metre-scaled cells, indexed east then north from the southwest corner.

## Layers and accuracy

Sun hours count illuminated midpoint samples over the requested UTC interval. One daylight sample sweeps each cell once. Parallel digital horizon rays follow the horizontal sun direction to within half a cell of their respective ideal path. The sample spacing sets temporal resolution. A fixed half-hour step can miss a shorter shadow event. Moving a rectangular building visits the projections of its old and new roofs. Only newly shadowed or exposed receivers change their counts after checking overlap with other buildings. Reading the cached layer starts no jobs.

The direction function uses secular Earth orbit elements and Earth rotation. JPL gives nominal heliocentric longitude and latitude errors of 20 and 8 arcseconds for its 1800–2050 Earth/Moon barycentre fit. Those numbers describe the orbital inputs. The local model also approximates equinox precession, treats UTC as UT1, and omits lunar displacement, atmospheric refraction and nutation. The local direction error has not been measured across epochs. [JPL orbital elements and accuracy](https://ssd.jpl.nasa.gov/planets/approx_pos.html)

Priority flooding from the open edges fills depressions to the lowest spill. Water follows steepest D8 descent with diagonal distances accounted for. On flats it follows the discovery parent toward the spill. Reverse flood order sums contributing cell counts. The layer provides downstream indices, accumulation, thresholded channel cells and depression depths in metres. It assumes uniform rainfall and no infiltration.

The worker accepts at most 4,194,304 cells, 32,768 time steps and 2³¹ cell-samples. A 512 × 512 plot admits a day or a 92-day season at 48 samples/day. For the season the terrain visibility cache uses at most 138 MiB before skipping night samples. Building updates use temporary projected-cell sets per sample. Throughput depends on terrain dimensions, sampling and the number of overlapping buildings.

## B55 replay for CI

Run from the repository root with the usual scratch HOME and XDG directories.

```sh
CARGO_TARGET_DIR="$PWD/target" cargo test --locked -p lince-world --test site_b55 -- --nocapture
```

| Case | Expected observation |
| --- | --- |
| Noon, 20 March 2024, 45° N, 1.8° E | The shadow of a 20 m wall on a 10% north-rising plane matches the analytic intersection to one cell. |
| Daily hours and a moved building | A subset of the 512 × 512 cells changes. The result equals a fresh computation. Moving to identical bounds changes zero cells and duplicate overlapping roofs preserve the shadow. |
| Synthetic valley | Along the valley line every interior cell drains to its southern neighbour. All 262,144 cells contribute to one outlet. |
| Additional cases | A depression fills to its spill, a terrain ridge shades its lee, a polar month gives 720 or zero sun hours, and an oversized request returns an admission error. |

Evidence source is `crates/world/tests/site_b55.rs`. Rustfmt parsed the new source and Git's staged whitespace check passed. Runtime outcomes and worker timing are pending CI. The day fixture prints elapsed time for 48 samples. The stage Record gives no numeric worker-time threshold.

The change supplies the CPU operators for DWC.8 and the solar calculation used by D05.12. The place-layer persistence, globe lighting, worker scheduling and Laboratory showcase still need the geographic and interface providers. B55 exercises the operator API directly.
