# Decisions taken while building `lince-world`

This crate is package F's world side of the new interface core: the world model as data, the GPU
layouts and world shaders, and the jobs the Stage runs (culling and detail, the splat cut and
sort, terrain, model and cloud import, camera collision, the H2 fixture). Reference:
`.agents/reports/interface-architecture/04c-rendering-core.md` C9 (with C2.3, C5, C7),
`02e` §10–11, `04d` §2 and §7, `05g` §10–15, `05af`, `05s` F1–F8. "Design" means those files.

Entries are marked **gap** (the design does not cover it), **deviation** (done differently from
what it says), **reading** (a choice between readings), **fact** (something about the user data
the new world must load, with where it was learned) or **interim** (stands in until later).

## Structure

- **W-01 — Pure crate; the Stage makes every Vulkan object from plain descriptions** (reading).
  No threads, no device. `shaders::PassDesc` gives, per pass, the WGSL, entry points,
  topology, culling and winding, depth test and bias, blending and the exact bindings; the
  Stage translates with its naga (same version, 30.0.2) on its Prep thread (G6). Tests validate
  every shader at the Stage's capabilities, translate each entry point to SPIR-V with the
  Stage's options, check that each pass's binding list is exactly what its entry points use, and
  reflect every WGSL struct against its Rust twin (size and every member offset).

## Coordinates and cameras

- **W-02 — World axes: x east, y south, z up** (reading). The flat view draws canvas y downward
  (the Stage's `rel_to_clip` maps world y to clip y positively, Vulkan y down) and the scene puts
  elevation in z (`lince_scene::Placement`, `02e` G1). So the world's coordinate frame is
  left-handed. Every rule that depends on handedness is stated by formula (the cross product's
  formula, `math::Vec3::cross`), never by a "right-hand rule".
- **W-03 — Camera local axes: right, down, toward the viewer** (gap). `Camera::orient` takes
  them into the world; the identity looks straight down at the canvas exactly as the flat view
  does, so the scene's default spatial camera (identity, 1,000 units up) shows what the flat view
  shows. Heading and elevation (`Camera::from_yaw_pitch`) count as the product's flight rules do:
  yaw 0 looks north (−y), positive pitch looks up. Projection: Vulkan clip space, reversed Z with
  an infinite far plane, stored depth `near / z_view`. Faces in 3D must use the same
  `Camera::rel_to_clip` (C9.2: one camera latched per compose).
- **W-04 — Winding rule** (gap). A triangle (a, b, c) faces where `(b − a) × (c − a)` points.
  Under W-02/W-03 such a triangle facing the camera winds clockwise in framebuffer coordinates
  (checked numerically against the Vulkan specification's area formula:
  `cull::tests::front_faces_are_clockwise_on_screen`), hence `front_face_clockwise = true`.
  Meshes in Y-up right-handed files (glTF, the product's clouds) are converted by a reflection
  (W-42), so their triangles' second and third indices are swapped at import.
- **W-05 — Cells of 64 units, as the Stage's** (reading). `coords::split` is the Stage's
  `split_cell` plus one guard: a value a hair below a cell boundary can round its offset up to
  64.0; it becomes (cell + 1, 0.0), keeping offsets in [0, 64). The scene's sectors of 2²⁰ units
  sit above this; the world works in units from one sector-group origin per view. Precision far
  from the origin is checked by test (`05g` §14).

## GPU data

- **W-10 — `ObjectGpu` is the design's 72 bytes, the last four a tint** (gap). C9.1 lists
  model (48), cell (12), material (2), lights (4) and flags (2) = 68 bytes and says 72. The four
  spare bytes hold an sRGB8 tint multiplied into the material's base colour, so the 30 slabs of
  H2 share one material and still show their items' summary colours (the material table is
  limited to 64 user materials). Material and flags share one `u32`; WGSL reads the model rows
  and the cell as scalar arrays so no vector alignment pads the struct.
- **W-11 — Materials: the product's fields, procedural patterns, textures by index** (fact,
  reading). Fields from `nucleus::canvas::appearance::Material` (`crates/nucleus/src/canvas/appearance.rs`):
  lit, colour, texture (Plain, Grain, Tiles, Brushed or an imported asset), repeat 0.25–64,
  roughness 0.089–1, metallic, emissive 0–32 (one number times the colour), cast and receive.
  Limits: 64 materials, 16 textures of at most 1,024 px, 8 lights, 2 casting shadows. Grain,
  tiles and brushed are procedural in the shader; an asset texture is an index into a binding
  array of 64 (the Stage's bindless image table may stand behind it).
- **W-12 — `LightGpu` is 64 bytes, not 16** (deviation). C2.1 sketches
  `WorldViewGpu { lights: [LightGpu; 8] /* 16 bytes each */ }`; a light with a position, a
  direction, a colour, a range, a cone and a shadow layer does not fit in 16 bytes. Lights are
  written camera-relative every frame into the view block (the block is per frame anyway), so
  the shader does no cell arithmetic for them. `WorldViewGpu` is 848 bytes.
- **W-13 — One 2D shadow map per shadowed light** (reading). `04d` §2.3 budgets 8 MiB for two
  maps at 1,024 px: one D32F image each, so no cube maps. Directional lights get an orthographic
  map fitted to a sphere around the view up to 4,000 units (its size does not change as the
  camera turns) and snapped to whole texels (no shimmer as it moves); spot lights a perspective
  map over their cone; a shadowed point light (the product's lights are point lights) casts into
  a downward cone of 1.2 rad half-angle — a room lamp — and lights without shadow above it.
- **W-14 — Light units and exposure** (gap). Lights keep the product's units (point and spot in
  lumens with a range; the product has no directional light, so its unit, lux, is this crate's).
  Pixel values are radiance times `Exposure::scale = 1 / (1.2 · 2^EV₁₀₀)`, default EV₁₀₀ = 6
  (indoors): the product's default point light (8,000 lm) shows a white wall 2 m away at two
  thirds of white. Attenuation: inverse square in metres, windowed to zero at the range. Ambient
  light is the share of base colour shown unlit, not scaled by exposure.
- **W-15 — Vertices are pulled** (reading). 28-byte vertices (position, octahedral normal,
  uv, sRGB8 colour) read from a storage buffer by `vertex_index`; indices are `u32` in one
  index arena; `first_instance` is the object slot. The pipelines have no vertex input state.
- **W-16 — Normals through the cofactor matrix** (gap). Slabs and proxies are unit boxes scaled
  non-uniformly; the vertex shader transforms normals by the 3 × 3 cofactor (three cross products)
  with a sign fix for mirroring transforms, instead of storing a normal matrix per object.

## The world model

- **W-20 — A slab is a box behind its face** (gap). Item-local axes are x right, y down, z out of
  the face (identity: lying face-up on the canvas, as `wire::Pose::flat`). The body spans
  local z ∈ [−depth, 0], so its front is coplanar with the face. The Stage's face depth test
  (C5) therefore needs a relative tolerance: discard a face fragment only when its depth is
  smaller than the world depth by more than about 2⁻¹⁴ of it (D32F reversed Z keeps about 2⁻²³
  relative precision).
- **W-21 — Each object's four strongest lights** (reading of C9.1). Ranked by estimated
  illuminance at the object's bounding sphere (zero beyond a light's range); rewritten when the
  object moves or a light changes. The ground gets the four strongest at the camera's position.
- **W-22 — The CPU side of the two mutable tables** (reading of C2.3). `world::Table` keeps rows
  and at most eight dirty ranges, merging ranges closer than 64 slots; `take_dirty` is the
  Stage's flush. A removed object is hidden at once and its slot reused only after
  `frames_completed` passes its frame (G5); the arena does the same for meshes.
- **W-23 — Staleness from version counters** (reading of C9.2). `Serials` counts world changes
  (OPAQUE), caster changes (every SHADOW) and per-light changes (SHADOW(i));
  `Serials::stale_since` turns what a layer last showed into its `WorldStale` bits. The camera,
  the governor's scale and a newer `SplatFrame` (OPAQUE | OVER, OVER) are the Stage's to add.

## The world list

- **W-24 — Cull, then count, then emit** (reading of C9.2–C9.3). The governor needs triangles per
  tier before it picks the tier, and detail depends on the tier's resolution. `cull` scans the
  object columns in one pass (W-26), compacts the visible ones, sorts them front to back by
  distance and picks a level for every tier (levels only coarsen from tier to tier, so each tier
  continues from the last); it also sums the visible spheres' projected areas, from which the
  governor estimates overdraw. `Culled::commands(tier)` writes the draws of the chosen tier.
  Terrain tiles count at their chosen level before the neighbour rule raises some. No tree is
  kept, as for placements (C3). The Stage's multi-draw runs of 96 (`crates/stage` DECISIONS)
  apply to these commands too.
- **W-25 — Detail by projected error** (reading). Each level stores its largest distance to the
  full mesh in mesh units; a level is used while that error, times the object's largest scale,
  projects to at most one pixel of the world layer at the tier's scale `s`.

- **W-26 — The culling scan is single precision against a fixed origin** (gap). Each object's
  bounding sphere is also kept relative to the world's first object in `f32`, its radius grown by
  more than the rounding (10⁻⁶ of the distance plus a thousandth of a unit), and the frustum's
  planes are moved to that origin once per list in double precision. The scan is then six dot
  products and a minimum per object over zipped columns, which the compiler vectorises; it can
  only accept more than the exact test, never less. Exactness on screen is unaffected: the GPU
  works from cells.

## Terrain

- **W-30 — Stitched levels instead of skirts** (deviation from `02e` §11.2 "with skirts"). One
  65 × 65 vertex grid per tile (8 units apart); level k draws every 2^k-th vertex. Neighbouring
  tiles differ by at most one level (the world list enforces it), and a tile's edge next to a
  coarser neighbour skips its odd vertices: 4 levels × 16 edge masks of index lists, shared by all
  tiles, built once. Edges are exact (heights evaluated in world coordinates; tile corners on cell
  boundaries, so shared vertices round identically in the shader). Skirts were rejected because
  a skirt on a terrain region's outer edge is seen through the ground plane from outside.
- **W-31 — The ground is a camera-centred square at z = 0, drawn after the opaque geometry**
  (reading of C9.2 "then the ground grid, procedural, depth-tested"). Rasterised, so the
  depth test happens before shading; large enough that its edge is within a hundredth of a pixel
  of the horizon. Where terrain tiles exist the tile mesh is the ground: the plane discards
  inside tiles marked in a 64 × 64-tile bit window around the camera (512 bytes, binding 6).
  Terrain tiles use the same ground material and pattern, so the seam does not show. Beyond the
  window, a distant tile and the plane coexist (a valley there is covered by the plane).
- **W-32 — The ground pattern in 3D** (fact, `05t` §12). Marks at grid crossings with arms reaching
  "Pattern" of the way to the next crossing; spacing 32 (8–128), thickness 1 px (0.5–4), lines
  widened to at least one pixel, faded where the grid is finer than about three pixels; colours
  18, 18, 20 and 44, 44, 49 by default. The camera's position modulo the spacing comes in the
  view block so the pattern stays exact far from the origin.
- **W-33 — Terrain effects are the product's** (fact). `nucleus::terrain::TopologyEffect`
  (`crates/nucleus/src/terrain.rs`): name, enabled, preset (hill, valley, slope, ring, formula),
  amplitude (|a| ≤ 100,000), two radii (32–100,000), rotation, falloff (2–16), formula text.
  Height = amplitude · f(x, y) · (1 − r²)^falloff inside the unit disk of the turned and stretched
  local coordinates, zero outside; presets are "1", "−1", "x" and `exp(-((r-0.6)/0.15)^2)`. Saved
  workspaces hold each effect as a placement of native kind `topology-effect` whose setting
  `state` is the effect's JSON, at the placement's canvas position, anchored by its spatial
  binding (`crates/interface/src/native/canvas_host/registry.rs` around line 243,
  `crates/interface/src/native/topology/terrain.rs` lines 168–200). Tiles are 512 units; the
  product limits a workspace to 4,096 tiles (same file, lines 32–34).
- **W-34 — Formula effects arrive compiled** (reading). The backend already evaluates the
  formula language (`nucleus::terrain::Formula`); the Program hands a compiled formula over as a
  `terrain::HeightFn`, so this crate neither parses formula text nor depends on the backend.

## Splats

- **W-40 — The splat files saved workspaces contain** (fact). Imported assets live in
  `<asset directory>/<32-hex id>/source.{gltf,glb,gcloud}` with resources beside them; models are
  limited to 128 MiB (256 MiB with resources), clouds to 1 GiB
  (`crates/interface/src/native/topology/assets.rs` lines 31–58, 468–480). A `.gcloud` is the
  FlexBuffers serialisation of `bevy_gaussian_splatting::PlanarGaussian3d` (9.0.0): a map of four
  equal-length vectors — `position_visibility` {position [3], visibility}, `rotation`
  {rotation [w, x, y, z]}, `scale_opacity` {scale [3] linear, opacity 0–1},
  `spherical_harmonic` {coefficients [48], coefficient-major, channel inner}
  (`crates/interface/src/native/topology/splats/codec.rs`; the crate's `src/gaussian/f32.rs`,
  `formats/planar_3d.rs`, `covariance.rs`). The product accepts Gaussian PLY only through a
  conversion to `.gcloud` (same codec: properties `x y z rot_0..3 scale_0..2 opacity f_dc_0..2`,
  optional `f_rest_*` of degree 1–3 and `visibility`; log scales, logit opacity; ASCII or binary;
  header ≤ 64 KiB). The new world reads both PLY and `.gcloud` directly.
- **W-41 — 16 bytes per splat for every tier; view-dependent colour as a second stream**
  (reading of `02e` §11.1, with the coordinator's ruling of 24 November). The base splat is the
  design's 16 bytes: position 11-10-11 bits and log₂ scale 11-10-11 bits relative to the bounds of
  its block of 256, rotation as the three smallest components at 10 bits with the largest's index,
  colour and opacity at 8 bits; a block header is three 16-byte records (0.19 bytes per splat), and
  Morton order inside each chunk (one scale for all axes) keeps blocks compact. The product renders
  view-dependent colour — spherical harmonics of degree 3 (fact: `bevy_gaussian_splatting` is
  built with `sh3`, the old `crates/interface/Cargo.toml` line 166, before `d3edac64`) — so that capability stays: degrees 1–3
  live in a separate per-chunk stream (one scale record per block, then 1, 2 or 3 records of signed
  8-bit coefficients per splat), uploaded into a second arena only at tier 0 and in rest
  refinement, and evaluated in the vertex stage when the pass sets `splat_view_flags::SH`, with the
  view direction mapped back to the source's own axes. Detail adapts in motion; the rate does not.
  The flat view's image uses the base colour.
- **W-42 — Clouds and models are converted from Y-up** (fact, reading). The product's 3D poses
  are Bevy's, Y up: a saved position is (canvas x, elevation, canvas y)
  (`crates/interface/src/native/topology/ui.rs` line 92; `topology/physics.rs` line 805), and
  clouds and glTF models are drawn in their own Y-up axes under that pose. The new world maps
  (x, y, z) to (x, z, y): positions and scales permute, a rotation q becomes
  (−q.x, −q.z, −q.y, q.w) (the map is a reflection; checked on covariances by test).
- **W-43 — The octree and its merged levels** (gap). Leaves of at most 8,192 splats; every inner
  node holds about a quarter of its children's splats, merged on a voxel grid by moment matching
  (weighted mean and covariance, weights opacity × area), colour by weight, opacity chosen to keep
  the covered opacity-area, the covariance split into scale and rotation by a Jacobi
  eigen-decomposition. A node's `error` is its grid's cell size; leaves have none. `area_unit` per
  splat is 12 (ab + bc + ca): the mean area of the ±3σ quad the shader draws, at unit distance.
- **W-44 — Splats blend display-referred** (reading). Gaussian splats were trained blending in
  display-referred colour, so the `over` target is UNORM and receives the stored colours as they
  are; the opaque world is lit in linear light into an sRGB image.
- **W-45 — All tiers' cuts from one refinement** (reading of C9.3). Greedy refinement in order of
  projected error; each tier's cut is the prefix that stops at its own budget, so one run yields
  every tier's splat count and predicted fragments, and the cut of the tier asked for. A chunk is
  refined only when its visible children are resident (the missing ones are requested), so a cut
  never has holes. Predicted fragments: Σ `area_unit · (focal / distance)²`, each chunk capped at
  its splats' largest quads, plus one per splat.
- **W-46 — Sort keys** (gap). The depth of each splat is one affine function of its position
  codes per block; the key is the depth's float bits above the near plane in 22 bits (relative
  precision about 10⁻⁵ at every distance), sorted far to near by two 11-bit radix passes.
- **W-47 — Residency** (reading of `02e` §11.2). Chunk slots (≤ 65,535: the high half of an order
  key) and record ranges in the Stage's splat arena; uploads in the order wanted within the frame's
  byte budget, the root first and never evicted; least recently used chunks evicted when full,
  their space reusable once their last frame has completed.
- **W-48 — The flat view never sorts** (C9.5). The height order of every splat of every chunk is
  stored at import; a refresh filters it to the cut's chunks and splits it into tiles by each
  splat's ±3σ footprint, keeping the order. It holds while the cloud's own up is the world's up; a
  tilted cloud needs a sort per refresh (not built yet).
- **W-49 — The sort trigger's distance** (reading of "moved more than 5 % of its distance"). The
  distance is the previous cut's splat-weighted median view depth: the distance to what is seen,
  meaningful inside the cloud too.

## Models and collision

- **W-50 — glTF import** (reading of `02e` §11.2). Buffers come from the GLB chunk, `data:`
  URIs, or files beside the document (never outside its folder; 128 MiB per file, 256 MiB in all,
  the product's limits). The node hierarchy is flattened, primitives are merged per material,
  triangle lists only. Materials: base colour factor (linear, stored as the sRGB the user would
  pick), metallic and roughness factors, emissive with its strength extension, `KHR_materials_unlit`
  as the unlit flag, alpha mask as cutout; a double-sided material gets its back faces as extra
  triangles (one pipeline culls back faces). Base-colour textures are not decoded yet (interim:
  the factor stands in; the Stage's image path brings textures). Units stay metres.
- **W-51 — The product scales imported models and clouds by 100** (fact). An imported asset's
  default scale is 100 units per metre, adjustable within (0, 100,000] and multiplied by an Area's
  scale (`crates/interface/src/native/topology/assets.rs` lines 41–60, 450, 572). The new world
  puts that scale in the instance's pose.
- **W-52 — Detail chains by half-edge collapse** (gap). Quadric error metrics where a vertex only
  moves onto a neighbour, so all levels share one vertex range; collapses that break the link
  condition, turn a triangle by more than about 75° or make one degenerate are refused; vertices on
  attribute seams stay put; boundaries carry a perpendicular plane. Levels halve the triangle count
  (four levels, not below 96 triangles), stopping where a vertex would move by more than a
  twentieth of the mesh's size (root-mean-square over its accumulated planes). Each level's error is
  then measured: the largest distance from its triangles' centres to the full mesh.
- **W-53 — Collision snapshot** (reading of `02e` §11.2 and `05g` §15). `collide::Colliders` holds
  oriented boxes (slabs, room proxies), models through their BVHs (a camera deep inside a closed
  model is found behind the nearest face) and the ground (the canvas plane lifted by the terrain).
  The camera sphere has the product's 8-unit radius; a move is cut into sub-steps of half a radius
  with at most three corrections each, the motion into a contact removed (sliding). A camera inside
  geometry is pushed out; `clear_spot` then tries the 32 positions of C9.6. The product instead
  falls back to the last clear position (`05an`); the caller can keep that position and use
  either, with the product's notice when nothing is free.

## The H2 fixture

- **W-60 — The H2 scene, procedural and seeded** (gap: `04d` §2 names the parts, not their
  shapes). A room of six proxies (floor, north, east and west walls, a south wall split by a 3 m
  doorway; open above), 30 cards of 2.8 × 1.8 m as slabs (18 on the inner walls, 12 in two rows
  outside the door with a corridor), three models of 40, 33 and 27 % of 300,000 triangles (a
  statue, a torus knot, a rock on the hill) built through the import path so each has its detail
  chain, a 5 × 5 block of terrain tiles of hills, a ring and a valley, a sun and a room lamp with
  1,024-px shadows (plus an unshadowed fill light), and a grove of 1.5 million splats on rolling
  ground (55 % ground cover, 35 % trees, 10 % rocks) with view-dependent colour of degree 3, as
  scanned clouds have. The ground material is lit so terrain shows the sun and its shadows.
- **W-62 — Splat sizes of a scan** (gap). The grove's splats are sized so the cut's predicted
  fragments match the design's figures: about 120 px per splat at full resolution in `02e` §11.3,
  3 M fragments for 150,000 splats at tier 2 in `04d` §2.1. A first fixture with splats 2.5 times
  larger predicted about 1,000 px per splat; the governor would then have chosen tier 4 for
  any view of the grove.
- **W-61 — The fly-through** (gap). 60 s of Catmull–Rom keys through positions and looked-at
  points: from above, in through the doorway, round the statue with turns above 1 rad/s, out and
  over the hills, into the grove with quick looks around (the cut and sort restart many times),
  and back up to see the whole scene. The test checks that the camera never touches geometry and
  that something of the world is always in view.

## Measured (24 November)

`world-bench`, `fast` profile, one thread (a job on one worker lane), three runs under the measuring
lock, 12:05–12:06. Conditions: the owner's desktop in use (the installed Lince at 1–2 cores), load
average 7.6–9.6, package 85–94 °C, CPU 2.9–3.7 GHz (powersave governor), GPU idle (2–4 % busy);
no other compile during the runs. Median of the three runs' medians, spread in brackets.

| Job | Figure | Design target |
| --- | --- | --- |
| World list, H2 scene along the fly-through (3,601 frames; 25 objects visible, 16,342 triangles at tier 2, medians) | 5.1 µs (4.7–5.3), p95 10.3 µs (9.2–13.8) | — |
| World list, 10,000 spheres, scan only | 14.3 µs (14.0–23.5) | ≤ 60 µs (C9.2) |
| World list, 10,000 spheres, ~560 visible (the `04d` §2.1 case of ~500) | 41.6 µs (40.0–45.7) | ≤ 60 µs |
| World list, 10,000 spheres, ~2,900 visible | 162 µs (141–166) | — |
| Splat cut + sort, 150,000 budget of the 1.5 M cloud (139,000 splats, 468 sorts along the path) | 1.69 ms (1.68–2.05), p95 1.95 ms (1.87–2.95), max 2.96 ms | 1.5–2.3 ms (`04d` §2.1) |
| of which the cut | 0.01–0.02 ms | — |
| Predicted fragments of that cut | 241 px per splat at full resolution; 4.2 M at tier 2 | 3 M at tier 2 |
| Terrain tile, three effects | 0.42 ms (0.38–0.56) | — |
| Model import with detail chain and BVH: 120 k / 99 k / 81 k triangles | 1.21 / 0.89 / 0.81 s | background |
| Cloud import, 1.5 M splats with degree-3 colour (octree, merged levels, quantisation, height order) | 2.30 s (2.23–2.78); 133 MiB file | background |
| Camera slide per frame | 0.7 µs (0.7–0.8) | — |
| The whole H2 fixture | 7.5 s (7.4–8.3) | — |

Earlier, before the sort and the simplifier were reworked (11:41–11:43, same conditions): cut + sort
2.19–2.28 ms median; model import 7.1–7.4 s for 120 k triangles.

## Round 2 (26 November): the 3D workstream

The Stage-side decisions of this round are `DW-n` in `crates/stage/DECISIONS.md` (the splats'
`over` pass, shadow maps, the flat splat layer, resized layers).

- **W-63 — A key past its chunk's splats draws nothing** (gap). The splat shaders hide a key whose
  index is not below its chunk row's count; the Stage zeroes the chunk table once, so a slot never
  written, or reused since an order was made, cannot read another chunk's records.
- **W-64 — `Residency::forget`** (gap). A chunk's colour goes when its splats are evicted, and a
  frame that failed after planning gives its chunks back; both drop one chunk at once, its slot and
  records reusable once the frame given has completed (as eviction).
- **W-65 — A shadow map is read where it was drawn** (reading of C9.2's "at most one stale map per
  frame"). `ShadowPlan::receiver_at(camera)` composes the map's own projection with the exact
  camera-to-light translation for a later camera, so a map the Stage did not redraw this frame stays
  registered with the world; `ShadowPlan::radius` (half a directional map's side) lets the Stage
  keep a map while its region has moved less than a quarter of it (DW-2).
- **W-66 — The ground loses ties** (the H2 floor proxy's depth fight). The ground pass carries a
  constant and slope depth bias of −1 (reversed Z: away from the camera), so a floor, a slab or a
  terrain edge whose face lies in the canvas plane wins over the ground plane in every view; what
  lies below the plane stays hidden except within that bias at grazing angles.

## Round 3 (26 November): the 3D workstream

- **W-67 — A workspace's World from its saved records: each record converted, and a sync that
  changes one row at a time** (gap: the Program's J-24 saves the records, the split agreed with it
  and approved by the coordinator; `records`). The Stage owns the World and calls this on its thread;
  it resolves each placement from its own rows (the Program maps saved placements to rows by pid) and
  hands back what its worker imported.
  - **Conversions.** A material record as the World's material (asset textures are not decoded yet,
    W-50: the colour stands in). A light record at its placement's position (a directional light has
    no range; a zero direction shines down). A terrain effect at its placement's canvas position (a
    formula stays flat until the backend compiles it, W-34). Lighting as ambient and exposure (W-14).
    The saved camera and the World's share their axes (W-03); its orientation is normalised.
  - **`WorldSync`** holds what each record made, by pid, and changes only that: a material's slot (a
    removed material's slot is reused, and slabs that showed it fall back to the default); a light's
    slot (beyond the World's eight, a light waits and takes the first slot freed); a model instance
    (the model's meshes and material rows enter a World once and its instances share them; before,
    `instantiate` added them per instance against the 64-material limit); a splat cloud's frame object
    (the Stage hands the cloud to its splat pass); terrain effects (the field). Each change reports
    `Synced { terrain, statics }`: the tiles to rebuild, the colliders to refresh.
  - **Slabs** come from the Stage's rows (`slab(key, pid, face)`): the box behind the face (W-20) of the
    row's half extents, tinted with the card's colour unless the card's `3d.material` setting names one
    of the workspace's materials.
  - **Imports** are asked for once per asset id (`take_wanted`: `<assets>/<id>/source.*`), run on the
    Stage's worker, and handed back (`model_ready`, `cloud_frame`, `import_failed`).
  - **Colliders**: slabs as boxes, each model instance by its asset's BVH under its pose, the ground
    lifted by the field (W-53).

## Round 4 (26 November): the 3D workstream

- **W-68 — A model leaves the World with its last instance** (gap: W-67 entered a model's meshes and
  material rows once per World and kept them for good). When a placement's record that made the
  last instance of an asset goes, `WorldSync` removes the model's meshes at that frame (their ranges
  reused once it has completed, `Meshes::frames_completed`) and gives its material rows' slots back
  to the free list, reset to the default; the next model or material takes those slots first
  (`ModelAsset::enter_with` takes each slot from the caller). The asset is then held by nothing in
  the World, and the Stage's cache drops it (the Stage's DW-13). `Residency::default` is the empty
  residency a released cloud keeps.
- **W-69 — A field change re-tiles only the tiles a changed effect reaches** (gap: W-30 and `02e`
  §11.4 build tiles from the field; DW-9's interim re-tiled everything, releasing every tile at
  once, so the terrain vanished and came back eight tiles a frame). `changed_tiles(old, new)`
  compares the effects as multisets (a formula by identity): those in one field and not the other
  reach the stale tiles, at their old place and their new. `Terrain::set_field` records for each
  such tile the version that reached it (`changed_at`), releases at once the tiles no effect reaches
  any more, and keeps the stale ones drawn; `demand_view` asks again for the stale tiles in view;
  `replace` swaps in a tile built from field version v only if no change reached its key after v
  and an effect still reaches it, releasing the one drawn there. `accepts(key, v)` tells a job's
  result from a stale one.
- **W-70 — The mesh arena in chunks that never move; colliders' arrays made where meshes are made**
  (the Stage's DW-15 and DW-16). `mesh::Arena` replaces the arena's `Vec`s: chunks of doubling
  capacity (64 Ki to 1 Mi elements), each allocation inside one chunk, freed ranges reused within
  their chunk, global indices contiguous (the GPU buffers' offsets); a `Vec` that grew reallocated
  and copied the whole arena on the Stage thread. `MeshData::collision_arcs(max_error)` gives a
  mesh's collider — the coarsest level within `max_error` (models: `PHYSICS_ERROR_M`, 2 units at
  100 units a metre), only the vertices it names, a triangle naming a vertex outside the mesh
  dropped as the Stage's statics drop it — made at import (`ModelMesh::collision`); a tile's heights
  are an `Arc` shared with physics, and `terrain::tile_heights` builds them alone, without the mesh.
- **W-71 — An unbuilt tile is culled by what its effects can reach** (a fix: W-30's demand culled an
  unbuilt tile with ±100,000 units of height, so every unbuilt tile was in every view; a tile
  behind the camera was built, its true bounds then left the view, it was released 2 s later and
  asked for again — for ever, at rest: 300 tiles built and 405 colliders' versions in 60 s for a
  hill of ten tiles behind a still camera, null host). Each candidate now carries the most its
  heights can reach either way, the sum of the amplitudes of the effects that reach it (a preset
  stays within its amplitude; a formula, only clamped, counts 100,000), and an unbuilt tile is
  culled with that. `Terrain::loose_bounds` (the Stage's `LINCE_STAGE_TILE_BOUNDS=loose`) culls as
  before, for before-and-after runs. Measured (release, quiet hold of 26 November 14:00, a hill of
  ten tiles behind a still camera, 30 s, two runs each): 150 tiles built and 76–79 colliders'
  versions before; none after.

## Round 5 (26 November): the 3D workstream

- **W-72 — Colliders say what a ray met and whether a slide ended clear** (the Stage's DW-18 and
  DW-19). A model's collider carries a tag, its placement's pid (`MeshCollider::tag`,
  `Colliders::add_mesh_tagged`; `WorldSync::colliders` tags every model instance), and
  `Colliders::ray_hit` returns the nearest hit with the tag of the model it met (none for a box or
  the ground): picking selects that placement. `Colliders::slide_clear` also says whether the
  sphere is known clear where the slide ends (its last correction found no contact), so the
  camera's next move may start there without a query. `WorldSync::models_pending`: a model of the
  records still being imported (the camera does not fly into what is not solid yet, `05g` §15).

- **W-73 — A tree over the colliders' boxes** (the Stage's DW-19 measured a pick through a dense
  room of 1,000 slabs at 93–99 µs, the camera's sphere queries scanning every box too). From 32
  boxes a snapshot's queries go through a bounding volume tree over the boxes' axis-aligned bounds
  (median splits on the longest axis of the centres, leaves of 4, a fixed stack: no allocation per
  query), made once at the snapshot's first query (`BoxTreeCache`, a public field only so that
  `Colliders { .., ..Default::default() }` builds); a smaller snapshot, or one changed after its tree
  was made, scans as before. Tested against a scan: the same deepest contact and the same nearest
  ray hit for 3,000 random spheres and rays among 2,000 rotated boxes. Measured (the Stage's
  `measure_picking`, release, null host, 3 runs, quiet, 52b1a332): a pick through a dense room of
  1,000 cards with slabs 41.0–42.2 µs mean (92.9–98.6 before), in H2 12.7–14.5 µs (19.9–24.2).

## Round 6 (26 November): the 3D workstream

- **W-74 — The mesh arena holds what an import or a tile made, without copying it** (the queue's
  item: a model's landing copied its meshes into the arena on the Stage thread, 3.6 MB and
  2.0–3.2 ms for the room bench's 97,682-triangle model with its detail chain; each tile's 65 × 65
  vertices were copied too). W-70's arena kept the elements themselves, in chunks that never moved.
  - **Ranges, not elements.** `mesh::Arena<T>` is now an address space: global ranges (the GPU
    buffers' offsets, contiguous and never moving, as W-70 required), each holding an
    `Arc<dyn Elements<T>>` — an imported mesh's own vertices and indices (`ModelMesh::data` is an
    `Arc<MeshData>`, shared by every World the model enters: `Meshes::add_shared`), a resident
    terrain tile's own vertices (the `Arc<Tile>` the terrain keeps for its heights:
    `Meshes::add_terrain_shared`), or a copy for small meshes (`push`, `Meshes::add`). Freed ranges
    are reused first fit; past them the arena grows at its end. `get` reads any part of one range,
    so the Stage's uploads and its statics read the elements where they are.
  - **A model's bounds come from its import** (`ModelMesh::bounds`): a landing neither copies nor
    walks a vertex. It makes the World's objects and material rows, and queues the uploads.
  - **Memory.** A model's meshes are held once, whatever the Worlds that show it (before: the
    import's copy and one per World); a tile's vertices once (before: the resident tile's and the
    arena's).
  - **What still copies** is the per-frame upload into the Stage's staging ring (at most 4 MiB a
    frame for a world, C7), as before.
  - **The stitched index sets too** (b10823b8): built once per process
    (`terrain::stitched_index_sets_shared`, first on the tile worker) and held by every arena
    without a copy — a World's first tile landing built and copied their 2 MB on the Stage thread,
    1.5–1.8 ms, the room bench's longest landing once the model's copy was gone.
  - Tested: `mesh` (a shared mesh's arena elements are the import's own, by address; it is let go
    once its last frame completed; ranges reused first fit and read only within one range),
    `terrain` (a tile's arena vertices are the resident tile's own and go with it).
  - **Measured** (26 November 19:05–19:06, quiet; clean snapshots of 5ebaff13 and 767bdeda, three
    runs each interleaved, `crates/world/scripts/measure-landing-ab.sh`; the Stage's
    `measure/round6-1126/landing/`): the longest landing on the Stage thread, the room bench (null
    host) 1.82 ms [1.78–1.89] before, 1.55 ms [1.50–1.84] after (the first tile's index sets, then
    taken out as above); the heavy room on the GPU 3.03 ms [2.14–4.07] before, 1.95 ms
    [1.60–2.98] after. With the stitched sets shared too (19:30–19:32, five runs each interleaved,
    clean snapshots of 767bdeda and 6c0063ff; `measure/round6-1126/landing2/`): the room bench's
    longest landing 2.02 ms [1.64–2.41] → **0.061 ms [0.051–0.069]**, the heavy room's on the GPU
    0.086–0.137 ms. A landing now makes the World's objects and material rows and queues uploads:
    1.82 ms before W-74, 0.061 ms after.

- **W-75 — Records the Stage reads for two views and flat views** (the Stage's DW-23 and DW-24).
  `WorldSync::cloud_placements` lists each placement whose record made a cloud's frame object, so
  the Stage shows the cloud in its workspace's flat views at the placement's row. The ground-hole
  buffer holds `gpu::HOLE_SLOTS` (4) windows, one per spatial view of a world: the view block's
  `holes.z` is the view's slot (it was the window's side, now the shader's `HOLE_SIDE`, checked
  against `HOLE_WINDOW` with `HOLE_WORDS`); `Terrain::holes` gives slot 0, the Stage the view's.

- **W-76 — F5's check before a user's shader may run** (`04c` C8 "check (Prep)", `05g` §16;
  `effect`). `effect::check(source, mode)` runs off the frame path and reports every finding with
  its line and column for the editor: naga's parse and validation; the subset (no loop statement —
  WGSL has no recursion —, at most 64 KiB, 2,048 lines and 64 functions, no entry point, no global
  but `var<private>`: the engine gives `shade` its inputs); `shade` with its mode's signature (flat
  and albedo `fn shade(uv: vec2<f32>, t: f32) -> vec4<f32>`, volume `fn shade(p: vec3<f32>, t: f32)
  -> vec4<f32>`) and an optional `fn deform(p: vec3<f32>, t: f32) -> vec3<f32>`; and the expression
  bound — a function's emitted expressions plus the ones no statement emits (constants, arguments,
  call results), one per other statement, at each call one more and the callee's bound, the larger
  arm of a branch or switch — computed callees first whatever the order of declaration;
  `ops_bound = ops(shade) + ops(deform)`, refused past 4,096. **Gap:** the signatures (the
  design names `shade` and `deform`, not their arguments) and counting a non-emitted expression
  once per function rather than per use (it costs no instruction of its own). `tile_px` and
  `worst_ns` give a tile's largest area for one slice's worst case of 2 ms at U13 ns an expression
  and pixel (from the calibration; the Stage's slices, next). naga is now a dependency of this
  crate (it was a dev-dependency, at the Stage's version: the lock is unchanged). Tests: a small
  flat effect and its bound, a loop refused at its line, the subset and signatures, a program past
  the bound (2^13 calls), a callee declared after its caller, `deform` in the bound, a tile within
  2 ms at its worst.

## Round 7 (26 November): the 3D workstream

- **W-77 — F5's tile program: the engine's entry points around a checked `shade`** (`04c` C8 "Where
  effect images are used"; the Stage's slices run it, next). `effect::program(source, mode)` checks
  the user's functions (W-76) and appends the engine's part (`TILE_WGSL`): a triangle over the whole
  effect image (the Stage's scissor keeps one tile's pixels, so a tile shades exactly its pixels),
  and a fragment entry that calls `shade` at the pixel's centre in the image's 0–1 coordinates,
  replaces a NaN component by 0, clamps to 0–1 and writes the colour premultiplied (the effect image
  is drawn premultiplied over, as a Surface prim or a material's colour). The tile's inputs are 16
  bytes of immediates (`EffectTileGpu`: the image's size and the time; `LinceTile` its WGSL twin,
  reflected by test), so a flat or albedo program needs no descriptor set. The whole is validated
  with immediates, the Stage's capability; the user's lines keep their numbers (the engine's come
  after them), and a name of the engine's (`lince_`, `Lince`) is reported as such. **Gap:** volume
  programs are refused until the engine's march exists (it needs the world layer's depth and the
  camera: a set, not only immediates); `deform` is checked but not run (no deform job yet).

## Round 8 (26 November): the 3D workstream

- **W-78 — What the Stage's F5 slices read of a program** (the Stage's DW-28). `effect::program`
  returns a `Program`: the WGSL, the expression bound and `uses_time` — whether `shade` reads its
  time, from the validator's reference count of `shade`'s second argument (a call that passes it on
  counts; 0 means the image never depends on time), so the Stage draws a still program's image once
  (no work at rest). `TileCost` replaces the bare U13 of `tile_px`/`worst_ns`: what a pixel costs at
  most at a device's lowest clock — `ns_per_op` per evaluated expression (U13) and `ns_per_px` that
  every pixel pays whatever its program (rasterising and writing it), so a cheap program over a large
  image is bounded too; `UNCALIBRATED` (7 × 10⁻³ ns, 0.6 ns: a 16-pixel-a-clock back end at 100 MHz)
  until the Stage's calibration. `tile_side`, `tile_at`, `tile_count` cut an image into square tiles
  in rows (checked arithmetic; the last column and row narrower). Tests: a still program is known as
  such, time passed to a helper counts; tiles cover an image once; every pixel pays its write.

- **W-79 — A slice's fixed parts in `TileCost`** (the Stage's DW-29). The worst case of a slice
  is not only its pixels: each image it draws into pays its start, finish and one rendering
  instance (`ns_per_draw`), each tile its scissor and draw (`ns_per_tile`). `tile_px` keeps a tile
  whose slice alone — its image's fixed part, its own, its pixels — fits 2 ms; `worst_ns` counts a
  tile's own part (the planner adds the image's once a slice). `TileCost::INTEL_TGL_GT2` is this
  GPU's calibration at its lowest clock; `UNCALIBRATED` is it half again (a device never measured).
  Tests: for both and a cost without fixed parts, the dearest flat program's and volume's tile fits
  2 ms with its image's part and the next pixel would not; the program DW-27 measured gets a tile
  under 256² here.

- **W-80 — Balanced tiles, a tile's least pixels, and whether a program fits** (the Stage's DW-30).
  `tile_grid` shares an image evenly among as many columns and rows as the tile side needs (a
  480 × 270 image by 243² tiles: four of 240 × 135, not 243² with 237 × 27 strips); `tile_at` and
  `tile_count` follow it (every pixel in one tile, none wider than its side: tested over sizes and
  sides). `TileCost::min_px` counts a tile as at least that many pixels — fewer leave the GPU's
  units idle and take about as long (8,192 on this GPU: 96 units × 7 threads × 8 lanes in flight;
  16,384 never calibrated). `fits` says whether a program's smallest slice — an image's fixed part
  and one tile of `min_px` — stays within 2 ms: every flat or albedo program within the bound does on
  the devices known; the dearest volume (64 steps × 4,096 operations) would not, so a volume's own
  bound waits for its march.

- **W-81 — A material's texture alone** (the Stage's DW-31). `World::set_material_texture(slot,
  texture)` changes which world texture slot a material samples and bumps the world's serial but
  not the casters': an effect drawn into a material swaps its texture every image without
  redrawing the shadow maps (`set_material` would).
