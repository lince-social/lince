# Stage 019 — handoff note (agent, 2026-12-05)

Notes beside `019-share-geometry-within-a-bounded-working-set.lingua`, which agents do not edit.
The stage is **not passed**: the code was written without compiling or running it (the swarm's
rule); CI compiles, lints and tests it. Nothing below is measured yet. Built on stage 018's branch
(`stage-018`, its provider) merged with `main`.

## What was built

| Design item | Where | What |
| --- | --- | --- |
| D05.3 Drawing, M2.R5 (World instance tables) | `crates/world/src/instances.rs` | A population is an `InstanceTable`: one mesh (the definition's draw product), one material, occurrences (pose and tint). Each occurrence has one 72-byte `ObjectGpu` row in a region of the World object table above every object slot (moved up, rows copied once, when objects reach it); no object record, culling column, slot, Stage placement row or Content work per occurrence. `World::add_instances`, `set_instance` (one row, boxes refitted above its leaf), `set_instance_mesh` (a new product: no row changes), `remove_instances` (rows reused after the frame's fence) |
| D05.3 culling over a BVH | `instances.rs` (`InstanceBvh`, `cull`) | Median-split hierarchy over the occurrences' spheres, leaves of 16 kept as columns (x, y, z, r, scale) so the plane tests are straight loops the compiler vectorises; nodes wholly inside skip the sphere tests; planes shifted to the table's origin in double precision (W-26); detail per tier at `cull::TOLERANCE_PX`; triangles per tier for the governor; lights chosen per leaf |
| D05.3 one indirect draw per mesh and level | `InstanceCulled::commands`, `crates/world/shaders/world.wgsl`, `crates/world/src/shaders.rs`, `gpu.rs` | Per view: an instance list (u32 object rows, grouped by level) and one `DrawIndexed` per mesh and level, `instance_count` = occurrences, `first_instance` = `gpu::INSTANCED` (2²⁸) + first list entry. Tables sharing a mesh share its draws (the material is in the row). The opaque vertex stage reads its row from binding 9 when `instance_index ≥ INSTANCED`; ordinary draws are unchanged |
| Stage drawing | `crates/stage/src/gpu/world.rs`, `crates/stage/src/stage/spatial.rs` | Binding 9: a fixed 512 KiB instance-list buffer per world (`INSTANCE_LIST_CAPACITY` = 131,072 rows), in the world set; each view's compose culls the populations and adds their triangles and covered pixels to the governor's terms; recording copies the list before the opaque pass and appends the instance draws to the world list. Object rows are flushed at most 4 MiB a frame (`Table::take_dirty_budget`), and the layer is redrawn once a backlog is handed over |
| D05.5 Residency (memory) — products keyed by source and purpose, demand counted, fenced release | `crates/world/src/products.rs` | `Shared<T>`: a slab of fixed capacity (so many slots of at most so many bytes; admission asks only for a free slot); key = (source id, revision, purpose); `demand(key, consumer, frame)` counts each consumer once (`Make` for the first, `Ready` / `Waiting` for the others); a product no consumer demands keeps its fence (the newest frame that used it) and is released only by `frames_completed(≥ fence)`; a demand before that revives it without making it again. An edit is a new revision, hence a new key: invalidation is the old key's demand reaching zero |
| D05.5 Residency (disk cache admission), RP.R4 | `crates/world/src/cache.rs` | `S3Fifo<K, V>`: small FIFO (a tenth), main FIFO with reinsertion, ghost queue; frequency saturates at 3. Values are held in memory; stage 020's package store backs them with files |
| 05.T10 (B30 subset) | `crates/world/src/population.rs` | The fixture and route below, with unique geometry (one product per revision), per-occurrence bytes (72 on the GPU, the CPU share reported), uploads (row and mesh bytes per step) and two-view lifetime |
| Showcase | `crates/interface/src/shared_geometry.rs`, `crates/component-hosts/src/lib.rs` (`SharedGeometryPage`), `crates/workspace/src/edit.rs`, `crates/interface/src/window.rs` | The "Shared geometry" section of the edit panel's Workspaces tab |
| Stage run at scale | `crates/stage/src/proof/h2.rs` (`add_population`), `proof/scenarios.rs`, `bin/stage-proof.rs` | `stage-proof h2 --population N` adds N occurrences of the definition to the H2 world as one instance table |

**The fixture** (`population.rs`): a definition (a rock of radius 3 whose bands change with the
revision) at four detail levels (48 × 24 down to 6 × 3 segments, own vertices each); 1,000
occurrences on a jittered 12-unit grid, turned, scaled and tinted; two views (one circling low,
one high and slower); a frame is known complete two frames later, as on the Stage.

## How to replay

```bash
cargo test -p lince-world -- instances products cache population
cargo test -p lince-world --test shaders
cargo xtask workspace showcase <new-directory>      # includes workspace-019-shared-geometry.case
stage-proof h2 --population 100000 --seconds 20     # the Stage's frames with 100,000 occurrences
```

In the program: Laboratory → **Showoff workspace** → Edit → **Workspaces** → **Shared geometry** →
**Show the population in two views**, **Edit one source**, **Close the views**, **Show 100,000
occurrences**. Each step runs 60 frames at 60 Hz in its own thread; its report replaces the status
line "Shared geometry status".

| Completion check | Unit test | Case step | Expected |
| --- | --- | --- | --- |
| Many occurrences in two views | `population::tests::two_views_share_one_product_…` | "Showed the population in two views" | 0 object records; each view 1–4 draws (one per mesh and level), every visible occurrence drawn; 1 product made, reused by the other view; 1,000 rows (72,000 bytes) uploaded once |
| Edit one source, inspect reuse and invalidation | same test; `products::tests::an_edit_is_a_new_revision…`; `instances::tests::editing_one_occurrence_dirties_one_row…` | "Edited one source" | revision 2 made once for both views; revision 1 released two frames after both views let go; one 72-byte row uploaded for the moved occurrence, none for the others |
| Close the views, peak and released resources | same test; `products::tests::a_payload_is_released_after…` | "Closed the views" | nothing resident; both revisions' bytes released (= the peak, 2 slots); the views' own buffers freed |
| 100,000 occurrences: frames on time, no Stage row per occurrence | `population::tests::a_hundred_thousand_occurrences_…` (structure only); `stage-proof h2 --population 100000` (timing) | "Showed 100,000 occurrences" | 0 object records and no column; ≤ 4 draws a view; the report gives the population work a frame (median, p95, frames within 1 ms) |
| Culling over the BVH matches a sphere test | `instances::tests::culling_over_the_hierarchy_…` | — | same occurrences as a brute-force frustum test (within the radius rounding); most spheres never tested |
| Disk-cache admission | `cache::tests::a_fly_through_does_not_evict_the_home_region` | — | the 50 home tiles stay through 2,000 one-time reads; plain FIFO keeps none |

## Limits and open points

- **Not compiled, not run, not measured.** The showcase's timing is the World side of a frame
  (cull, list, draws, demand); the GPU's share needs `stage-proof h2 --population 100000` and the
  owner's Park session. The budget to check is the architecture's: ≥ 99 % of frames on time and at
  most 1 ms of Stage CPU a frame at the median; the ten- and hundred-times runs are 10,000 and
  100,000 occurrences.
- **Places most likely to need a fix from CI**: the Stage's binding 9 (`gpu/world.rs`
  `world_sets`, pool sizes), the instance draws appended in `record_world` (`spatial.rs`), and
  the `ObjectGpu` row flush budget in `record_world_data`.
- **Shadows**: occurrences cast no shadow yet (the shadow lists keep objects); lights are chosen
  per BVH leaf, not per occurrence.
- **No cluster-level detail** for large meshes (D05.3's last clause), and the 12-byte vertex pull
  of stage 018's payloads is not on the Stage: tile products still enter the arena as 28-byte
  vertices (`Product::to_mesh_data`). Stage 018's products are not yet drawn through instance
  tables; their per-view `Products` stays beside the shared store.
- **The instance list is per world and fixed** (131,072 rows); a view's mesh whose occurrences
  would pass it is not drawn that frame (counted as dropped). One list region serves every view:
  each view's copy is ordered after the previous pass by the copy barrier.
- **Products and the program**: the Stage has no message yet to install an instance table from
  the Program (the showcase drives the World side directly; `stage-proof` installs one in its
  World). Wiring populations from saved scenes is a later stage's.
- **Disk**: the S3-FIFO cache holds its values in memory; files come with stage 020.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
