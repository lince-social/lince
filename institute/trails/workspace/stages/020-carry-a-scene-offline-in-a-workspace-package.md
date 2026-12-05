# Stage 020 — handoff note (agent, 2026-12-05)

Notes beside `020-carry-a-scene-offline-in-a-workspace-package.lingua`, which agents do not edit.
The stage is **not passed**: the code was written without compiling or running it (the swarm's
rule); CI compiles, lints and tests it. Nothing below is measured yet. Built on stage 019a's branch
(`stage-019a`, its provider) merged with `main` (005c included).

## What was built

The mechanism is in `crates/world/src/package/` (one line added to `crates/world/src/lib.rs`).
`lince-world` gains `blake3 = "=1.8.7"` (already locked through `lince-journal`) and, as
dev-dependencies, `lince-journal` and `tempfile`; `Cargo.lock` was edited by hand for these three
edges. The crate does not depend on the store: the one store's tree comes in through the
`DocumentForm` trait, which the Program implements with `lince_journal::model::tree`.

| Design item | Where | What |
| --- | --- | --- |
| D06.1 Pack, M1.R8 | `package/pack.rs` | Header-first pack: magic, version, count, root digest, table digest (80 bytes), then a table of hash, offset, length (48 bytes an entry) sorted by hash, then the blobs in table order. Canonical: the same blobs give the same bytes. `Pack::open` memory-maps it (`memmap2`, read-only, written whole then renamed), checks header and table without touching a blob, and `locate` is a binary search of the mapped table. Read by ranges (`RangeSource`, `Index::read`), the header and the table are two exact reads and every blob after that is **one range read**. Every blob is checked against its digest whenever it is taken |
| Directory form (stays first) | `package/dir.rs` | A folder with `root` (64 hex digits) and `blobs/<digest>`; names only ever made from digests; written whole (temp, sync, rename); links, folders and non-digest names are not part of the package |
| M1.R7 one hash | `package.rs` | Every blob is named by BLAKE3 of its bytes, the identity of the one store's chunks and of `iroh-blobs`; payloads over 16 KiB (`CHUNK`, iroh-blobs' chunk group) are stored as 16 KiB chunks, the whole payload's digest kept in the manifest and checked after joining |
| 06.T05 profile and permitted closure | `package/export.rs`, `package/manifest.rs` | From the profile's scene: the definitions its placements use (through slots and `requires`), the source documents of those definitions (and theirs), the payloads of the objects used and of the scene at the profile's levels and purposes. A grant (`Rights`: public < shared < private) admits items at or below it; a denied source document or payload is left out whole. The report names everything left out (denied, outside the profile, not held) and the credits; the manifest only counts left-out items, so neither their names nor their digests are in the package (06.P02's "no mixed-rights whole-pack disclosure") |
| D05.2 Payloads | `package/fixture.rs`, `package/open.rs` | The carried payloads are stage 018's tile products in their 12-byte-vertex byte form (`tileset::payload::encode`); on open each goes through the checked decoder (`tileset::payload::decode`, B15 rules) before it counts as opened |
| Offline reopening, zero requests | `package/open.rs` | `open(blobs, gate, form)`: every blob from the package first; only a missing one is asked of the `Gate`, which refuses while `Access::Offline` before anything is sent and counts what it was asked and what it sent; the peer behind it (`RemotePack` over a `Counted` source) counts what reached it. Documents are read back through the one store's tree, so the scene reopens at the revision it was exported at. A missing or damaged dependency is a `Missing` entry: what, digest, size, required or not, why, and what to do |
| D06.3 Transfer | `package/transfer.rs` | `transfer(source, staging, gate)`: the sender's header and table once (kept in the staging folder as `transfer.index` until done), the manifest first, then one verified range per blob into the staging folder (the directory form as far as it has come). A resumed run reads the kept index, keeps every blob already stored (checked again) and asks only for the rest. A range whose bytes do not match is not stored and is asked again on resume. Offline: refused before any read. `Cut` (a connection that drops) and `Garbled` (a damaged path) are the test senders |
| B15 hostile packages (nongeographic subset) | `pack::validate`, `Manifest::decode`, `DirPackage` | Refused: short file, wrong magic or version, a count past the bound or past the file, a table not matching its digest, a repeated or unsorted entry, an offset into the header or with a gap, a length past the end or overflowing, bytes after the last blob, a root not in the table; manifests cut short, with trailing bytes, counts larger than their bytes, texts over 256 bytes, payloads over 64 MiB or split into another number of chunks than their length gives, no scene, a document without its header chunk; directory roots that are not exactly one lowercase digest (`../../etc/passwd`, upper case, a newline) |
| Showcase | `crates/interface/src/offline_package.rs`, `crates/component-hosts/src/lib.rs` (`OfflinePackagePage`), `crates/workspace/src/edit.rs`, `crates/interface/src/window.rs`, `crates/interface/src/lib.rs`; steps in `package/scenario.rs` | The "Offline package" section of the edit panel's Workspaces tab |
| Driver case | `crates/interface/cases/workspace-020-offline-package.case`, `crates/interface/src/driver/suite.rs` | tagged `workspace`, registered in `BUNDLED` |

**The fixture** (`package/fixture.rs`): stage 005c's bracket assembly placed twice, plus a washer
imported from the example parts library (public, credited CC0), a drilling jig imported from the
owner's workshop notes (private) and a spare bolt defined but placed nowhere. Payloads: a ground
height layer of 129 × 129 samples (21 tiles in three levels, level 0 required), a box-mesh surface
each for the bracket, screw and washer (required), the jig (private) and the spare bolt (unused),
and a 100 KiB raw scan of the bracket at level 1 (seven chunks). The profile "Carry the bracket
scene": grant shared, to level 1, for drawing. It carries the scene and the library documents, 5
ground tiles, the three surfaces and the scan; it leaves out the notes and the jig's surface
(denied), level 2 and the spare bolt (outside the profile).

## How to replay

```bash
cargo test -p lince-world package
cargo test -p lince-interface offline_package
cargo xtask workspace showcase <new-directory>      # includes workspace-020-offline-package.case
```

In the program: Laboratory → **Showoff workspace** → Edit → **Workspaces** → **Offline package**
→ **Export the scene package**, **Inspect the package**, **Open it with the network off**,
**Remove a required payload**, **Locate one payload**, **Interrupt and resume a transfer**. Each
step runs in its own thread; its report replaces "Offline package status". The package is written
to `showoff-offline-package/` in the Program's data directory (`bracket-scene.lince-workspace`,
the packed form; `bracket-scene/`, the directory form; `without-ground.lince-workspace`;
`staging/`), replaced by each export.

| Completion check | Unit test (`crates/world/src/package/tests.rs`) | Case step | Expected |
| --- | --- | --- | --- |
| Inspect the package | `the_profile_carries_its_permitted_closure_and_nothing_else`, `both_forms_hold_the_same_package_and_reopen_offline_with_no_request` | "Inspected the package" | memory-mapped; every blob matches its digest; manifest lists 2 documents and the selected payloads; denied 2, outside 17 (16 level-2 tiles and the spare bolt), not held 0; directory form equivalent (same blobs, bytes, root); withheld items in either form 0; the pack is byte-identical to `pack::encode` of the same blobs |
| Open the supplied scene offline | `both_forms_hold_the_same_package_and_reopen_offline_with_no_request` | "Opened the package offline" | both forms usable, nothing missing; gate asked 0, sent 0, peer reads 0; the scene and library documents equal the exported ones and the scene hashes to its exported revision; every tile payload decodes |
| Remove a required payload: actionable missing-dependency result | `a_missing_required_payload_is_reported_with_what_to_do` | "Removed a required payload" | the ground's level-0 tile removed from the directory form and from a pack copy: not usable, one required `Missing` with its digest and size, "the network is off, so it was not requested", "Turn the network on and open the package again … or ask for a package exported with it"; 0 sent, 0 peer reads. An optional chunk missing leaves it usable with a visible gap. With the network on the gate fetches the tile (the index once, in two reads: header and table; then one range a blob) and the package is usable |
| Locate one payload with a single range read | `one_range_read_locates_a_payload` | "Located one payload with one range read" | index: 2 reads of exactly header + table bytes; the bracket surface: 1 range read, matches its digest, decodes as a tile; the mapped pack locates the same range |
| Interrupt and resume a transfer: chunks verify by hash, nothing fetched twice | `an_interrupted_transfer_resumes_without_fetching_anything_twice`, `a_damaged_range_is_refused_and_fetched_again`, `an_offline_transfer_sends_nothing` | "Interrupted and resumed a transfer" | cut at 40 % of the pack: interrupted with some blobs stored and the index kept; resumed: index not read again, the stored blobs kept, the rest fetched; all ranges distinct and non-overlapping, delivered bytes = index + blobs exactly; the staging folder opens offline, usable. Garbled ranges are never stored and are fetched on resume; offline, nothing is read |
| B15 hostile inputs | `hostile_packs_are_refused_before_any_blob_is_read`, `hostile_manifests_are_refused`, `hostile_directories_are_refused_or_ignored` | — | as listed above; a damaged blob inside a valid layout is never given out and opens as a required `Missing` |

## Limits and open points

- **Not compiled, not run, not measured.** Places most likely to need a fix from CI: closure
  coercions to `fn(&Reason) -> bool` in `export.rs`/`scenario.rs`; the `take` closure in `open.rs`
  passed as `&dyn Fn(&Hash) -> Result<…>` (higher-ranked); `Index::read_with`'s `&mut dyn FnMut`
  closure in `transfer.rs` with its `Cell<Option<Refused>>`; the `Gate<'a>` lifetimes with
  `Some(&remote)` coercing to `Option<&dyn Remote>`; the test's exact counts (2 denied, outside =
  level-2 tiles + 1, 4 level-1 ground tiles assumed equal to the catalogue's) and that the ground's
  level-0 tile may be one blob or several (the assertions use its blob count).
- **The blob path is a trait, not iroh yet.** `RangeSource` and `Remote` stand where
  `crates/engine/src/blob_sync` and `iroh-blobs` will serve a peer's pack; the identity is the
  same (BLAKE3 of the bytes) but no iroh connection is opened here, and verification is per blob
  (≤ 16 KiB chunks), not bao outboards inside a blob. Wiring the gate to the engine's real network
  switch (06.X01's reservation arithmetic, persistent counters) is for 083/086/089.
- **Profiles and rights are the fixture's.** Rights are a three-level label on documents and
  payloads; grants compiled from the trust crates (SH.R3's field masks per principal) do not feed
  it yet. Definitions inside the scene document that come from a denied source stay in the scene
  (their rows are the scene's own); only the source document and the payloads are withheld.
- **Not in the inspector's own Save/Open.** The scene documents come from the fixture and are
  hashed through the one store's tree; exporting the inspector's live one-store document, an import
  control, attribution/loss review through native controls beyond the status text, `cargo xtask`
  inspection/validation commands and canonical vectors files are still to do (06.T05's rest).
- **Pins (M1.R9).** An offline selection is not yet registered as a pin with a collector (there is
  no collector); the S3-FIFO cache of stage 019 still holds values in memory, not in package files.
- **Scale.** The fixture is small (about 40 blobs, a few hundred KiB); the ten- and hundred-times
  runs and encoded/decoded/staging peaks (06.P02's measurements) are not taken.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
