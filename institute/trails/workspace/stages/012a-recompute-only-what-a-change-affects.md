# Stage 012a — handoff note (agent, 2026-12-05)

Notes beside `012a-recompute-only-what-a-change-affects.lingua`, which agents do not edit. The
stage is **not passed**: the code was written without compiling or running it (the swarm's
rule), so every test below is unverified until CI or the manager runs it, and the mechanism is
not yet fed by the one store (stage 005b, built in parallel).

## What was built

One new crate, `crates/incremental` (`lince-incremental`), with no dependency on the scene,
journal or store crates. It depends on `blake3 =1.8.7` (already locked, used by
`crates/resources`) and `serde_json`; `tempfile` for tests. It is a workspace member and has a
hand-written `Cargo.lock` entry.

| Module | Design item | What it does |
| --- | --- | --- |
| `src/query.rs` | INC.T01, M4.R1, M4.R5, R0175, R0179 | Memoised queries over versioned inputs. Each memo keeps the BLAKE3 digest of every read in read order; the engine keeps reverse edges. An input change marks readers dirty transitively (stopping at dirty memos); asking re-verifies reads in order, reuses when all hold, runs otherwise, and cuts off when the new value has the old digest. Each memo keeps its last 4 results with their reads, so a value changed back is **recalled** without running. Nothing runs until asked; `release` drops a closed view's memo so edits do not even mark it. Every run, reuse and recall is logged (`take_log`) and counted (`take_stats`): the list a "What recomputed" view shows and the count tests bound. |
| `src/placements.rs` | INC.T01 first queries | Rules over a scene of placements: bounds of an occurrence in its frame (full pose with quaternion and uniform scale), effective value of an overridden field, resolution of a named selection, plus per-chunk and scene bounds and count. Scene-wide answers fold per-chunk answers (chunks as in M1.R6), so a pose edit runs at most `EDIT_RUN_BOUND = 3` queries. |
| `src/products.rs` | INC.T02, M4.R2, R0172–R0176 | `Operator` (name, version, params); `product_key` = BLAKE3 (derive-key domain) over name, version, input content hashes in order and parameters. `Products` over one directory: blobs named by plain BLAKE3 of their bytes (the `iroh-blobs` identity, M1.R7), one record per key holding content hash and the product's own `Grant`. Look-up before dispatch, joining an identical request in flight (one run, others wait on a condvar), `fetch` by key that refuses a reader without the product's grant. `Heads` keeps the current product per target; an output from a superseded generation is kept as older and never becomes current (R0176). First products: `BoundsSummary` and `CoarseProxy` (vertex clustering, deterministic) of the stage 01 globe fixture mesh. |
| `src/mesh.rs` | INC.T03 | A mesh with stable face ids read from a glTF binary (first primitive of the first mesh), its stored encoding, and operators returning `Mapped { result, map }`: `reorder_faces` (identity map, ids survive) and `split_face` (three new ids, a `split` image). |
| `src/correspond.rs` | INC.T03, M4.R3, D04.3, R0147–R0149 | `ElementMap` from old to new ids; the seven change kinds of R0148 derived from the map's shape alone. `then` composes two maps. `NamedSelection` is a bitmap of stable ids carried through a map; a split member follows the selector's declared `OnSplit` (`Follow` or `Repair`) and the report names that policy; an absent, ambiguous or removed image marks the selection for repair and keeps its last resolved members. |
| `src/bitmap.rs` | M2.R4, D04.3 | A Roaring-layout compressed bitmap over `u32` ids (array groups up to 4,096, bit groups above), canonical so equal sets are equal and hash alike. |
| `src/digest.rs` | M1.R7, R0179 | `Digest`, a domain-separated `ContentHasher` and the `Content` trait (numbers by exact bits: a sub-nanometre change is a change). |

## Which test covers which check

All tests are unit tests of `lince-incremental`: `cargo test -p lince-incremental`.

| Completion check | Test |
| --- | --- |
| 10,000 placements, edit one: queries run stay under the recorded constant | `placements::tests::moving_one_of_ten_thousand_runs_a_constant_number_of_queries` (exactly `Bounds(4321)`, `ChunkBounds(67)`, `SceneBounds` run; at most 3 marked; count and selection untouched) |
| Change the value back and observe cache hits | same test, second half: zero runs, three recalls; also `query::tests::a_value_changed_back_is_recalled_without_running`, `placements::tests::an_override_wins_until_removed` |
| Propagation stops where a result is unchanged | `query::tests::a_result_that_keeps_its_value_stops_propagation`, `placements::tests::a_move_inside_the_chunk_stops_at_the_chunk` |
| A second process fetches a coarse proxy by key, nothing recomputed | `products::tests::a_second_process_fetches_the_proxy_by_key_without_recomputing` (re-executes the test binary as `products::tests::second_process_child` with `LINCE_INCREMENTAL_PRODUCT_CHILD`; the child fetches by key, asks again by inputs — `Cache`, 0 runs — and is refused under another grant) |
| A closed inspector rebuilds nothing | `placements::tests::a_closed_inspector_rebuilds_nothing`, `query::tests::a_released_query_is_not_marked_or_run`, `query::tests::an_unasked_query_stays_dirty_and_does_not_run` |
| Reorder a mesh, split one face; a named selection follows the map; the split face reports its selector's policy | `correspond::tests::a_named_selection_follows_a_reorder_and_a_split` (globe fixture, 960 faces; `Follow` takes the three pieces, `Repair` blocks and keeps the last members) |
| Seven change kinds from the map; absent/ambiguous image blocks | `correspond::tests::the_seven_changes_follow_from_the_map`, `correspond::tests::an_absent_or_ambiguous_image_blocks_and_keeps_the_last_members`, `correspond::tests::maps_compose_through_two_operators` |
| Key covers operator version, inputs and parameters (R0174) | `products::tests::the_key_covers_the_operator_version_inputs_and_parameters` |
| Look up before dispatch; first products on a stage 01 mesh | `products::tests::the_fixture_mesh_has_its_bounds_and_counts`, `products::tests::the_coarse_proxy_is_smaller_and_inside_the_mesh` |
| Join an identical request in flight | `products::tests::identical_requests_join_the_one_in_flight` (the operator waits until three requests have joined; one run) |
| Product's own grant | `products::tests::a_product_is_served_only_under_its_own_grant` |
| Late output never current (R0176) | `products::tests::a_late_output_never_becomes_current` |

**Recorded constant:** a pose edit in the B47 scene runs at most **3** queries
(`placements::EDIT_RUN_BOUND`) and marks at most 3 memos; verification also visits the scene's
per-chunk results (157 for 10,000 placements in chunks of 64) without running them.

## Where it plugs into the store (after 005b)

- **Inputs.** The store's change-set subscriber (D02.7) calls `Engine::set` / `Engine::remove`
  with `placements::Field` values for each written field: pose, definition, overrides, chunk
  membership. `Pid` maps to the 32-bit `Elem` through the store's intern table (M2.R3). The
  engine compares digests, so a write of an equal value marks nothing.
- **Products.** `DirStore` stands in for the store's content: products should become blobs of
  the one store (same plain BLAKE3 identity) and the record files a small index there; the
  `Products` API (`produce`, `fetch`, `record`) stays.
- **Generations.** `Heads::advance` is called when a source's revision changes; a job captures
  `Heads::generation` at dispatch and calls `offer` at completion.
- **Selections.** `NamedSelection::carry` is called with every operator's `ElementMap`; stage 013
  builds the named selection that survives a source edit on it.

## Not done, unverified, limits

- **Nothing compiled or run.** Places most likely to need a fix: the borrow in
  `query::Engine::refresh` (a closure over `self` and the local memo), the array-literal
  coercions `&[&mesh]` to `&[&[u8]]` in tests, the `if let … else if let …?` with the flights lock
  in `Products::produce`, and the hand-written `Cargo.lock` entry (CI runs `--locked`).
- **CI does not reach the crate**: `cargo check -p lince` does not depend on it. It needs
  `cargo test -p lince-incremental` (and clippy with `-p lince-incremental`).
- **Laboratory showcase and driver case not built.** "What recomputed" belongs in the Model
  workbench's Scene document inspector (`crates/interface/src/scene_doc.rs`,
  `crates/workspace/src/scene.rs`), which stage 005b owns now, and it needs the live scene fed
  through the one store. The data it shows is `Engine::take_log` (query, and ran / unchanged /
  reused / recalled). No `workspace-012a-*.case` was added to `BUNDLED`.
- The second-process test spawns the test binary; it is not a separate Lince process and serves
  from a shared directory, not over the network or `iroh-blobs`.
- M4.R4 (work under 1 ms runs inside the edit) is not addressed: everything here is synchronous
  and called by its owner. Leases (M4.R5) are only laziness plus `release`; there is no lease
  object yet.
- A selection that needs repair keeps its last members; carrying it through a later map before
  repair is not meaningful and is not guarded.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
