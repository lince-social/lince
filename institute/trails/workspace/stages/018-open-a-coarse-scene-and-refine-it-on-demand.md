# Stage 018 — handoff note (agent, 2026-12-05)

Notes beside `018-open-a-coarse-scene-and-refine-it-on-demand.lingua`, which agents do not edit.
The stage is **not passed**: the code was written without compiling or running it (the swarm's
rule); CI compiles, lints and tests it. Nothing below is measured yet.

## What was built

All in `crates/world/src/tileset/` (one line added to `crates/world/src/lib.rs`), no new
dependency.

| Design item | Where | What |
| --- | --- | --- |
| D05.1 Representation tree, RP.R1 | `id.rs`, `tree.rs` | 64-bit tile ids (level + Morton index, 3D Tiles order); an implicit quadtree or octree over an axis-aligned box; availability as 3D Tiles subtree bitstreams (tile, content, child subtree; `Subtree::from_bitstreams` reads them); a geometric error per node (the root's halved per level, or the node's own, as the `TILE_GEOMETRIC_ERROR` semantic); `Refine::Replace` and `Refine::Add` |
| 05.T04a (shared-source part) | `source.rs` | revisioned local layers: a supplied height grid or mesh (`MeshSource::from_mesh_data` takes an imported model's mesh); authored patches that keep the source; a tile's own revision (the last patch reaching it), the sources' generation; a patch widens the vertical bound before any product shows it (R0487) |
| D05.2 Payloads, RP.R2 | `payload.rs`, `texture.rs`, `build.rs` | 12-byte vertices (positions in 16 bits in the product's box, octahedral normals in two bytes, 16-bit texture coordinates) against the arena's 28; 16-bit indices when they fit; BC7 colour and BC5 normal textures (one byte a texel against RGBA8's four and RG8's two); a byte form of zig-zag LEB128 deltas whose decoder checks every count and index before allocating (B15) |
| D05.4 Refinement threshold, R0501/R0502 | `select.rs` | projected error `e · f_px / d` against `cull::TOLERANCE_PX` (1 px); the view-angle term (surface tiles seen at a grazing angle count at least a quarter: `GRAZING_FLOOR`); hysteresis of ±20 % (`HYSTERESIS`); replacement draws a parent with its usable children's regions masked until all visible children are usable; only visible, available children are asked for |
| D05.13 Decided by the engine | `select.rs`, `scenario.rs` | `camera.rs`'s reversed infinite-far projection and `cull.rs`'s 1-pixel threshold are used unchanged |
| M8.R3 the one admitted pool | `pool.rs` | classes in R0503's order (edit, support, coarse, refine, science) with the last worker kept for the first two; fair turns between job kinds in a class; caps on workers, queued jobs, decoded bytes in flight and upload bytes a frame; work keys (layer, tile, revision, purpose) that coalesce and cancel; `Workers` threads (`lince-pool-N`) and `pool::shared()`, the process's one pool |
| Residency (R0490, R0491, R0504) | `residency.rs`, `refine.rs` | drawn tiles, their ancestors and the pinned roots stay; others are released after 30 frames; stale results never publish; a resident product of an older revision stays drawn until its replacement lands; each missing tile goes build → decode → upload on the pool; a request the view no longer wants is cancelled |

The fixture and the route are `scenario.rs`: a 257 × 257 height grid at 2 units (85 tiles in four
levels) and a displaced sphere of about 16,000 triangles (an octree of a few levels), made from
formulas in the tree; the camera opens at 20,000 units, zooms to 15, reverses, and the ground
under the view is raised.

## How to replay

```bash
cargo test -p lince-world tileset
cargo xtask workspace showcase <new-directory>      # includes workspace-018-coarse-scene-refine.case
```

In the program: Laboratory → **Showoff workspace** → Edit → **Workspaces** → **Representation
tree** → **Open the coarse scene**, **Zoom in**, **Reverse direction**, **Edit the ground under
the view**. Each step runs at 60 Hz in its own thread on the shared pool; its report replaces the
status line "Representation tree status" (`crates/interface/src/representations.rs`, hosted
through `lince_component_hosts::RepresentationPage` from `crates/workspace/src/edit.rs`).

| Completion check | Unit test | Case step | Expected |
| --- | --- | --- | --- |
| Open coarse, zoom in, reverse, inspect resident and obsolete products | `scenario::tests::open_coarse_zoom_in_reverse_and_edit_on_the_admitted_pool` | "Opened the coarse scene", "Zoomed in", "Reversed direction" | open: one product per layer (the roots); zoom: ground drawn to level 3, fewer tiles kept than exist; reverse: products of levels ≥ 1 released, back to the roots |
| Payload sizes against the source | same test, `payload::tests`, `texture::tests` | every report's "Payloads built" line | ≤ 16 bytes a vertex (12), packed under half the uncompressed bytes, BC7/BC5 textures |
| Decoding and upload on the admitted pool; frames on time | same test, `pool::tests` | every report's "Refinement on the view's thread" and "Admitted pool" lines | jobs run on `lince-pool-*` threads; the view thread's median under 1 ms |
| An edit refines only what it touched | `source::tests::a_patch_makes_a_revision…`, the scenario test | "Edited the ground under the view" | touched tiles re-made at edit priority; drawn products current at the end |

## Limits and open points

- **Not drawn yet.** The Stage does not draw tile products: instance tables, batch draws and the
  12-byte vertex pull are stage 019's (D05.3). `Product::to_mesh_data` gives today's arena mesh,
  which the upload job stages; the showcase's "frames on time" are its own 60 Hz loop's, not the
  Stage's. The Stage's own world jobs (terrain tiles, splat sort) still run on its splat worker;
  moving them onto `pool::shared()` is left to the owner of `crates/stage`.
- **Locked crates.** No meshoptimizer, KTX2 writer or Basis transcoder is locked: the codec and
  the BC7 (mode 6 only) and BC5 encoders are written in the tree. KTX2 containers and transcoding
  wait for stage 020 or a transcoder's adoption.
- **3D Tiles subset.** Boxes only, one content per tile, no tileset JSON reader; the cube-face
  quadtree of R0485/RP.R5 for the globe is stage 084's.
- **Mesh tiles.** Vertices shared with other tiles are locked, so tiles of one level meet; a parent
  drawn with octants masked beside a finer child may show a crack up to the parent's error while
  the children load.
- **Not measured.** Frames on time, the ten- and hundred-times runs and resident memory against the
  fixture are still to take; the encoded cache is in memory (the disk cache's W-TinyLFU admission
  is D05.5, stage 019).
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
