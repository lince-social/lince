# `lince-world` — hand-off

The 3D world of the new interface core (package F) as **data and jobs**: the world model (objects,
materials, lights, rooms, models, terrain, splat clouds), the GPU layouts and the world shaders,
and the jobs the Stage runs at compose or on worker lanes (culling and detail, the splat cut and
its sort, terrain tiles, model and cloud import, camera collision, the H2 fixture). Pure: no Vulkan
objects, no threads. The Stage records every pass, owns the world layers, the faces in 3D, the
governor and the 3D cameras.

Design: `.agents/reports/interface-architecture/04c-rendering-core.md` C9 (with C2.3, C5, C7),
`02e` §10–11, `04d` §2 and §7, `05g` §10–15, `05af`, `05s` F1–F8. Decisions: [`DECISIONS.md`](DECISIONS.md)
(W-n). The crate-root docs in `src/lib.rs` say how the Stage drives each module.

**Owner: the 3D workstream (`world`)**, from 26 November: `crates/world/**`, and in `crates/stage`
`src/stage/spatial.rs`, `src/gpu/world.rs` and the spatial, splat and shadow shaders. The Stage's
other GPU files (`compose.rs`, `gpu/frame.rs`, `gpu/mod.rs`, the pipelines, `present/**`, `proof/**`)
are render's: any edit there is exact and agreed with render through `main` first. The Stage-side
state of package F is also recorded in `crates/stage/HANDOFF.md` (render's section) and the Stage's
`DECISIONS.md` (DR-12…DR-15, DR-21…DR-23, DR-43, and the 3D workstream's `DW-n`).

## State

| Area | Where | State |
| --- | --- | --- |
| Math, cells (64 units), cameras (reversed Z, infinite far), the left-handed frame | `math.rs`, `coords.rs`, `camera.rs` | built, tested (W-02…W-05) |
| GPU layouts with WGSL twins, reflected by test | `gpu.rs`, `tests/shaders.rs` | built, tested (W-10, W-12, W-15) |
| World shaders: opaque, ground, shadow, splats, flat splat tiles; pass descriptions for the Stage | `shaders/*.wgsl`, `shaders.rs` | built, validated at the Stage's capabilities, translated to SPIR-V by test |
| World model: objects, materials, lights, tables with dirty ranges, serials, the view block | `world.rs` | built, tested (W-11, W-14, W-20…W-23) |
| Mesh arena, detail chains (half-edge collapse), glTF/GLB import, BVHs | `mesh.rs`, `simplify.rs`, `model.rs`, `bvh.rs` | built, tested (W-50…W-52) |
| The world list: cull, detail per tier, triangles per tier, indexed indirect draws | `cull.rs` | built, tested, measured (W-24…W-26) |
| Shadow plans: light cameras, receiver matrices, caster lists, a map read where it was drawn | `shadow.rs` | built, tested (W-13, W-65); drawn by the Stage (DW-2), measured |
| Terrain: effects, tiles by demand, stitched levels, ground holes | `terrain.rs` | built, tested (W-30…W-34) |
| Splats: PLY and `.gcloud` import, octree with merged levels, 16-byte quantised splats, cut for a budget, radix sort, residency, flat height order | `splat/*`, `shaders/splat.wgsl` | built, tested, measured (W-40…W-49, W-63, W-64); drawn by the Stage in the `over` pass (DW-1), measured |
| Camera collision: slide, push-out, clear spot, picking rays | `collide.rs` | built, tested (W-53); not yet used by the Stage's camera |
| The H2 fixture and its 60 s fly-through | `fixture.rs` | built, tested (W-60…W-62) |
| A workspace's World from the saved scene's J-24 records: conversions, `WorldSync` (one change at a time; slabs from the Stage's rows; imports asked once; colliders) | `records.rs` | built, tested (W-67); on the Stage (DW-9), measured |

On the Stage (render's round 3, the 3D workstream's from 26 November): the opaque pass and the
ground into the world layer, WorldBlit, faces in 3D through the spatial ubershader, the spatial
governor, the GPU-aware latch, static colliders sent to Dynamics; from this round the splats'
`over` pass with OverBlit (DW-1) and the shadow maps (DW-2). H2 before splats and shadows: 99.5 %
on time, GPU p50 3.69 ms, p99 9.27 ms (25 November).

**H2 with splats and shadows** (26 November 06:31–06:40, **quiet**, load 4.7, headless 1920×1080 at
60 Hz, the design's whole scene with the 1.5 M-splat grove, three runs of the 58 s path each,
interleaved, measured runs in the CPU-weight-1000 scope, hang watcher armed: no hang; binary
`target/next-world/bins/stage-proof`, its tree beside it; results in
`target/next-world/measure/h2-splats-1126/`):

| H2 at 60 Hz | On time | Late (longest run) | GPU p50 / p95 / p99 / max ms | Stage CPU p50 ms |
| --- | --- | --- | --- | --- |
| splats, no shadows | 99.80 % [99.77–99.83] | 3 [3–4] (1) | 5.78 / 7.74 / 9.99 / 14.0 | 0.45 |
| splats and shadows | 99.86 % [99.71–99.94] | 2 [1–5] (2, once in one run) | 5.61 / 7.91 / 10.23 / 13.3 | 0.46 |

Tiers chosen (splats and shadows, run 1): 4 %, 8 %, 47 %, 31 %, 10 % of frames at tiers 0–4. The splat worker took 2.4–2.7 %
of a core; the late frames are the GPU's (a governor underestimate on a spike, 12–15.6 ms). While
the residency fills (the first second of the path, during the warm-up) the only late frame is the
first frame. A still view of the grove (lavapipe) held all the chunks its cut asked for after 10
frames of uploads (23.8 MB, 184,511 splats in 50 chunks at tier 0).

## Figures (24 November, `world-bench`, `fast` profile, one thread)

Three runs under the measuring lock; the owner's desktop in use, load 7.6–9.6, package 85–94 °C.
Median of the runs' medians (spread): the full table and conditions are in `DECISIONS.md`
"Measured".

| Job | Figure | Design target |
| --- | --- | --- |
| World list, 10,000 spheres, ~560 visible | 41.6 µs (40.0–45.7) | ≤ 60 µs (C9.2) |
| World list, H2 fly-through | 5.1 µs, p95 10.3 µs | — |
| Splat cut + sort, 150,000 budget of the 1.5 M cloud | 1.69 ms (1.68–2.05), p95 1.95 ms | 1.5–2.3 ms (`04d` §2.1) |
| Cloud import, 1.5 M splats, degree-3 colour | 2.30 s | background |
| Model import, 120 k triangles, with detail chain and BVH | 1.21 s | background |
| The whole H2 fixture | 7.5 s | — |

## Building, testing, measuring

Inside the development shell, through the shared guard (`07-workstreams.md` §3–4):

```
G=/home/user/git/lince-social/lince/.agents/reports/interface-architecture/tools/cargo-guarded.sh
nix develop .#interface -c env CARGO_TARGET_DIR=/home/user/git/lince-social/lince/target/next-world CARGO_BUILD_JOBS=2 $G world \
  test -p lince-world
```

(`crates/world/scripts/cargo.sh <cargo arguments>` is the same command.) `clippy -p lince-world
--all-targets` the same way. The Stage's side builds in the same target directory:
`test -p lince-stage --lib --test spatial_null --test spatial_gpu` (the `*_gpu` tests and every new
GPU path first on lavapipe: `crates/stage/scripts/lavapipe.sh test <binary>` under
`tools/run-guarded.sh world`; on the real GPU only with the kernel-log hang watcher, as
`crates/stage/scripts/measure.sh h2full` arms it).

Measuring the jobs: `cargo.sh build -p lince-world --bin world-bench --profile fast`, then
`crates/world/scripts/measure.sh <out dir>` (three runs under the lock, ambient conditions with
each). H2 on the Stage: `crates/stage/scripts/measure.sh <out dir> "h2full"` with a release
`stage-proof` (`BIN=`), summarised by `python3 crates/stage/scripts/summarize.py <out dir>`.

## Public API and neighbours

- **The Stage** (`crates/stage`, `stage/spatial.rs`, `gpu/world.rs`) is the only consumer of the
  GPU side: it translates `shaders::*` with its naga, makes the pipelines from `PassDesc`, uploads
  the tables (`World::objects`, `World::materials` `take_dirty`), the mesh arena
  (`Meshes::take_uploads`), splat chunks (`splat::resident::Residency::plan`), and records the
  passes. `lib.rs` lists the order.
- **Dynamics** receives the static geometry from the Stage (DR-43); `collide::Colliders` is the
  camera's own snapshot.
- **The Program** will save the typed scene fields (materials, lights, terrain effects, model and
  splat scale) in `crates/scene`; their field lists come from here (next steps).

## Next steps, in order (the 3D workstream's queue, 26 November)

0. **Round 3 (from 26 November 08:30):** H2's frameless vblanks found and fixed (DW-7, in render's
   clock: a flip handled after the next latch still gets that vblank while the frame fits; the
   coordinator's build slice at idle priority) and the flat pan's low-clock pairs addressed (DW-8),
   both measured (`crates/stage/HANDOFF.md`, 3D section). Item 3, agreed with the Program and
   approved: `records.rs` (W-67, e40e4c62) and the Stage's side (DW-9: `world_install`,
   `world_change`, `world_remove`, `spatial_camera`, `StageCtl::World`; 51e3b7f1, 7c283f84) are in
   and measured (install of a 300-card room 0.20 ms on the Stage thread); the Program
   (ab83cfa01e86ec05d) wires them (`set_flat` for its workspace switch, e1938aa0). The governor's
   shadow maps counted in `choose` (DW-10, measured: lower tiers, no fewer late frames — calibration
   next) and a cloud's flat image at its placement's stacking rank (DW-11, with render) are in.
1. Done this round: the splat pass on screen in H2 (DW-1) and shadows (DW-2), measured above.
2. The governor's tail in H2: the late frames are spikes the prediction missed (12–15.6 ms GPU at
   tiers 0–1); the shadow map's cost is added after the tier is chosen (DW-2), and the splat
   fragments of a close cloud are underestimated by the per-chunk cap. Fold the map into `choose`,
   calibrate U11 on this GPU. Added: a latch that finds the last frame still running steps down
   (DW-5); a flat frame carrying refresh tiles leads by them (DW-6: the zoom refresh's late frames
   gone). Before and after DW-5, H2's longest late run was 1 in all six runs: remeasure over more
   runs, and find the vblanks with no frame in the runs at 89–91 % (`crates/stage/HANDOFF.md`).
3. Done this round: the flat splat layer (DW-3: a cached top-down image per cloud and flat view,
   refreshed in tiles on the worker's cut; temporary: drawn above the grid, not yet at the
   placement's stacking rank — the follow-up goes through the encoder's Surface prim path with
   render); a resized spatial view gets a new layer (DW-4); the ground loses ties with floors in the
   canvas plane (W-66). Measured (`flat-splats`, quiet): first image 71 ms; a pan inside the region
   99.0–99.3 % on time, GPU p99 3.8 ms; after a zoom step the new image in 342–358 ms (15 tiles in
   6 frames), one late frame (`crates/stage/HANDOFF.md`).
4. Camera input with collision: fly keys and pointer look integrated at compose, swept against
   `Colliders` (`05g` §15).
5. Picking in 3D through the Stage's hit path; a face behind world geometry is rejected (`ray`).
6. F5 effects (user shaders as bounded slices, `05g` §16); the ground-hole window (binding 6)
   written from `terrain::Terrain::holes`, so valleys below z = 0 show.

## Known issues

- The ground-hole window (binding 6) is never written by the Stage yet, so the ground plane covers
  terrain below z = 0 (the H2 valley).
- Base-colour textures of glTF models are not decoded (W-50, interim).
- A tilted cloud in a flat view needs a sort per refresh (W-48, not built).

## For the Program: typed scene additions

Field lists for the scene's typed 3D content (sent to the coordinator on 26 November). They mirror
`lince_world`'s types (`world.rs` `Material` and `Light`, `terrain.rs` `Effect`; W-11, W-13, W-14,
W-33, W-51) with the product's ranges; the Program saves them in `crates/scene`, the Stage builds
the World from them.

**MaterialSpec** (≤ 64 per workspace)
- `lit: bool` = false
- `colour: [f32; 4]`, sRGB 0–1 with alpha = [0.4, 0.4, 0.45, 1]
- `texture: Plain | Grain | Tiles { grout: f32 0–0.5 } | Brushed | Asset(asset id)` = Plain (an
  asset ≤ 1,024 px, ≤ 16 per workspace)
- `pattern_colour: [f32; 4]`, sRGB, the marks of grain and tiles = [0, 0, 0, 0]
- `repeat: f32` 0.25–64 = 1 (both axes)
- `roughness: f32` 0.089–1 = 0.65
- `metallic: f32` 0–1 = 0
- `emissive: f32` 0–32, times the colour = 0
- `cast_shadows: bool` = true; `receive_shadows: bool` = true
- `cutout: bool` (alpha below ½ discarded) = false

**LightSpec** (≤ 8 per workspace, ≤ 2 with a shadow)
- `kind: Point | Spot { inner: f32, outer: f32 }` (radians, 0 < inner ≤ outer ≤ 1.5) `| Directional`
- `pos: [f64; 3]`, world units (point, spot)
- `dir: [f32; 3]` (directional, spot; normalised on load)
- `colour: [f32; 3]`, sRGB 0–1 = [1, 1, 1]
- `intensity: f32`: lumens for point and spot (= 8,000), lux for directional
- `range: f32` units 1–100,000 = 1,600 (point, spot)
- `shadow: Option<u32>`: map side 256 | 512 | 1024 = None
- `enabled: bool` = true
- Per workspace (or Room) beside the lights: `ambient: [f32; 3]` linear = [0.14, 0.15, 0.17];
  `exposure_ev100: f32` = 6 (W-14).

**TerrainEffectSpec** (≤ 4,096 tiles of 512 units per workspace)
- `name: String`; `enabled: bool` = true
- `centre: [f64; 2]`: the placement's canvas position
- `preset: Hill | Valley | Slope | Ring | Formula(String)` (the formula text compiled by the
  backend, W-34)
- `amplitude: f64`, |a| ≤ 100,000
- `radii: [f64; 2]` 32–100,000
- `rotation: f64`, radians
- `falloff: f64` 2–16

**Model and splat-cloud placements**
- `asset`: the 32-hex id; source in `<asset dir>/<id>/source.{gltf,glb,gcloud,ply}`
- `scale: f32`, units per metre, (0, 100,000] = 100 (W-51); multiplied by an Area's scale; goes
  into the instance's pose
- the 3D pose: position `[f64; 3]` and rotation (quaternion) in the world's axes (x east, y south,
  z up); files' Y-up axes are converted at import (W-42)
- for a cloud, optionally a drawn-splat budget override (`u32`, default 200,000 at tier 0, C9.4)
