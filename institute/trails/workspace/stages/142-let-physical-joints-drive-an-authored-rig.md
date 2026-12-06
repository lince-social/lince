# Stage 142 — handoff note (agent, 2026-12-05)

Notes beside `142-let-physical-joints-drive-an-authored-rig.lingua`, which agents do not edit.
The stage is **not passed**: the code was written without compiling or running it (the swarm's
rule), so every test below is unverified until CI or the owner runs it.

Branch `stage-142`, cut from origin/main with origin/stage-039 merged in (039, which carries
038, is not on main yet). No codec entries.

## What was built

**`crates/dynamics/src/articulation.rs`** (18.T06, D18.1, D11.4 for revolute hinges):

- **Bodies.** `Chain` of up to 8 `Link`s hinged in a vertical plane over a floor: length (m),
  mass (kg) and inertia about the centre of mass (kg·m²), each with its `Provenance`
  (`Authored`, or `UniformRod` = m·l²/12), centre-of-mass fraction, hinge limits (rad) and a
  `Motor` (N·m/rad, N·m·s/rad, torque limit N·m). Reduced-coordinate dynamics: mass matrix from
  the link Jacobians, Coriolis terms from its derivative, gravity, a penalty floor contact with
  regularised friction at the tip, ten substeps per 1/120 s step, hard joint limits.
- **Map.** `map_rig(rig, chain, pairs)` from rig joint names to links. Refused, with its reason
  (`MapError`), when a link is unmapped, a name is missing or repeated, the joints do not follow
  the chain's parent order, a hinge axis stands more than 1° from the plane's normal, a joint
  lies off the plane, a link's length differs from the rig's joint distance by more than 1 mm
  (a rig in other units is refused, not rescaled), or the last joint has no end. Rest angles
  between joints become offsets, so rig bends and hinge angles convert both ways.
- **One authority** (`Controller`): `Animation` sets the pose kinematically from the authored
  targets (nothing integrates; the floor push is reported, not applied); `Motors` uses the
  authored pose only as the motors' target and the solver alone writes the pose; `Passive`
  turns the motors off. The root hinge stays at the origin: no root motion from physics.
- **Handoff** at the next step boundary: animation to physics carries pose and authored rate
  exactly; physics to animation blends from the physical pose over 250 ms (smoothstep). Each
  switch is kept as a `Handoff` with its pose and rate jumps.
- **Recovery.** A refused `remap` keeps the old map and returns to the last valid pose; so does
  an authored pose outside the limits or a non-finite step. Recoveries are counted.
- **Kernel domain.** `Articulation` implements `Stepping` at the Dynamics clock: input
  `controller` (0/1/2), per link `<link>.target` and `<link>.target_rate` (inputs) and
  `<link>.angle`, `<link>.rate` (outputs), `tip.touching` and `tip.normal` (N); snapshots and a
  state hash. Stage 143 captures it.
- Fixture: `mechanism_chain()` (upper 0.32 m 1.2 kg, lower 0.22 m 0.6 kg, floor 0.5 m below),
  `mechanism_rig()` (the rig of `lince_world::motion::fixture::mechanism`) and `MECHANISM_MAP`.

**Laboratory → Physical rig** (`crates/interface/src/driver/panel/physical_rig.rs`, row of its
own under "Motion replay"): the world mechanism rig converted from `Rig::rest_world`, driven by
stage 039's Walk retargeted to it (Shoulder→Base, Elbow→Link, Wrist→Tip). Summary first:
controller, time, recoveries; rig bends and hinge angles; contact; last handoff; the map with
masses and provenance; status. Buttons: "Play 0.5 s", "Animation", "Motors", "Passive", "Map
swapped links", "Map turned rig" (Link's rest turned 90° about x), "Restore map".

**Driver case** `crates/interface/cases/workspace-142-physical-rig.case`, tag `workspace`,
registered in `BUNDLED`.

## Which test covers which check

`cargo test -p lince-dynamics articulation` and `cargo test -p lince-interface physical_rig`.

| Check | Test |
| --- | --- |
| Switch between controllers; joint angles and continuity | `articulation::tests::the_mechanism_switches_between_controllers_without_a_jump` (animation pose exact; animation→motors pose and rate jumps 0, first step under 0.05 rad; motors track within 0.35 rad and differ from the clip; passive keeps limits; passive→animation pose jump 0, blend, then exact clip pose) |
| Contact | `articulation::tests::the_floor_is_reported_under_animation_and_resolved_under_physics` (3 cm authored penetration reported; under motors the elbow yields and the tip rests on the floor at least 1 cm shallower) |
| Reject an incompatible map, recover the last valid pose | `articulation::tests::an_incompatible_map_is_refused_and_the_last_valid_pose_recovered` (hierarchy, missing, duplicate, unmapped, axes, centimetre lengths, no end, a map whose pose leaves the limits; pose and map kept; authored pose outside limits held) |
| Joint limits | `articulation::tests::the_motors_stop_at_the_joint_limits` |
| Mass/inertia provenance and units, ports | `articulation::tests::bodies_carry_their_mass_inertia_and_provenance`, `articulation::tests::ports_switch_at_the_next_step_and_snapshots_restore` |
| World rig, Walk clip, refused turned rig | `driver::panel::physical_rig::tests::the_world_rig_maps_and_the_turned_one_is_refused`, case `workspace_142_physical_rig` |

## Not done, unverified, limits

- **Nothing compiled or run.** Least sure: the numeric thresholds of the contact and tracking
  tests (estimated by hand: about 2 mm resting depth, a few hundredths of a radian tracking
  error), the iterator rewrite of the elimination in `solve`, and the retarget of Walk to the
  mechanism succeeding (the page shows the reason if it does not).
- The model is planar and reduced-coordinate, beside rapier's worlds, like stage 141's
  aggregate; rapier's joint sets stay empty. Spatial joints, swing–twist limits and coupled
  joints (rest of D11.4) are not done; only revolute hinge limits are.
- Contact is a penalty force at the tip only, against one floor plane.
- Rebind/source changes are the `remap` path only; host epochs, restart, a permitted
  participant and weak viewers (rest of 18.T06/18.P03) are not addressed.
- The composed-workflow replay of the card's second box waits for every contributing stage.
- The card's handoff line and boxes are the owner's to fill in the `.lingua`.
