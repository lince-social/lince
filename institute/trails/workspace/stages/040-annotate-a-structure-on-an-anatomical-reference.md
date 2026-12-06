# Stage 040 — handoff note (agent, 2026-12-05)

Notes beside `040-annotate-a-structure-on-an-anatomical-reference.lingua`, which agents do not
edit. Branch `stage-040`, cut from `stage-038` (coded, not merged) with `main` merged. **Nothing
here was compiled or run by the agent**: the code, the tests and the case wait for CI and the
manager's run. The stage is not passed.

**No anatomical dataset is used.** The reference is a small rights-clear region generated in code
(`lince_world::anatomy::pack_text`, declared CC0-1.0, "no third-party anatomical data"): five coarse
capsules over stage 038's fixture arm (humerus, biceps brachii, triceps brachii, radius, ulna),
the upper arm and forearm declared covered and the hand declared not covered. Its names are English
anatomical terms; its identifiers are local. D11.5's choice of a real segmented, named atlas with a
clear licence (BodyParts3D, Z-Anatomy) is **not made or verified here**: the pack format and the
code path are what such a pack would be read through.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Pack format | `crates/world/src/anatomy.rs` | `lince-anatomy 1` text: `pack ID VERSION`, `rights …`, `names …`, `limit …`, `region NAME covered|missing JOINT capsule`, `structure ID KIND CONTROLS NAME`, `detail REVISION`, then `shape ID JOINT capsule` lines. A capsule is a segment and a radius in a joint's frame. Bounded counts and size; every line refused with its number |
| Loaded on demand | same | `Reference::open` reads the header (and the detail revision the header pins); `show` reads the shapes and refuses them if their FNV-1a revision differs (`Refused::Detail`); `hide` drops them; header and annotations stay |
| Mapping to rig controls (11.T09) | same | Each structure names the rig controls it maps to: explicit, partial and many-to-many (`moved_by(joint)`; the hand's joints move nothing) |
| Two views | same | `View::Side` (along −Z) and `View::Top` (along −Y) of the posed rig. `locate(rig, pose, view, name)` gives the structure's box, middle, and what is in front of it; `pick(rig, pose, view, point)` the structure in front and those behind, front to back |
| Correspondence | same | `correspond(rig, pose, point)`: `Structure`, `Ambiguous` (several within 1 mm of each other within 5 mm of their surfaces; ids sorted), `Outside` (a covered region, nothing there) or `Missing` (a region the pack does not cover, or none: unknown, not observed absent) |
| Annotations | same | `annotate(rig, pose, target, choice, note, private)` on a structure (anchored at its middle in its joint's frame) or a point (anchored where it is, in the frame of its structure or region); an ambiguous point needs a choice among its candidates; an uncovered point is annotated with `Coverage::Missing`. Each keeps pack, version and detail revision (source), structure, joint and anchor, rig revision and pose, coverage, private flag and note. `place` follows the pose through the joint, with the detail hidden. `annotations_text` / `read_annotations` keep them (shortest exact numbers, escaped notes); `restore` and `recover` (`Recovered`, `PackChanged`, `StructureMissing`, `RigChanged`) after a reopen |
| Fiote context (017's handoff) | same | `context(disclose)`: the pack, its rights, units, regions and coverage, every structure with its id, kind and controls, and the annotations, private notes withheld unless disclosed |
| Laboratory | `crates/interface/src/driver/anatomy_reference.rs`, `driver.rs`, `driver/panel.rs` | "Anatomy reference", a bench in its own row after "Fault bench": the pack, coverage, detail on demand, the biceps in the side and top views, three annotations (structure, ambiguous point with a choice, the uncovered hand), the detail hidden with the ulna note following a 90° elbow, and the notes written to a scratch file, read back and recovered |
| Driver case | `crates/interface/cases/workspace-040-anatomy-reference.case`, in `BUNDLED`, tag `workspace` | The bench's status and lines |

## Completion check

| Check | Covered by |
| --- | --- |
| Find the structure in two views | `lince_world::anatomy::tests::a_structure_is_found_in_two_views_annotated_hidden_and_recovered` (the biceps in front in both views with the elbow at 45°, picked back at its middle; from above the humerus and the triceps behind it; the ulna behind the radius from the side and in front from above); `driver::anatomy_reference::tests`; the case |
| Hide the detail, reopen and recover the annotation | the same test: with the detail hidden `locate` is refused while the three annotations stay and follow a 90° elbow; written and read back equal, restored in a newly opened reference, each `Recovered`; a pack version without the ulna gives `StructureMissing` and `PackChanged`; the longer-forearm rig gives `RigChanged` |
| Show missing or ambiguous correspondence on an unsupported region | the same test: a thumb point is `Missing(Some("hand"))` and its annotation's coverage is missing; a point between the radius and the ulna is `Ambiguous(["S04", "S05"])`, refused without a choice and annotated with one; a point far from the arm is `Missing(None)`; a point in the forearm away from both bones is `Outside("forearm")` |
| Pack integrity and mapping | `the_pack_pins_its_detail_and_maps_structures_to_controls` (a changed shape refused by `show`; controls many-to-many and partial; bad pack and annotation texts refused at their lines; an unknown structure; a control character in a note) |

## Not done, and places unsure to compile

- Not a real atlas (see above); no male/female packs; no sectioning, layer isolation or joint
  measurements; no spatial rendering of the structures (the bench prints lines; 038's 2D side
  view is not extended).
- Picking is by capsules in two orthographic views; the shapes are not meshes.
- Annotations live in their own text file, not on the one store.
- Unsure: the slice patterns over `&[&str]` in `read_header` and `read_annotations` (string literal
  patterns and `&&str` bindings); the `shape_of` closure returning a reference borrowed from the
  detail inside `annotate`; `Err(why @ Refused::Ambiguous(_))` in the bench.

## Replay

```sh
cargo test -p lince-world -- anatomy
cargo test -p lince-interface -- driver::anatomy_reference
lince-interface drive crates/interface/cases/workspace-040-anatomy-reference.case
```

Observed: not run.
