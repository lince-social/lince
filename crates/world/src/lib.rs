//! The 3D world of the interface core (package F), as data and jobs.
//!
//! The Stage owns the device, the queue and every pass; this crate owns what the world *is* and
//! the work that prepares it: the world model (objects, materials, lights, rooms, models, terrain,
//! splat clouds), the GPU layouts and shaders the Stage's world passes use, and the jobs the Stage
//! runs at compose or on its worker lanes (culling and detail, the splat cut and its sort, terrain
//! tiles, model and cloud import, camera collision). Pure: no Vulkan objects and no threads of its
//! own. Reference: `04c` C9, `02e` §10–11, `04d` §2, `05g` §10–15. Decisions: `DECISIONS.md`.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`math`], [`coords`], [`camera`] | vectors, cells and precision, cameras and their projections |
//! | [`gpu`], [`shaders`] | `#[repr(C)]` layouts, WGSL and pipeline descriptions |
//! | [`world`] | objects, materials, lights; the object and material tables; the view block |
//! | [`mesh`], [`simplify`] | the shared vertex and index arena, detail levels and their chains |
//! | [`model`], [`bvh`] | glTF / GLB import, triangle BVHs for collision and picking |
//! | [`collide`] | the camera's sphere against slabs, proxies, models and the ground; picking rays |
//! | [`fixture`] | the H2 scene, seeded and procedural, and its scripted fly-through |
//! | [`cull`] | the world list: culling, detail, order, indirect draws, triangles per tier |
//! | [`shadow`] | shadow maps: light cameras, receiver matrices, caster lists |
//! | [`terrain`] | effects, tiles by demand, stitched levels, ground holes |
//! | [`splat`] | clouds: import, the octree file, the cut and its sort, residency, the flat image |
//! | [`tileset`] | representation trees: source layers, tiles, payloads, refinement, the admitted pool |
//! | [`instances`] | instance tables: populations without a row each, their hierarchy, one draw per mesh and level |
//! | [`products`], [`cache`] | products shared by source and purpose with counted demand and fenced release; S3-FIFO admission |
//! | [`population`] | stage 019's fixture and route: two views, an edit, closing, 100,000 occurrences |
//! | [`presentation`] | several presentations of one content: own anchor, layout and focus, shared leased draw products, one instance buffer for every view (stage 009) |
//! | [`scale`] | frames that each declare a unit, a render unit per view from its root frame, stage 019a's thin scale route |
//! | [`skin`] | a surface bound to a rig: weights, corrective morphs, attachments, stale-bind repair, moving bounds, the skinning shader (stage 038) |
//! | [`motion`] | authored clips on the shared pose coordinates: sampled within a stated error, retargeted through a validated map, blended per occurrence on the kernel's clock (stage 039) |
//! | [`anatomy`] | an anatomical reference pack over a rig: detail on demand, two views, correspondence and pose-linked annotations (stage 040) |
//! | [`character`] | a character's detail policy: coverage, appearance and calculation per view, slab admission and release on last demand, control authority, budgets (stage 042) |
//! | [`support`] | render and collision products of one source published apart, by generation; obsolete ones refused (stage 032) |
//! | [`cad`] | native parametric solids: ordered features, united parameters, persistent references, rebuild and repair (Ailuros 04) |
//! | [`interference`] | assembly clearance with its error bound carried through orientation and motion, witness points keyed to both occurrences (Ailuros 05) |
//! | [`study`] | named regions translated to mesh entities, material axes, bounded study settings and the fields they bind to (Ailuros 07) |
//! | [`package`] | Workspace packages: a profile's permitted closure, the header-first pack and the directory form, offline reopening, resumable verified transfer |

//! ## How the Stage drives it (package F's GPU side)
//!
//! Per spatial view, in each compose (C9.2), with `cam` the camera integrated for this frame:
//!
//! 1. **Terrain by demand**: [`terrain::Terrain::demand_view`] gives the tiles to build;
//!    [`terrain::build_tile`] is the worker job; [`terrain::Terrain::insert`] takes the result;
//!    [`terrain::Terrain::release_unused`] drops tiles unasked for 2 s. The ground-hole bits
//!    ([`terrain::Terrain::holes`]) go to the opaque pass's binding 6.
//! 2. **World list**: [`cull::cull_view`] → `Culled::triangles` per tier for the governor →
//!    [`cull::Culled::commands`] for the chosen tier, copied to staging and drawn by
//!    `vkCmdDrawIndexedIndirect` in runs of 96 with the [`shaders::OPAQUE`] pipeline (index buffer:
//!    the index arena), then [`shaders::GROUND`] with `vkCmdDraw(6, 1, 0, 0)`. Populations:
//!    [`instances::cull_view`] adds its triangles per tier; [`instances::InstanceCulled::commands`]
//!    gives the instance list, copied to binding 9 before the pass, and one draw per mesh and
//!    level, appended to the world list.
//! 3. **Shadows**: [`shadow::plan`] → for each stale map, [`cull::cull`] with the plan's
//!    `ListView` and `Purpose::Shadow`, drawn with [`shaders::SHADOW`] into its layer;
//!    [`shadow::apply`] fills the view parameters.
//! 4. **Uniform and tables**: [`world::World::view_gpu`] from [`world::ViewParams`] (tier's lights
//!    per object and shadow taps); `World::objects` / `World::materials` `take_dirty` and
//!    [`mesh::Meshes::take_uploads`] become the staged copies at the head of the frame (G3).
//! 5. **Splats**: when [`splat::cut::SortTrigger::due`], a worker runs [`splat::cut::cut`] with
//!    the residency's view of what is resident, requests the missing chunks, and runs
//!    [`splat::sort::sort`]: the order (≤ 600 KiB) and `Cut::per_tier` (splats and predicted
//!    fragments for every tier; multiply fragments by `(s · over_scale)²`). Each frame the Stage
//!    touches the drawn chunks and uploads what [`splat::resident::Residency::plan`] returns within
//!    its byte budget; at tier 0 and in rest refinement the colour stream
//!    (`Residency::colour`) adds view-dependent colour. The [`shaders::SPLATS`] pass draws
//!    `vkCmdDraw(4, n, 0, 0)` into `over`, cleared to transparent.
//! 6. **Faces** use [`camera::Camera::rel_to_clip`] too, with the depth tolerance of
//!    `DECISIONS.md` W-20.
//! 7. **Flat views of a cloud**: [`splat::flat`] gives the region, the cut, the stored height order
//!    filtered to it, and tiles; each tile is drawn with [`shaders::FLAT_SPLATS`].
//! 8. **Camera collision**: a [`collide::Colliders`] snapshot, rebuilt when static geometry
//!    changes; `slide` per frame, `push_out` / `clear_spot` when leaving edit mode, `ray` to reject
//!    a picked face behind world geometry.
//!
//! Samplers: the shadow sampler compares `GREATER_OR_EQUAL` with linear filtering and clamps to
//! the edge; the texture sampler repeats with trilinear filtering. Formats: [`shaders::formats`].

pub mod anatomy;
pub mod building;
pub mod bvh;
pub mod cache;
/// Native parametric solids: the ordered feature history saved under `mechanical/` (stage 04).
pub mod cad;
pub mod cad_history;
pub mod camera;
pub mod character;
pub mod collide;
pub mod coords;
pub mod cull;
pub mod effect;
pub mod elasticity;
pub mod exact_finish;
pub mod field;
pub mod fixture;
pub mod gpu;
/// Imported models as editable layers of a model document (stage 076).
pub mod imported;
pub mod instances;
pub mod interference;
pub mod laminate;
pub mod math;
pub mod mesh;
pub mod mesh_variants;
pub mod model;
pub mod motion;
pub mod navigate;
pub mod opening;
pub mod package;
pub mod population;
pub mod possession;
pub mod presentation;
pub mod products;
pub mod records;
pub mod scale;
pub mod service;
pub mod shaders;
pub mod shadow;
pub mod sheet_metal;
pub mod simplify;
pub mod site;
pub mod skin;
pub mod splat;
pub mod steady_heat;
pub mod connected_heat;
/// Bounded structural and thermal studies over named regions (stage 07).
pub mod study;
pub mod support;
pub mod terrain;
pub mod tileset;
pub mod transient_heat;
pub mod world;

pub mod city_index;
pub mod photo_geometry;
pub mod region_clip;
pub mod registration;
pub mod reimport;
