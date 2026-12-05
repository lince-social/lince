# Stage 113 · Find a reusable part in a catalogue (handoff note, agent, 2026-12-05)

Notes beside `113-find-a-reusable-part-in-a-catalogue.lingua`, which agents do not edit. Branch
`stage-113`, built on `stage-066` (schematic and board data, KiCad import) merged with `main`. The
stage is **not passed**: the code was written without compiling or running it (the swarm's rule;
the `stage-113` push runs `.github/workflows/stage-checks.yml`), so nothing below is observed or
measured yet.

## What was built

| Item | Where | What |
| --- | --- | --- |
| D11a.6, ELB.T01 — the part-file format | `crates/ecad/src/library.rs` (066, extended), `crates/ecad/src/catalogue/inspect.rs` | KiCad symbol libraries (`.kicad_sym`, version 20231120) and footprints (`.kicad_mod`, version 20240108), read with 066's bounded S-expression parser (1 MiB, 65,536 tokens, depth 32), now `pub(crate)`. The inspection reads a symbol's pins (number, name, electrical type, across units), its properties (`Sim.Device`, `Sim.Name`, `Sim.Library`, `Sim.Pins`), a footprint's pads and its `(model ...)` paths. A part becomes a `Part` only through 066's `library::import`; its `Manifest` is built from the pins, never from a display name |
| D11a.6, ELB.T01 — the read-only SQLite catalogue with configurable fields | `crates/ecad/src/catalogue.rs` (`Catalogue`, `Profile`, `Library`, `Entry`, `Field`) | A KiCad database library file (`.kicad_dbl`, format version 0, source `odbc` with a SQLite connection string, `${CWD}` = its directory) names each library's table, key, symbol and footprint columns and its fields (column → name). Lince's `Profile` gives field names typed meaning: parameters with their unit and tolerance field, revision, datasheet, pin map, power-pin names that are references, and per-artifact rights fields (license, local use, redistribution). The SQLite file is opened `read_only`, `query_only=ON`, `trusted_schema=OFF`, and hashed (`sha256:`) as the catalogue revision. A configured column the table lacks is listed in `Library::unavailable` and read as `Field::Unavailable`; a value over 1,024 characters is `Field::Oversized`; table and column names are quoted identifiers checked against `pragma_table_info` |
| ELB.T02 — typed-parameter search | `Catalogue::search`, `Query`, `Range`, `Capability`, `crates/ecad/src/catalogue/quantity.rs` | KiCad values ("10k", "4k7", "4R7", "100n", "4.7 µF", "1MHz") read in the field's unit (Ω, F, H, V, A, W, Hz); a range in another unit is refused, not converted. Filters: library, text, typed range, footprint (package), logical terminal role, capabilities (symbol, footprint, 3D model, simulation model with every pin mapped, importable). Bounded: 4,096 rows scanned, 256 parts inspected, pages of at most 64 (16 by default) with `matches`, `scanned` and `truncated`. Every hit carries its inspection: revision, provenance, rights, dependencies and missing assets |
| DEB.7 — part knowledge with provenance and uncertainty | `Parameter`, `Provenance`, `Distribution` | A parameter keeps its nominal quantity, its standard uncertainty (a tolerance ±a read as a rectangular band, a/√3), its distribution tag (`Uniform` or `Unknown` when no spread is stated) and its provenance (catalogue, row revision or catalogue hash, library, key, field, tolerance field, datasheet). Contract 16's propagation (stage 124) is not here; these are its inputs |
| ELB.T03 — inert import of symbol, footprint and model artifacts | `Catalogue::fetch`, `Fetched`, `Inspection`, `Artifact`, `Presence`, `Rights`, `Permission` | Each artifact is read bounded below its library root (symbols, footprints, `3dmodels` for `${KICAD*_3DMODEL_DIR}` and `${KISYS3DMOD}`, `spice` for `Sim.Library`; plain relative paths only, symlinks may not leave the root), hashed and never executed (1 MiB; 8 MiB for 3D models; at most 8 models a footprint). A `.subckt` header is read for its terminal names; R/C/L and D devices declare `+ -` and `A K` |
| Pin mapping shown | `PinRow`, `MappingSource`, `ModelPin` | One row per logical terminal: symbol pin, name, electrical type, pad (the catalogue's `Pin Map` field, or KiCad's same-number convention, said as such), role (`None` for an electrical type the importer does not take) and model pin (`Mapped`, `Missing`, `NoModel`). Package pin numbers are not the subcircuit's terminal order (the op amp's pin 3 is `INA+`, the first terminal) |
| Permissions shown | `Rights`, `Inspection::notices`, `Package` | Rights per artifact: license, local use and redistribution, each `Allowed`, `Denied` or `NotStated`. Downloadable is not redistributable. Every missing file, unstated or denied right, missing model pin, undeclared model terminal, unmapped pad, unsupported pin type or land and unstated revision is a notice in words |
| Completion check — place and reopen offline | `catalogue::place`, `Fetched::package`, `Package::{save, reopen, part, shareable, not_shareable}` | A fetched part is placed through `Document::edit` (part and instance ids checked). Its locally permitted closure holds every present file whose local use is allowed, with its hash and redistribution right, and lists the others as withheld. `Package::reopen` checks every hash and imports the part again from the packed files, with no catalogue or library root |
| Fixture | `crates/ecad/fixtures/parts/`, `crates/ecad/src/catalogue/fixture.rs` | Authored for Lince (MIT), shipped in the binary: `parts.kicad_dbl`, `parts.sql` (3,852 bytes; four tables), `profile.json`, three symbol libraries, four footprints, two VRML models, two SPICE libraries. Parts: three 0805 resistors (passive), a red LED (polarized), a dual op amp in DIP-8 (multi-pin, three units), a 1×02 pin header (connector). Deliberate gaps: the resistors' `Power` column is absent; the resistors' 3D model redistribution is not stated; the LED's `Sim.Pins` maps only the anode and its SPICE model may not be passed on; the header's square pin 1 is a land 066's importer refuses and its 3D model file is missing; `R-100K-0805` states no revision. `fixture::build(dir)` writes it to a scratch directory and builds the SQLite file |

## Completion check, as tests (written, not run)

`crates/ecad/tests/b113.rs`:

- `a_known_part_is_placed_and_its_permitted_closure_reopens_offline` — the check: Resistance
  9.5–10.5 kΩ finds only `R-10K-0805` (revision 3, 10 kΩ ± 57.735 Ω uniform, provenance); its pins
  are 1→pad 1→`+` and 2→pad 2→`-`; its 3D model's redistribution is said to be not stated; it is
  placed in the B43 circuit (quarter turn, saved and reopened, the pin still resolves); its closure
  keeps three files, two shareable; with the catalogue closed and its directory removed the package
  reopens and imports the same part; a damaged file is refused.
- `a_missing_model_pin_and_a_denied_redistribution_are_explicit` — the LED: pin 1 (K) has no model
  pin, the D model's K has no symbol pin, its model's redistribution is denied, no simulation
  capability, still importable; four files kept, the model not shareable.
- `search_is_typed_paged_and_filtered_by_capability_and_role` — a range in volts refused, an unknown
  parameter refused, a 65-hit page refused; the unavailable Power field; paging; capability filters
  (simulation, 3D model, importable), the Reference role, text and package filters.
- `unsupported_lands_and_missing_files_stay_inspectable` — the header (only circular lands), its
  missing 3D model, the op amp's subcircuit terminals and roles, a row pinned to the catalogue hash.
- `the_catalogue_is_read_only_and_its_inputs_are_bounded` — the SQLite file is byte-identical after
  search and fetch; a database outside the library file's directory is refused; an oversized symbol
  library is refused while the row stays inspectable.

Unit tests in `catalogue/quantity.rs` (values, tolerances, notation) and `catalogue/inspect.rs`
(model paths, subcircuit terminals, pairs, references).

## Laboratory showcase

The Laboratory panel's **Parts catalogue** button (`crates/interface/src/driver/parts.rs`, wired in
`driver/panel.rs` beside the events bench) runs the flow in a thread of its own on a scratch
directory: builds the fixture, opens it read-only, searches Resistance 9.5–10.5 kΩ, fetches and
lists the resistor (pins, pads, roles, model pins, each artifact's rights, notices), places it in
a one-module circuit, saves its closure, lists the LED (missing cathode model pin, model not
shareable), says why the header is not importable, refuses a search in volts, closes the catalogue,
removes its directory and reopens the closure offline. Status: `Parts catalogue: placed R-10K-0805
and reopened its closure offline`.

Driver case `crates/interface/cases/workspace-113-parts-catalogue.case` (tag `workspace`,
registered in `BUNDLED`). Its unit test `the_showcase_places_the_part_and_reopens_its_closure_offline`
checks the same lines. **Not run.**

| Workflow | Start | Expected visible result | Replay |
| --- | --- | --- | --- |
| Find by typed parameter | Laboratory → Parts catalogue | `Search Resistance 9.5 kΩ to 10.5 kΩ: 1 of 6 scanned` | the case |
| Inspect pin mapping and permissions | the same run | `Pin 1 ~ · terminal 1 · pad 1 · Passive · model pin +`; one line per artifact with license, local use and redistribution | the case |
| Missing model pin, missing redistribution right | the same run | `Notice: symbol pin 1 (K) has no model pin`; `Notice: 3D model Lince_Round.3dshapes/R_0805_Round.wrl: redistribution not stated` | the case |
| Place, reopen offline | the same run | `Placed R-10K-0805 as R1 …`; `Reopened offline without the catalogue: 2 terminals, the same part` | the case, `b113` |

## Replay

```sh
cargo test --locked -p lince-ecad --test b113
cargo test --locked -p lince-ecad catalogue::
cargo test --locked -p lince-interface parts
cargo xtask workspace showcase <new-directory>   # the workspace cases, this one included
```

## Remaining limits

- Not compiled or run; no timing, byte or latency measurement yet (ELB.T05).
- M8.R2 asks importers of foreign files to run as WebAssembly with fuel and a memory cap; this
  importer runs in process with explicit byte, token, depth, row, field and file limits. Moving it
  into the bounded worker of 058a is integration work.
- Only SQLite through a KiCad ODBC connection string; a DSN, other drivers and remote providers
  are refused. The database must lie below the library file.
- The part's identity is the catalogue/library/key; terminals are numbered by natural pin order.
  Refresh, fork and three-way merge are stage 114.
- KiCad constructs outside 066's subset (derived symbols, alternate body styles, non-circular or
  stacked lands, slots, polygons) are refused by name; the part stays inspectable.
- A closure is a JSON payload for the persistence owner (`Package::save`); it is not yet written to
  the Workspace store, and the native editor's placement command and inspector panel are not here.
- Model terminals are checked against the `.subckt` header or the device's fixed terminals only;
  nothing is simulated, and a model's presence asserts no validated accuracy.
