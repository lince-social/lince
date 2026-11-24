//! The 3D world of the new interface core (package F), as data and jobs.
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

pub mod bvh;
pub mod camera;
pub mod collide;
pub mod coords;
pub mod cull;
pub mod fixture;
pub mod gpu;
pub mod math;
pub mod mesh;
pub mod model;
pub mod shaders;
pub mod shadow;
pub mod simplify;
pub mod splat;
pub mod terrain;
pub mod world;
