# Stage 066 · Schematic and board data

Branch `stage-066`. Implementation revision `751766dc8`. The crate `lince-ecad` owns the schematic data of 066 and the synchronous electrical and board checks of 068.

## Source and selection

Open the authored MIT-licensed sensor/controller fixture at `crates/ecad/tests/fixtures/b43.json` with `Document::reopen`. Schema 1 preserves document, module, component, part revision, net, terminal, and copper IDs. A pin selection resolves the symbol pin, logical terminal, package occurrence, footprint pad, optional model pin, intended net, and both repair coordinates. Named nets carry explicit endpoint membership. Two crossing wire paths in the fixture belong to different nets. Modules have declared parents and named ports bound to their own instances.

`Document::edit` accepts an expected revision and a closure over a private candidate. The caller can place, rotate, relabel, reconnect, expose ports, and modify copper. A successful edit returns the preceding design, which can be submitted as a new edit for undo. `Design::connect` and `disconnect` update membership. Source validation checks IDs, module cycles, mappings, geometry, and size limits. `Document::save` emits a JSON payload for the persistence owner.

## Library subset

`library::catalogue_part` opens a local SQLite catalogue read-only and looks up a pinned library, revision and symbol. `crates/ecad/tests/fixtures/catalogue.sql` contains the catalogue schema, six attributed KiCad symbol/footprint pairs, and explicit pin-to-pad maps. `library::import` parses the supplied symbol and footprint text in memory. It accepts circular single-face SMD lands and circular plated through-holes, with passive, input, output, and declared supply/reference roles. All source files use millimetres. The importer converts up to six fractional places to integer nanometres. It rejects incomplete mappings, unsupported copper features, duplicate pin numbers, unsupported inheritance, and excess input. It ignores decorative graphics and external model paths. Import admits 1 MiB per source, 65,536 tokens and depth 32. [KiCad file format](https://dev-docs.kicad.org/en/file-formats/sexpr-intro/index.html)

## Board checks

The board frame uses integer nanometres. The accepted geometry is a rectangle with two copper faces, circular lands, straight round-ended tracks and through vias. Footprint placements support quarter-turns. An R-tree identifies candidate contacts and clearances. Union–find assembles each intended net's connected copper. A through-hole land or via participates on both layers. Checks report conflicting drivers, missing power or reference, required pins, shorted or open nets, minimum clearance, track width, drill, annular ring and edge clearance. Each finding carries its rule and source IDs, a repair location and applicable measurement and limit. Electrical coordinates lie in the schematic frame. Physical coordinates lie in the board frame. Waivers carry a reason, document, revision, source IDs and rule profile. They can be serialized with the reviewer's record. Checking refuses to finish after four million candidate pairs or 65,536 findings.

The 30 × 14 mm fixture contains six packages, twelve logical terminals, five named nets, six traces and one through via. Its saved design is 12,533 bytes and its catalogue SQL source is 5,754 bytes. The threshold, driver and indicator represent authored topology. Simulation, native editor commands, mounting and enclosure geometry, polygonal copper and fabrication output belong to their respective stages.

## Replay and evidence

```sh
cargo test --locked -p lince-ecad --test b43
cargo test --locked --release -p lince-ecad --test b43 b43_frame_budget -- --ignored --nocapture
```

The cases in `crates/ecad/tests/b43.rs` specify an independent five-net graph, selection after reopen, disconnect and undo, stale edits, a read-only catalogue import, a missing pad mapping and unsupported pad geometry. The clean board should pass. The deliberately damaged layout should identify source objects and repair positions, then pass again after repair. The release replay prints synchronous check time for one and ten copies and checks the one-copy time against a 16.667 ms frame. Record hardware and actual timing in the CI or isolated workstation evidence.

Rustfmt parsed the new Rust sources and the staged Git whitespace check passed. Compilation, runtime outcomes, and frame timings await the requested CI run. The data reader is available for a bounded worker to call. Worker process admission and the native Laboratory card remain integration work.
