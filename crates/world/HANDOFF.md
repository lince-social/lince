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
`src/stage/spatial.rs` and `src/stage/spatial/`, `src/gpu/world.rs` and `src/gpu/world/`,
`src/proof/flat_splats.rs` and `src/proof/h2_fly.rs`, `tests/world_gpu.rs`, `tests/spatial_*`, and
the spatial, splat and shadow shaders. The Stage's
other GPU files (`compose.rs`, `gpu/frame.rs`, `gpu/mod.rs`, the pipelines, `present/**`, `proof/**`)
are render's: any edit there is exact and agreed with render through `main` first. The Stage-side
state of package F is also recorded in `crates/stage/HANDOFF.md` (render's section) and the Stage's
`DECISIONS.md` (DR-12…DR-15, DR-21…DR-23, DR-43, and the 3D workstream's `DW-n`).

## Made by the Program under main's one-off (28 November, while the 3D workstream is paused)

- **`WorldSync::material_slot(material) -> Option<u16>`** (`records.rs`, beside `placements()`):
  the World's slot of a material by its record's pid, read-only. For F5's albedo rule (the
  Program's P-85): an effect shown as the material a card's placement names. A removed material's
  slot goes to the next material (`free_materials`), so a caller that keeps a slot asks again
  after every change of the records; the Program does, and remembers the pid with the slot.

## Made by Dynamics under main's one-off (27 November, while the 3D workstream is paused)

- **A model's physics level follows its instance's scale** (DW-16 as meant: the coarsest level
  within 2 world units). `ModelAsset::from_parts` chose the level at a fixed `PHYSICS_ERROR_M` =
  0.02 mesh units, right only for meshes in metres placed at 100 units a metre: the H2 fixture's
  models, built in world units at scale 1, gave physics their finest level (298,394 triangles; in
  Dynamics' H2 room about 180,000 card-triangle tests a step at the worst steps, and every fast card
  swept against them). Now `MeshData::physics_level(scale)` takes the coarsest level whose error ×
  scale ≤ `mesh::PHYSICS_ERROR` (2 units), `MeshData::level_arcs(k)` builds a level's arcs
  (`collision_arcs` is unchanged), and `ModelMesh::collision_for(scale)` gives the arcs for an
  instance's scale, made once per level and shared by the asset's clones (`ModelMesh::collision`
  stays the records' default scale's level, made at import: DW-15). `WorldSync::model_collision`
  gives each entered mesh the level its largest instance scale asks for (spec scale × Area scale;
  its instances share the mesh). Tests: `model::a_models_physics_level_is_chosen_in_world_units_
  after_its_instances_scale` (one sphere in world units at scale 1, one in metres at scale 100: the
  same level), `records::a_models_collision_follows_its_largest_instance_scale`.
- Left for the 3D workstream: the Stage's `StaticSet::seed_mesh` keeps the first arcs seeded per
  mesh, so a later, larger instance scale takes its finer level only once the mesh leaves and comes
  back; the H2 proof's statics (no records) are built from the finest level by the sync itself —
  seeding them with `collision_for(1.0)` would give them DW-16's level.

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
| Camera collision: slide (and whether it ended clear), push-out, clear spot, picking rays that name the model they meet | `collide.rs` | built, tested (W-53, W-72); the Stage's camera controller (DW-18) and picking in 3D (DW-19) use it |
| The H2 fixture and its 60 s fly-through | `fixture.rs` | built, tested (W-60…W-62) |
| A workspace's World from the saved scene's J-24 records: conversions, `WorldSync` (one change at a time; slabs from the Stage's rows; imports asked once; colliders) | `records.rs` | built, tested (W-67); on the Stage (DW-9), measured |
| A model leaves the World with its last instance (meshes released, material slots reused) | `records.rs`, `model.rs` (`enter_with`) | built, tested (W-68; the Stage's DW-13) |
| A field change re-tiles only the tiles a changed effect reaches (`changed_tiles`, `Terrain::set_field`/`accepts`/`replace`) | `terrain.rs` | built, tested (W-69; the Stage's DW-14) |
| The mesh arena never reallocates (`mesh::Arena`: chunks of doubling capacity); colliders' arcs made where meshes are made (`MeshData::collision_arcs` at a physics level, `Tile::heights` as an `Arc`, `terrain::tile_heights`) | `mesh.rs`, `model.rs`, `terrain.rs` | built, tested (the Stage's DW-15, DW-16) |
| Unbuilt tiles culled by the most their effects can reach (`Terrain` bounds; `loose_bounds` for before-and-after) | `terrain.rs` | built, measured (W-71) |
| Model colliders tagged with their placement's pid (`WorldSync::colliders`); `WorldSync::models_pending` (no flight into a model not yet solid); `terrain::STITCHED_INDICES_MAX` (a records World's buffers sized at once, the Stage's DW-20) | `collide.rs`, `records.rs`, `terrain.rs` | built, tested (W-72) |
| A tree over the colliders' boxes from 32 boxes (picking and the camera in dense rooms) | `collide.rs` | built, tested against a scan, measured (W-73) |
| The mesh arena holds ranges of what an import or a tile made, without copying it (`ModelMesh::data` an `Arc<MeshData>`, `Meshes::add_shared`, `add_terrain_shared`; the stitched index sets built once per process, `terrain::stitched_index_sets_shared`) | `mesh.rs`, `model.rs`, `terrain.rs` | built, tested, measured (W-74) |
| What the Stage reads for flat views and two views: `WorldSync::cloud_placements`; a window of ground holes per spatial view (`gpu::HOLE_SLOTS`, the view block's `holes.z` its slot) | `records.rs`, `gpu.rs`, `shaders/world.wgsl` | built, tested (W-75; the Stage's DW-23, DW-24) |
| F5's check before a user's shader may run: naga parse and validation, the subset, `shade`/`deform` signatures, the expression bound ≤ 4,096, diagnostics with lines; a tile's area for a 2 ms worst case | `effect.rs` | built, tested (W-76); the Stage's slices next |
| F5's tile program: the engine's entry points around a checked `shade` (a full-image triangle, the scissor keeping a tile; `shade` at the pixel's centre, NaN to 0, clamped, premultiplied), the tile's inputs as 16 bytes of immediates (`EffectTileGpu` / `LinceTile`), the engine's names reported | `effect.rs`, `tests/shaders.rs` | built, tested, translated to SPIR-V with the Stage's options (W-77, 2ee5b8ff); volume refused until its march exists |
| What the Stage's slices read of a program: `effect::Program` (WGSL, bound, `uses_time` from the validator's reference count of `shade`'s `t`: a still program is drawn once); tiles in rows (`tile_side`, `tile_at`, `tile_count`) | `effect.rs` | built, tested (W-78, 043f6365); the Stage's F5 (DW-28) runs it |
| A slice's worst case: `TileCost` — U13 per operation and pixel, a pixel's own cost, a tile's, an image's in a slice — at a device's lowest clock; `INTEL_TGL_GT2` calibrated (65 µs, 3 µs, 0.85 ns, 1.05 × 10⁻² ns), `UNCALIBRATED` half again; `tile_px` keeps a lone tile's slice within 2 ms | `effect.rs` | built, tested (W-79, e6b5b6a6); calibrated by the Stage's DW-29 |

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

## Next steps, in order (the 3D workstream's queue, round 8, 26 November night)

The Stage-side queue is in `crates/stage/HANDOFF.md` (3D section, "Next steps"). For this crate:
F5's volume program (the engine's march, the camera and the world layer's depth as a set beside the
immediates, the quad in `over`; its steps × operations bounded so `min_px` pixels fit 2 ms — `fits`)
and a deform job (albedo is built: the Stage's DW-31); `TileCost` for other
devices (the Stage's calibration test, `measure_cost_at_the_lowest_clock`, on each); the inputs
`shade` takes beyond `uv`/`p` and `t`, to be settled with the Program's effect records (the
backend's `nucleus::shader_effect` already has numeric bindings); a tree over the faces too if a
pick through very dense rooms matters (1,000 faces in view: 41 µs with W-73's box tree, mostly the
faces' plane tests). Done in round 8: W-78 (what a slice reads of a program), W-79 (a slice's fixed
parts, this GPU's calibration), W-80 (balanced tiles, a tile's least pixels, `fits`), W-81 (a
material's texture alone); on the Stage, DW-28 (F5 end to end), DW-29 (the calibration), DW-30 (F5
measured in H2 and a flat view), DW-31 (the albedo mode).
Round 7: W-77. Round 6: W-74, W-75, W-76.

## Known issues

- A model's landing still uploads its meshes through the Stage's staging ring (at most 4 MiB a
  frame, about 0.2 ms a MB of copy on the Stage thread inside the frame that carries them).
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
