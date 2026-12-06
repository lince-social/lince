# Stage 042 — handoff note (agent, 2026-12-05)

Notes beside `042-keep-a-character-controllable-while-anatomical-detail-unloads.lingua`, which
agents do not edit. Branch `stage-042`, cut from `stage-040` with `stage-039` and `stage-041`
merged (neither on main yet; one conflict each in `driver/suite.rs` and `driver.rs`, both sides
kept). **Nothing here was compiled or run by the agent**: the code, the tests and the case wait
for CI and the manager's run. The stage is not passed. The anatomy is stage 040's pack generated
in code; no dataset is read. No codec entries were added.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Independent selection (11.T10) | `crates/world/src/character.rs` | `Profile { coverage: Surface | Anatomy, appearance: Low | High, calculation: None | Kinematic }`, chosen per view; `Profile::payloads` maps it to the payloads it needs (low proxy or skinned surface, plus the anatomy detail) |
| Shared demand and admission (D05.5) | same | `Slabs`: a fixed-capacity slab pool (4 slots of 16 KiB here), one payload a slot; admission only asks for a free slot; a resident payload gains a demand instead of a copy; `release` frees the slot on the last demand and gives the bytes. A view's payloads are admitted together or not at all |
| Character | same | `Character::fixture(owner)`: stage 038's rig and bound surface (shared, never rewritten; `Budget` gives the bytes), stage 039's sampled clips in a `Motion` domain with one occurrence `walker`, stage 040's `Reference` (header resident, detail on demand). `open(viewer, profile, distance)` and `close(view)` (returns `Released { bytes, slots, detail }`; the reference's detail is hidden with the last anatomy view). The occurrence is kept at the full rate while a kinematic view is near it, else put beyond the full-rate reach |
| Authority (016's grants) | same | `Grant { anatomy, private, control }` per viewer: anatomy coverage, private annotations and Fiote's context with private notes need the grant; `control` drives the occurrence only for its owner with control ("seeing the character gives no control of it") |
| Inspection and annotations | same | `inspect(view, name)` locates a structure on the occurrence's current pose (needs an anatomy view); `annotate(viewer, pose, target, note, private)` through stage 040; `context(viewer)` is Fiote's context with private notes withheld unless granted |
| Edited pose | same | `pose_text` / `read_pose`: the rig revision and each joint's rotation in shortest exact numbers |
| Budgets (D11.10) | same | `budgets(n)`: bytes per skinned vertex (44), the bound surface's bytes per vertex with morph offsets and palette, joints (5), and occurrences at the full rate with `n` occurrences 5 m apart: 1 of 1 on the fixture, 5 of 10 at ten times. These are counts and layout arithmetic, not timings |
| `anatomy::Reference::detail_bytes` | `crates/world/src/anatomy.rs` | The bytes the detail's lines take, admitted as the anatomy payload |
| Laboratory | `crates/interface/src/driver/character_detail.rs`, `driver.rs`, `driver/panel.rs` | "Character detail", beside "Anatomy reference": the whole check in lines |
| Driver case | `crates/interface/cases/workspace-042-character-detail.case`, in `BUNDLED`, tag `workspace` | The bench's status and lines |

## Completion check

| Check | Covered by |
| --- | --- |
| Walk a low-detail occurrence while another viewer inspects its anatomy | `lince_world::character::tests::a_low_detail_walker_while_its_anatomy_is_inspected_then_released_and_recovered` (the owner's low-proxy kinematic view, Walk entered by the owner and refused to the inspector; the inspector's anatomy view admits the skinned surface and the detail; the visitor is denied the anatomy and shares the proxy; after 1 s at least 60 updates, and the biceps found in front on the walking pose) |
| Close the detailed view, measure release | the same test: `Released { bytes: skinned + anatomy, slots: 2, detail: true }`, only the proxy resident, and the walk goes on (at least 30 more updates in 0.5 s); closing every view leaves nothing resident |
| Recover the edited pose and annotation after reopening | the same test: the owner's private annotation on an edited pose (elbow 60°), withheld from the inspector's context; the pose and the annotations written and read back, the pose equal, the annotation `Recovered` against a newly made character and placed where it was |
| Budgets, admission, independence | `budgets_slab_admission_and_independent_choices` |

## Not done, and places unsure to compile

- Nothing is drawn: the payloads are byte counts of the real layouts, not GPU buffers; no measured
  release of device memory, no timing. Per-view budgets are distance and rate only.
- One occurrence and one character; hosted presence is the grants only (no network path).
- The slab pool admits by free slot alone; the disk cache's frequency-aware admission (W-TinyLFU or
  S3-FIFO) is not part of this stage.
- Unsure: `Slabs::release`'s `find(|s| s.is_some_and(..))` over `iter_mut` (copies the `Option`
  out of a `&&mut`); `views()` returning `impl Iterator` borrowing `self`; `Result::cloned` in
  `Character::annotate`.

## Replay

```sh
cargo test -p lince-world -- character
cargo test -p lince-interface -- driver::character_detail
lince-interface drive crates/interface/cases/workspace-042-character-detail.case
```

Observed: not run.
