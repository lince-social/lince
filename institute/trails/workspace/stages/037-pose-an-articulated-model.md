# Stage 037 — handoff note (agent, 2026-12-05)

Notes beside `037-pose-an-articulated-model.lingua`, which agents do not edit. Branch `stage-037`,
cut from `stage-034` (relations, the least-squares core, the bench Castle) with `origin/stage-036`
merged in (the supplied character; its conflicts with the newer main were resolved keeping both
sides) and `origin/main`. **Nothing here was compiled or run by the agent** (the swarm's rule); the
stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Chains of stable links | `crates/scene/src/doc/rig.rs`: `Chain`, `chain` | An articulated model is a stage 034 assembly whose links each hold one joint to their frame parent. `chain(doc, end, effector)` walks from a link up to the first part with no single joint (the root); the end effector is a point on the last link. `values`, `bounds` (the limits, else the widest range), `within`, `effector` (forward kinematics through `relation::joint_pose`). |
| Reference pose | `rig::reference` | Every coordinate at zero, the pose the models are authored in; the fixtures start there. |
| Forward posing | `relation::pose` (stage 034) | One joint's coordinate set numerically, the link's pose solved on the core, written by the author. |
| Two-bone closed form (D11.2) | `rig::two_bone` | Two revolute joints about parallel axes, the effector in their plane: the law of cosines in the first joint's frame, both elbow solutions tried, the one within the limits nearest the current coordinates kept. One step. A target out of the plane, past the reach or inside the inner radius, or reachable only behind the limits, is unreachable with the distance left; the current coordinates are kept. |
| Chains (D11.2, D10.5) | `rig::reach`, `lsq::solve_traced` | Damped least squares on the shared core (`lince_scene::lsq`), every iterate clamped to the joint limits; the trace checks every accepted iterate, so "within its limits on the way" is measured, not assumed. Unreachable when the effector stays more than 1 µm from the target. |
| Writes | `rig::ops` | Per changed link one `Relate` (the coordinate, written by the rig) and one `Move` (the pose the joint gives): ordinary ops, so the one store saves, reopens and undoes them; an unreachable solve writes nothing. |
| Swing and twist (D11.4, partly) | `rig::swing_twist`, `SwingTwist` | A turn split into a twist about an axis and the swing of that axis, and limits of that form; not yet a joint kind on the store. |
| Fixtures (B41 subset) | `rig::posable_models` | Stage 036's supplied character placed twice, its first copy given "Upper arm" on "Shoulder" (−90° to 170°) and "Forearm" on "Elbow" (0° to 150°), both about the character's y axis, the hand 25 cm along the forearm; and a crane 2 m away: "Mast" on "Slew" (±90°), "Boom" on "Luff" (−80° to 30°), "Jib" on "Knuckle" (±100°), "Extension" on the prismatic "Telescope" (0 to 0.3 m), its tip 10 cm on. |
| Laboratory showcase | `crates/interface/src/driver/articulated.rs` | The Castle "Articulated pose" (store kind `workspace.articulated`; a button beside "Constrained joint" on the Laboratory panel), over stage 034's bench Castle, its store in `<data>/workspace-articulated/<item id>`. Rows: each model's coordinates, end effector and writer; the store; "Hand to a supported pose", "Hand to an unreachable pose", "Pose elbow" (field "Elbow angle (degrees)"), "Crane tip to a supported pose", "Crane tip to an unreachable pose", "Undo pose", "Reopen poses"; the check line. |
| Driver case | `crates/interface/cases/workspace-037-articulated-pose.case`, in `BUNDLED`, tag `workspace` | The replay below; pictures `workspace-037-reference`, `-hand`, `-crane`, `-reopened`. |

No new codec numbers: the joints are stage 034's relations (bit 6, op 50, field 20, column 20).

## Completion checks and what covers them

| Check | Covered by |
| --- | --- |
| 1. End effector through a supported pose, an unreachable one, undo to the previous configuration, on each fixture | `rig::tests::a_supported_pose_an_unreachable_one_and_undo_on_each_fixture` (the document equal to the one before, exactly); `journal::model::tests::an_end_effector_posed_refused_and_undone_reopens_in_the_previous_configuration` (on the store: nothing written for the unreachable targets, reopened equal to the fixture with its first revision); `articulated::tests::each_fixture_poses_refuses_and_undoes`; case |
| 2. A two-bone limb reaches its target in one closed-form step | `rig::tests::a_two_bone_limb_reaches_in_one_closed_form_step` (the goal's coordinates found within 10⁻⁹, one iteration; the crane is refused as not two-bone); case ("Hand reached its target in one closed-form step") |
| 2. A longer chain respects every joint limit on the way | `rig::tests::a_longer_chain_respects_every_limit_on_the_way` (every traced iterate within the limits, reachable and unreachable); case |

Also `rig::tests::the_fixtures_are_valid_chains_at_their_reference_pose` and `swing_and_twist_split_a_turn`.

## Replay

```sh
cargo test --locked -p lince-scene rig
cargo test --locked -p lince-journal an_end_effector_posed
cargo test --locked -p lince-interface driver::articulated
lince-interface drive crates/interface/cases/workspace-037-articulated-pose.case
```

In the program: place **Articulated pose**. Expected: "Character arm: Shoulder 0° · Elbow 0° · end
effector at (0.55, 0.2, 1.4) m · written by the author" and "Crane: Slew 0° · Luff 0° · Knuckle 0° ·
Telescope 0 m · end effector at (3.1, 0, 0.8) m · written by the author". **Hand to a supported
pose**: "Hand reached its target in one closed-form step", Shoulder −28.648°, Elbow 68.755°.
**Hand to an unreachable pose**: "Unreachable: the hand stays 1 m from its target · every joint
within its limits · the accepted pose is kept". **Undo pose**: the reference line again. The crane
alike ("Crane tip reached its target in N steps of damped least squares, every step within its
joint limits"). 30 in the field, **Pose elbow**, **Reopen poses**: Elbow 30° kept.

Observed: not run.

## Remaining limits

- **Couplings** (shoulder rhythm, knee roll and glide of D11.4) are not built; swing–twist limits
  exist as a helper, not as a stored joint kind (the relations have revolute and prismatic joints
  only). Two-bone needs parallel axes and a planar effector (no pole vector).
- **Reference pose** is "every coordinate at zero"; a separately stored reference configuration,
  bind updates and rig/control-to-source maps (11.T06's other clauses) are later work.
- **Chains** are links each held by exactly one joint; a link that also holds mates ends the
  chain. Branching models are posed chain by chain; no whole-tree solve, no dirty-region
  scheduling, no cancellation of a running solve (it is bounded at 200 iterations).
- **Undo** lives in the Castle's memory (the inverses of its accepted poses); after a restart the
  store keeps the poses but not the undo list.
- The character's arm is new links on the first copy of stage 036's character; customising that
  copy's appearance (stage 036's Remove + Place) is refused while the arm hangs from it.
- No measured budgets. Completion boxes and the card's handoff are the owner's.

## Least sure to compile

- `crates/scene/src/doc/rig.rs`: the closure handed to `lsq::solve_traced` that captures
  `within_limits` mutably while `limits` is also lent to the call; the slice pattern
  `let [first, second] = chain.joints.as_slice()`.
- `crates/scene/src/lsq.rs`: `solve` passing `&mut |_| {}` as `&mut dyn FnMut(&[f64])`.
- `crates/interface/src/driver/articulated.rs`: `Writer::name` used as a `map_or` function.
