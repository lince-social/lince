# Stage 038 · Bind a surface to a rig

Notes beside `038-bind-a-surface-to-a-rig.lingua`, which agents do not edit. The stage is **not passed**. The code was written without compiling or running it, as the swarm's rule requires; stage CI compiles it. No figure below has been measured or observed yet.

## What was built

D11.1 skinning, in `crates/world/src/skin.rs` and `crates/world/src/skin/`. It is pure Rust and adds no dependency.

| Item | Where | Notes |
| --- | --- | --- |
| Rig, rest frames, pose, forward kinematics | `skin/rig.rs`: `Rig`, `Joint`, `Xform`, `Pose` | Joints are kept in parent order, at most 256 of them. A rest frame is rigid and has no scale. A pose turns each joint about its own origin. It is runtime state and never rewrites the rig or the bind. Limits and IK belong to stage 037. |
| The bind | `skin/bind.rs`: `Bind`, `Influence`, `Morph`, `Driver`, `Attachment` | Each bind is tied to one rig revision and one topology revision. It keeps the reference surface it was bound to, one inverse bind frame per joint, up to 4 influences per vertex, sparse morph offsets (a corrective can be driven by a joint's bend) and rigid attachments with a radius. |
| Validation (11.T07) | `Bind::validate`, `Surface::validate`, `Rig::validate` | Checks joint indices, finite nonnegative weights summing to 1 (±1e-4), repeated joints, the admitted influence count, finite unit bind frames, morph order and range, and driver and attachment joints. |
| Weight and region edits | `Bind::set_weight(rig, region, joint, weight)` | The other influences are rescaled so the weights still sum to 1. A vertex with no other influence gives the remainder to the joint's parent. |
| Deformation | `Bind::deform` | Morphs are applied first, then linear blend skinning. It refuses (`Refused`) unless the bind is valid, of the rig's revision and of the surface's topology. |
| Stale and ambiguous binds | `skin/topology.rs`: `check`, `correspond`, `Offer`, `repair`; `Bind::rebound` | A changed rig gives `StaleRig` and offers a rebind. A changed topology gives `StaleTopology` with an offer for each new vertex: `Same` old vertex, `Between` old vertices (blended influences), `Ambiguous` (equally near places whose influences differ) or `Far` (more than 5 cm). `repair` is explicit. It refuses an ambiguous vertex that has no choice, and it refuses vertices out of reach. Nothing is remapped automatically. |
| Revisions and reload | `skin/text.rs`, `skin::Revision` | The rig and the bind each have a line-based text form. Numbers use their shortest exact form, so a reread gives the same bits. Reads are bounded by counts and size. A revision is FNV-1a 64 of the text form. That is enough to name a character's revisions, but it is not a security digest. |
| Conservative bounds | `skin/bounds.rs`: `JointSpheres`, `Aabb` | There is one sphere per joint in the joint's frame. It covers the influenced vertices plus their largest possible morph offset, and the attachments' spheres. Each frame, the spheres are carried by the posed joints and the box around them is the bound. The module doc gives the convex-hull argument. Deformation divides each vertex's weights by their sum, so the argument holds. |
| GPU streams and budget | `skin/gpu.rs`, `crates/world/shaders/skin.wgsl` | Each vertex has a rest `vec4<f32>` (16 B), packed influences (12 B: four joint bytes and four unorm16 weights that sum to exactly 65,535) and a posed `vec4<f32>` (16 B), so **44 B per skinned vertex on the GPU**. Each joint adds a 64 B palette matrix, and each morph offset adds 16 B in the source. `skin_packed` is the shader's arithmetic run on the CPU. The compute shader is validated by naga in a unit test, but no Stage pass runs it yet. |
| Fixture | `skin/fixture.rs` | An arm with five joints (shoulder, elbow, wrist, thumb, finger). The surface has 152 vertices: an arm tube of 13 rings × 8 and two digits of 4 rings × 6. Weights blend smoothly across the elbow and the wrist. It has an elbow corrective (3 offsets, full at 90°) and a bracelet. There are two topology edits: an edge loop at 0.325 m, and a bridge between the digits whose middle vertex is as near the thumb as the finger. There is one rig edit (a longer forearm) and the clip "Wave" (31 frames). |

Accepted rig and bind revisions are kept together on the one store by `crates/interface/src/driver/rig/accepted.rs`, using `lince_journal::model::ModelStore`. Accepting first writes both text payloads, named by revision, under `payloads/`. It then makes one edit. That edit defines the rig revision, unless the store already holds it. It defines the bind revision as a definition that requires that exact rig definition. It moves the character's single placement to the new bind. The store refuses to undefine a rig that a bind requires (`DocError::InUse`), so the pair cannot be split, and earlier pairs stay as history. Reloading reads the placed bind and the rig it requires, then checks each payload against the revision named by its definition. The store codec was not changed: no new op tags, Field tags or columns.

## Completion checks (unit tests, not run)

`crates/world/src/skin/tests.rs`:

- `editing_a_weight_posing_the_joint_and_inspecting_the_deformed_region` edits the elbow ring's weights from 0.5/0.5 to 0.2/0.8 and bends the elbow 90°. The upper arm stays still, the forearm turns rigidly with the elbow, and the edited ring blends 0.2/0.8. 102 of 152 vertices move: the elbow ring's two vertices on the bend axis stay put. (The first CI run expected 104, which missed them; the code was right.) The corrective moves only its 3 vertices, and the bracelet follows the wrist. The test also covers the parent fallback and the refusals for an out-of-range joint and a NaN weight.
- `the_fixture_binds_and_its_text_reads_back_with_the_same_revisions`: the rig and bind read back from text equal to the originals, with the same revisions.
- `a_new_edge_loop_makes_the_bind_stale_and_its_repair_is_only_an_offer`: deformation refuses, and the offer finds all 152 old vertices (reordered) plus 8 between. The loop ring blends to the weights expected at 0.325 m. The bind stays stale until `repair`. Old vertices then deform exactly as before.
- `an_ambiguous_vertex_needs_a_choice_before_the_repair`: the bridge's vertex 152 has two candidates (thumb, finger). The repair is refused without a choice and refused with a bad choice. Choosing the finger gives weight 1 on the finger. A vertex 2 m away is `Far` and refused.
- `a_rig_edit_makes_the_bind_stale_until_it_is_rebound`, and `invalid_binds_and_texts_are_refused`.
- `bytes_per_skinned_vertex_are_reported_and_the_packed_streams_skin_alike`: 44 B per vertex, 3 morph offsets, 5 joints. Every packed vertex sums to 65,535. The packed CPU skinning matches the reference within 0.1 mm on every clip frame. The WGSL validates.
- `the_bounds_hold_every_pose_of_the_fixture_clip`: every vertex of all 31 frames, with the corrective on and off, plus the bracelet's sphere, lies inside the carried-sphere box. The test also checks that the clip leaves the rest box. The same holds for the repaired looped bind.

`crates/interface/src/driver/rig/accepted.rs` tests that the pair is accepted together, that accepting it twice writes nothing, and that a second bind revision is kept. Reload gives back the edited rig and bind. The store refuses to drop the rig. A stale pair is refused, and a changed payload is reported on reload. `crates/interface/src/driver/rig.rs` runs the editor's own lines through the same flow.

## Laboratory showcase

The **Rigged arm** (`crates/interface/src/driver/rig.rs`) is on the Laboratory shelf (button "Rigged arm") and in the store (Castles). It is drawn with the existing look: a panel, ordinary buttons and status lines. The "Deformation view" shows the arm from the side. Each vertex is a dot, darker where the chosen joint has more weight. The chosen region is blue, the bracelet is a ring, and the moving bounds are a box.

- Pose: "Joint", "Bend 15°", "Unbend 15°", "Rest pose".
- Weights: "Region", "More weight", "Less weight", "Corrective".
- Store and clip: "Accept bind", "Reload", "Check clip bounds".
- Topology and rig edits: "Insert an edge loop", "Bridge the fingers", "Lengthen the forearm", "Restore surface".
- Repair: "Next choice", "Accept repair".

While the bind is stale, the view keeps the last valid result. The store folder is `$TMPDIR/lince-laboratory-rig-<placement id>`.

Driver case `crates/interface/cases/workspace-038-rig-bind.case` (tag `workspace`, registered in `BUNDLED`) runs these steps:

1. Open the arm and accept the bind.
2. Add weight on the elbow ring.
3. Bend the elbow to 45° and inspect the deformed region.
4. Reload: the weights are the accepted ones again.
5. Insert an edge loop: the bind goes stale, then accept the repair (160 vertices).
6. Bridge the fingers: the bind is ambiguous and the repair is refused. Choose the finger and the repair goes through.
7. Check the clip bounds: all 31 poses are inside.

## Replay

```bash
cargo test -p lince-world skin::
cargo test -p lince-interface driver::rig
cargo xtask workspace showcase <new-directory>   # the workspace cases, this one included
```

## Remaining limits

- Nothing has been compiled, run or measured. The 44 B figure is the layout's arithmetic. CPU and GPU skinning times, upload peaks and the D11.10 "ten times the fixture" count are not recorded.
- The compute shader is not wired into a Stage pass, and the skinned surface is not drawn in a spatial view. Deformation runs on the CPU, and the Laboratory shows a 2D side view.
- Normals are not skinned. Twist collapse is not addressed (no optimised centres of rotation). Only linear blend skinning with corrective shapes is supported.
- Correspondence is brute force over the old vertices and triangles, which is fine for the fixture. Large surfaces need the BVH. Rebinding to a rig with another joint count needs a joint map and is refused.
- glTF skin, morph and clip import and export (the rest of 11.T07), pose-tested low-poly variants, and the mechanism or second body of 11.P02 are not done. The clip is a fixture of sampled poses, and stage 039 owns authored clips.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
