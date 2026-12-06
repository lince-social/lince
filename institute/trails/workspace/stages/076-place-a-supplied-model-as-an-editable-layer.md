# Stage 076 — handoff note (agent, 2026-12-05)

Notes beside `076-place-a-supplied-model-as-an-editable-layer.lingua`, which agents do not edit.
The stage is **not passed**. The code was written without compiling or running it (the swarm's
rule; CI compiles and tests `stage-*` pushes), so nothing below has been measured or observed yet.

## What was built

| Item | Where | Notes |
| --- | --- | --- |
| The glTF importer rebuilt so that every element keeps its identity (D09.1) | `crates/world/src/model/elements.rs`: `import_source`, `Source`, `Node`, `Primitive`, `ElementKey` | Every node is kept by its glTF index, and every triangle primitive by its node and its index in the mesh. A mesh two nodes share gives each node primitives of its own. Hierarchy, materials, textures and images are kept; an image is kept by its BLAKE3 digest and media type (no pixels decoded, no codec linked). A node whose frame is rigid with a uniform scale keeps it as a z-up `Pose` in metres, with its geometry in that frame. A sheared, mirrored or unevenly scaled node keeps the model's frame, with its geometry baked into it. `Source::asset()` gives one mesh per primitive instead of one per material. `model::import` (flattening, merged per material) is unchanged for the Stage's models. |
| Bounded importer (D09.6, M8) | `elements::METHOD` (`world.import-gltf`), `elements::method`, `encode`/`decode`; registered in `lince_interface::WORKER_METHODS` (`lib.rs`, used by `development` and `product::bounded_worker`) | The importer reads bytes only: a GLB, or a glTF whose buffers and images are data URIs. It never reads a file. The answer travels in the worker's one frame. `decode` checks every count against the bytes left, the geometry's indices and lengths, and the hierarchy. The host compares the digest with its own. |
| A pinned source as an editable layer (09.T01) | `crates/world/src/imported.rs` | **Definitions:** one per node and one per primitive, plus one for the whole model. Their ids are derived from the source digest and the element key, so a second import of the same source reuses them (`ensure`). Each names the source as its publisher (`source_id`, the pin). **Copies** are placements of the model definition (`place_copy`). **Edits:** `edit` takes an explicit `Target` (the source, which is refused as pinned, or one element of one copy) and an `Edit`: hide or show (`DocOp::Hide`), place (an override of that element's pose), or an overlay (an authored definition placed in the copy's frame where the element stands). **Inspection:** `source_elements` lists the source's elements; `inspect` shows each copy element by element (hid, moved, hidden, pose, texture, box) along with its overlays. **Storage:** `SourceStore` keeps one file per digest, checked when read, and finds a digest from the pin. |
| Hidden occurrences in the model document | `crates/scene/src/doc.rs` (`Placement::hidden`, `DocOp::Hide`, validation), `doc/nest.rs` (`Placement::hides`, `Document::hidden`) | An occurrence hidden in one placement hides what is below it. It never touches the shared definition or the other placements. |
| The one store carries them | `crates/journal/src/model/codec.rs`, `tree.rs` | **Op tags:** 28 is a hide; 29 and 30 place or remove a placement with hidden paths (the placement as written by tags 10 and 11, then its hidden paths). A placement that hides nothing is still written with tags 10 and 11, byte for byte as before. **Leaf column 15:** hidden paths, written only by a leaf where some row hides something, so existing revisions do not change. Field tag 13 is not used. |
| Laboratory entry | `crates/interface/src/driver/editable_import.rs`; "Editable import" on the Laboratory panel, after "Update a library part" | The kiosk fixture is imported in a bounded worker started from this program. Its two copies go on the one store. The source refuses an edit. Copy B hides Sign, raises Roof by 0.25 m, and gets an Awning overlay above Counter. The store is snapshotted and reopened, the source is found again by its pin and imported again, and the source, copy A and copy B are each inspected separately. |

## Fixture

`elements::fixture()` is generated in code and nothing is downloaded. It is a kiosk of five nodes:
- Kiosk is the root.
- Roof sits under Kiosk and has two primitives: Tiles, textured with image 1, and Painted wood.
- Counter sits under Kiosk.
- Sign sits under Kiosk, turned a quarter about glTF's up axis, and is textured with image 2.
- Lamp sits under Roof and is scaled unevenly, so its geometry is baked.

Counter and Lamp share one mesh. Every primitive is the same unit quad. The two images are 70-byte 1 × 1 PNGs in data URIs.

## Tests (not run)

- `crates/world/src/model/elements.rs`:
  - Completion check 2 on the importer: 10 elements, all distinct and identical on a second import; a shared mesh gives two primitives; textures are kept with distinct image digests.
  - Frames and model-space points: Roof, the turned Sign, the baked Lamp.
  - One mesh per primitive.
  - The worker's answer reads back equal; a truncated or padded answer is refused, and so is a file reference.
- `crates/world/src/imported.rs`:
  - `two_copies_of_one_base_one_edited_reopened_and_inspected_apart` (completion check 1). Two copies go on a real `ModelStore` in a temporary folder. The source refuses an edit; B hides Sign and raises Roof. The store is snapshotted, reopened at the same revision, and the source is found by its pin.
    - The definitions are exactly as imported.
    - Copy A shows 5 of 5 primitives, all shared, at the source's points.
    - Copy B shows 4 of 5. Sign is hidden by its own hide; its primitive is hidden but shared. Roof is moved. Tiles, Painted wood and Lamp move 0.25 m up with Roof and stay shared. Counter is shared, 4 m along.
  - `an_override_aims_at_one_element_and_leaves_its_siblings_shared` (completion check 2 on the document).
    - Ids are distinct per element; the texture names and digests are right.
    - An override of Roof · Tiles moves only that primitive. Every other element keeps its box and stays shared, and the definitions are untouched.
    - An overlay stands 1.2 m above Counter in the copy's frame. Hiding a whole copy is refused.
- `crates/scene/src/doc.rs`: an occurrence hidden in one placement stays shown in the other; a stale hide is refused; the inverse undoes it.
- `crates/journal/src/model/codec.rs`: tags 28, 29 and 30 read back; a placement that hides nothing keeps tag 10.
- `crates/journal/src/model/tests.rs`: hidden occurrences read back from the log and from a snapshot (column 15).
- `crates/interface/src/driver/editable_import.rs`: the showcase with the importer in this process (a test binary does not answer as a bounded worker).

Driver case `crates/interface/cases/workspace-076-editable-import.case` (tag `workspace`, in `BUNDLED`).

## Replay

```bash
cargo test -p lince-world model::elements
cargo test -p lince-world imported
cargo test -p lince-scene doc::
cargo test -p lince-journal model::
cargo test -p lince-interface editable_import
cargo xtask workspace showcase <new-directory>   # runs the workspace cases, this one included
```

## Remaining limits

- Nothing compiled, run or measured: no import time, worker peak or answer size recorded.
- **Splats (D09.5) are not covered:** no per-occurrence mask, regional replacement, depth compositing or picking proxy over `crates/world/src/splat`.
- The bounded importer takes self-contained files only (a GLB, or a glTF with data URIs). A glTF whose buffers or images sit beside it is refused rather than given to the worker as more inputs. The answer must fit in one worker frame (about 1 MiB), so large models need outputs written to staging.
- **What the element importer skips:**
  - It does not add back faces for double-sided materials.
  - It ignores vertex colours, samplers and texture transforms.
  - Images are identified by digest only, never decoded or drawn.
  - Only the copy's frame is drawn here; the copies are inspected as data, not shown in a spatial view.
- The document records the pin as a 128-bit id derived from the digest. The full digest is the file's name in the `SourceStore`, where it is checked.
- **Overlays:** an overlay's frame parent is the copy's placement, because the document parents placements only to placements. Its pose is computed where the element stands when it is added, so it does not follow a later override of that element.
- **Not part of this stage:** reimport correspondence (D09.2, stage 078), overlay and side-by-side views with shared or independent cameras, and source-age display.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
