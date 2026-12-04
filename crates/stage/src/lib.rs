//! The Stage of Lince's interface core: the thread that owns the scene, the frame clocks and
//! every GPU submission, and — through a protocol front end in its loop — other programs'
//! windows.
//!
//! # The Program's API
//!
//! The Program builds a Stage on its own thread, gives the other threads their ends of the rings,
//! sets up the scene, and calls [`stage::Stage::run_with`] (or `run`). Everything below is
//! called on the Stage thread, before the loop or from the front end's `dispatch`.
//!
//! **Building.** `lince_wire::channels()` makes the rings of the contract. The Stage takes
//! [`stage::StageLinks::new`]`(stage_ends, raster_tx, raster_rx, ctl_rx)`. With a device:
//! [`stage::Stage::new`]`(gpu, host, links, cfg, stats, status)`; with none (tests):
//! [`stage::Stage::new_null`]. Both return the [`lince_wire::ContentGrants`] that Content
//! writes its prims and tables with. [`harness::spawn_null`] runs a GPU-less Stage on a thread
//! for tests of the Stage and Content together.
//!
//! **Hosts** ([`host`]): where frames go. [`host::headless::HeadlessHost`] (off-screen images,
//! virtual vblanks), [`host::nested::NestedHost`] (windows in a running compositor),
//! [`host::null::NullHost`] (no GPU). The display-plane host implements the same [`host::Host`].
//!
//! **Workspaces, views, cameras.**
//! - `add_workspace() -> u8`;
//! - `add_view(output, workspace) -> view`, a view filling an output;
//! - `add_overlay_view(output, workspace) -> view`, a screen layer above it (one unit per logical
//!   px from the top-left; the pointer falls through where it shows no item);
//! - `set_camera(view, centre, zoom)`, a camera the Program sets;
//! - `set_view_workspace(view, workspace) -> bool`: the view shows another workspace (DS-54), with
//!   the camera that workspace kept, its screen layer, a whole frame and the new demand; Content
//!   hears `UiEvent::WorkspaceShown`; `canvas_view(output)`, `shown_workspace(output)`;
//!   `set_workspace_order(&[workspace])`, the user's order the workspace commands and the
//!   three-finger slide move through (DS-55); `set_workspace_camera(workspace, centre, zoom)` (the
//!   saved camera) and `workspace_camera(workspace)` (to save it);
//! - `set_focus(Target, follow)`: with follow, the camera slides to the focused item on a ~200 ms
//!   spring and tracks it (`05u` #35);
//! - `pointer(output, pos, PointerCtl, t)`: hit testing, presses by mode (`05d` §3) and scroll
//!   frames (`PointerCtl::Axis`: ×1.2 per wheel step around the pointer, `05u` #34; native
//!   scrollers; programs get the frame 1:1);
//! - keys: `raw_key(code, pressed, t)` by evdev code through the Stage's xkb state, the only one
//!   (keysym, text, compose, repeat for native content, masks after the key); `keymap()` (XKB
//!   text and a serial the glue polls), `modifier_masks()`, `set_keymap_string`, `set_repeat`;
//!   a host's own keyboard arrives the same way (`HostEvent::Key`, `Modifiers`, `Keymap`);
//! - `set_mode`, `set_mods`.
//!
//! **Placements.**
//! - `add_item(workspace, pose, half_extent, colour, authority) -> ItemId`: a placement with
//!   native content; Content gets `UiEvent::Configure`, then `Demand` as views see it.
//! - `move_item`, `resize_item` (a new size serial), `set_hidden`, `set_area_scale`, `item_row`.
//! - `set_edges` / `set_edges_of` for relation arrows.
//! - `set_dynamics(workspace, state)`; `set_world_settings(workspace, WorldSettings)` for the
//!   workspace's Dynamics world (world `w` is workspace `w`).
//! - Cards (`ShellRequest::Spawn` and friends): grid and groups by arithmetic, graph through
//!   Dynamics (`AfterPhysics` settles a hidden batch), Areas inside owners; `bind_member`.
//! - Saving the user's changes (J-21): `set_batch_sink`, `set_workspace_pid`, `set_item_pid`,
//!   `set_window_pid`; one `lince_scene::Batch` per gesture end.
//! - Styles below the Stage's boundary: `define_style`.
//!
//! **Content and Dynamics channels.** These are the [`lince_wire`] rings. Content sends a
//! `Txn` per turn: chunks, inner nodes and scrollers, hit maps, focus reports, the input-method
//! state, shell requests. It receives `UiEvent`s: keys with their text, pointer events with
//! binding generations, focus, demand, sizes, scroll offsets, Area crossings, blocks. Dynamics
//! publishes pose snapshots and `DynEvent`s, and receives `DynCmd`s. The Stage applies a
//! transaction whole between frames and returns what frames no longer use through the free ring
//! (G5).
//!
//! **Program windows** ([`surfaces`]). A protocol front end implements
//! [`surfaces::StageExtension`]: its fds join the Stage's epoll set, it is dispatched at step 4
//! of the loop, and it receives surface events and program input after each turn. It calls:
//! - `dmabuf_formats` (only verified pairs);
//! - `import_dmabuf`, `import_shm`, `destroy_buffer`;
//! - `commit(surface, Commit { attach, damage, ready, .. })`: a buffer is shown only once its
//!   readiness fence signals; the Stage never waits for one;
//! - `destroy_surface`;
//! - `map_window(workspace, pose, size, tree)`, `set_window_tree`, `unmap_window`, `window_row`.
//!
//! What comes back: `SurfaceEvent::{Release, FrameDone, Presented, Discarded}`, and
//! [`stage::ProgramInput`] (keys with the xkb masks after them, buttons, motion, scroll frames,
//! focus with the masks, modifier changes) in the order the router decided (C12).
//!
//! **Inspection.** `probe(view)` (what a view draws), `hit_probe(item)` (hit maps, focus, the
//! newest input-method state), `surface_probe(surface)`, [`stage::StageStatus`] (counters a
//! driver reads live), and the `StageReport` at the end (counters; with the `measure` feature
//! also frame records, inputs and overruns).
//!
//! # Measurement
//!
//! Frame, input and turn records, the input latency split, the watchdog's overrun records, the
//! proof's scenarios and the `stage-proof` binary are built only with the `measure` feature; a
//! default build compiles none of them and does none of their work.
//!
//! # Module map
//!
//! | Module | Design section | Contents |
//! | --- | --- | --- |
//! | [`gpu`] | C1, C2, C7 | Vulkan 1.3 through `ash`: device, mapped arenas, staging ring, table buffers, textures and dmabuf import, pipelines, frame recording, swapchain, a synthetic dmabuf producer. **All `unsafe` of the crate lives here.** |
//! | [`scene`] | C2, C3, C4 | Prims, styles, tables with staged updates, arena ranges, chunks, inner nodes and scrollers, Stage-encoded streams, draw lists, damage. |
//! | [`shell`] | C3 | Placements (struct of arrays), workspaces, views, visibility and level of detail. |
//! | [`present`] | C10 | Frame clock per output, lead estimator, GPU queue model, flat-frame governor, dynamics sampling. |
//! | [`text`] | C6 | Font instances, glyph directory, exact atlas, ladder sets, glyph curves, raster requests. |
//! | [`surfaces`] | C7 | The API types for the Compositor: buffers, commits, surface trees, events, the extension trait. |
//! | [`input`] | C12 | Ordered input against focus changes, hit-map versions, gestures by mode, camera motion. |
//! | `watchdog` | `05n` §8 | Overrun records from the threads' heartbeats (`measure` feature). |
//! | [`host`] | 02a §1.1 | The `Host` interface; headless, nested and null hosts. |
//! | [`sync`] | 02a §1.1 | Mailboxes (wait-free ring and wake), the snapshot slot. |
//! | `measure` | 02f Part 17 | Causality-tagged input, turn and frame records, histograms (`measure` feature). |
//! | [`stage`] | C4, C7, C12 | The Stage thread: the loop, `compose`, windows, input. |
//! | [`harness`] | — | A GPU-less Stage on a thread, for tests with Content. |
//! | [`standin`] | — | Stand-ins for the proof: Content, Dynamics (a 120 Hz pose source), the raster worker. |
//! | [`proof`] | 04d §7 | Scenario scaffolding shared by the proof binary and the image tests. |
//!
//! Deviations from the design, and decisions where it is silent, are recorded in `DECISIONS.md`.

#![deny(unsafe_code)]
#![warn(missing_debug_implementations)]

pub mod geom;
#[allow(
    unsafe_code,
    reason = "the GPU layer is the one place with unsafe code; every block carries its SAFETY argument"
)]
pub mod gpu;
pub mod harness;
pub mod host;
pub mod input;
#[cfg(feature = "measure")]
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
#[cfg(feature = "measure")]
pub mod watchdog;
