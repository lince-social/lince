//! The 3D world of the new interface core (package F), as data and jobs.
//!
//! The Stage owns the device, the queue and every pass; this crate owns what the world *is*
//! and the work that prepares it: the world model (objects, materials, lights, rooms, models,
//! terrain, splat clouds), the GPU layouts and shaders the Stage's world passes use, and the
//! jobs the Stage runs on its worker lanes (culling and detail, the splat cut and its sort,
//! terrain tiles, model and cloud import). Reference: `04c` C9, `04d` §2, `05g` §10–15.
