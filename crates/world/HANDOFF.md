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
| Shadow plans: light cameras, receiver matrices, caster lists | `shadow.rs` | built, tested (W-13); **not yet drawn by the Stage** |
| Terrain: effects, tiles by demand, stitched levels, ground holes | `terrain.rs` | built, tested (W-30…W-34) |
| Splats: PLY and `.gcloud` import, octree with merged levels, 16-byte quantised splats, cut for a budget, radix sort, residency, flat height order | `splat/*` | built, tested, measured (W-40…W-49); **not yet drawn by the Stage** |
| Camera collision: slide, push-out, clear spot, picking rays | `collide.rs` | built, tested (W-53); not yet used by the Stage's camera |
| The H2 fixture and its 60 s fly-through | `fixture.rs` | built, tested (W-60…W-62) |

On the Stage (render's round 3, now the 3D workstream's): the opaque pass and the ground into the
world layer, WorldBlit, faces in 3D through the spatial ubershader, the spatial governor, the
GPU-aware latch, static colliders sent to Dynamics. H2 at 60 Hz: **99.5 % on time** (three runs of
the 60 s path, headless 1920×1080, the full scene **without splats or shadows**, GPU p50 3.69 ms,
p99 9.27 ms; `crates/stage/HANDOFF.md`).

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

1. The splat pass on screen in H2: the cut and sort on a worker, residency and the splat arena,
   the `over` pass at `s · over_scale` with the world depth test, OverBlit after the faces, the
   governor's splat terms (U11); H2 with splats measured at 60 Hz.
2. Shadows from `shadow.rs`: depth-only passes per stale map (at most one per frame while the
   camera moves), receivers in the view block; H2 with shadows measured.
3. The flat splat layer (C9.5): a cached top-down image per (cloud, flat view), refreshed in tiles.
4. Camera input with collision: fly keys and pointer look integrated at compose, swept against
   `Colliders` (`05g` §15).
5. Picking in 3D through the Stage's hit path; a face behind world geometry is rejected (`ray`).
6. A spatial layer remade when its view is resized.
7. The H2 floor proxy coplanar with the ground plane (z = 0); F5 effects; the typed scene field
   lists (MaterialSpec, LightSpec, TerrainEffectSpec, model and splat scale) for the Program.

## Known issues

- The room's floor proxy is coplanar with the ground plane at z = 0 and loses the depth fight in
  some views (item 7).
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
