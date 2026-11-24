//! Rendering spine of the Lince compositor core.
//!
//! This crate is the Stage side of the reference design in
//! `.agents/reports/interface-architecture/04c-rendering-core.md` (sections C1–C6, C10) together
//! with stand-ins for the parts that do not exist yet (Content, Dynamics, the raster worker).
//!
//! Module map, bottom up:
//!
//! | Module | Design section | Contents |
//! | --- | --- | --- |
//! | [`gpu`] | C1, C2 | Vulkan 1.3 through `ash`: device, mapped arenas, staging ring, table buffers, pipelines, frame recording, swapchain. **All `unsafe` of the crate lives here.** |
//! | [`scene`] | C2, C3, C4 | Prims, styles, tables with staged updates, arena ranges, chunks, Stage-encoded streams, draw lists, damage. |
//! | [`shell`] | C3 | Placements (struct of arrays), workspaces, views, visibility and level of detail. |
//! | [`present`] | C10 | Frame clock per output, lead estimator, GPU queue model, flat-frame governor, dynamics sampling. |
//! | [`text`] | C6 | Font instances, glyph directory, exact atlas (shelves, raster sets), hinted raster. |
//! | [`host`] | 02a §1.1 | The `Host` interface, the headless host and the nested (ordinary-window) host. |
//! | [`sync`] | 02a §1.1 | Mailboxes (wait-free ring + wake), pooled snapshot hand-off. |
//! | [`measure`] | 02f Part 17 | Causality-tagged input, turn and frame records, histograms, wake counters. |
//! | [`stage`] | C4 | The Stage thread: event loop and `compose`. |
//! | [`standin`] | — | Stand-ins: Content, Dynamics (fake 120 Hz pose source), raster worker. |
//! | [`proof`] | 04d §7 P1 | Scenario scaffolding shared by the proof binary and the image test. |
//!
//! Deviations from the design, and decisions where it is silent, are recorded in `DECISIONS.md`.

#![deny(unsafe_code)]
#![warn(missing_debug_implementations)]

pub mod geom;
#[allow(unsafe_code, reason = "the GPU layer is the one place with unsafe code; every block carries its SAFETY argument")]
pub mod gpu;
pub mod harness;
pub mod host;
pub mod input;
pub mod measure;
pub mod present;
pub mod proof;
pub mod scene;
pub mod shell;
pub mod stage;
pub mod standin;
pub mod surfaces;
pub mod sync;
pub mod text;
pub mod time;
