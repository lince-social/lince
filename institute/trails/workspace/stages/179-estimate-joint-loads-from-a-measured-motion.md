# Stage 179 handoff note (agent, 2026-12-06)

These notes go with `179-estimate-joint-loads-from-a-measured-motion.lingua`, which agents do not edit. **Claude coded this stage at the owner's request.** It had been reserved for Codex. The stage has **not passed**. Following the swarm's rules, the code was written without being compiled or run. CI on the `stage-179` branch compiles it, runs clippy and runs the tests of the changed crates. Nothing has been measured, and the showcase case has not been run.

Branch `stage-179` was cut from `origin/main`. Stages 040 and 142 (with 143), and 038 and 039, were already merged there, so merging `origin/stage-143` changed nothing.

## Selected method, reference and limits

The card marks this study deferred until one bounded inverse-dynamics case is selected and its reference and limits are pinned. This is that selection, published in code as `lince_dynamics::inverse_dynamics::METHOD`. D21.8 allows MuJoCo or OpenSim in a worker. Following D21.1, this first case is instead a small native CPU method, and no external program is involved.

| Item | Selection |
| --- | --- |
| Method | **`planar-arm-newton-euler/1`**: planar inverse dynamics in four steps. Inverse kinematics from shoulder, elbow and wrist markers. Quadratic Savitzky–Golay smoothing and differentiation of the absolute segment angles and of the hand force channel (half window 15 samples). A Newton–Euler recursion from the hand to the shoulder. The output is the net joint moments and reaction forces at the elbow and the shoulder |
| Segments | Two rigid segments held as stage 142's `Chain` of `Link`s: the upper arm, and the forearm with the hand. Lengths come from stage 038's fixture rig (Shoulder→Elbow 0.30 m, Elbow→Wrist 0.25 m). Masses, centres and radii of gyration are for a 70 kg subject, from Winter's anthropometric table (Table 4.1): upper arm 0.028 M, 0.436, 0.322; forearm and hand 0.022 M, 0.682, 0.468. That gives 1.96 kg and 1.54 kg. The values are quoted in code as `SEGMENT_SOURCE` and were not downloaded or re-checked against the book here |
| Coordinate frames | x forward, y up, z out of the sagittal plane, origin at the shoulder joint centre, gravity −9.81 m/s² along y. Segment angles are absolute and counter-clockwise from +x; the elbow angle is relative. A moment is positive about +z and acts on the distal segment |
| Joint and anatomy map | `JointMap`: the rig joints (Shoulder, Elbow), the segments, the structures each joint moves in stage 040's pack (`lince-upper-limb-reference 1`, coarse capsules, not measured anatomy) and the pack's identity. It is carried into every `Estimate` |
| Measured external inputs | **Synthetic, generated in code**, not downloaded and not a real subject. The authored motion: upper arm `−π/2 + 0.6 sin ωt`, elbow `0.4 + 0.5 (1 − cos ωt)`, at 0.5 Hz. A 2 kg load is gripped 0.33 m from the elbow. Markers carry 1 mm Gaussian noise and the hand force channel 0.2 N, sampled at 100 Hz for 4 s, from a stated seed (SplitMix64 and Box–Muller) |
| Independent reference | The closed-form Lagrangian equations of the same two-link model, `τ = M(q)q̈ + h(q, q̇) + G(q) − Jᵀ F`. They are evaluated with the exact analytic motion and the exact hand force, and share no code with the recursion |
| Error bounds | Net moments within 0.25 N·m RMS, and within 1 N·m at every estimated sample, at the shoulder and the elbow (peak about 10 N·m). The mean of 16 noise replicas is within 0.3 N·m |
| Uncertainty | The replicas' per-sample standard deviation, averaged. A sensitivity to segment masses and inertias 10 % higher is reported separately, as a conditional systematic |
| Underdetermined | Listed in every estimate: the split of each net moment among muscles, tendons and ligaments; co-contraction; segment parameters, which are taken from the table and not identified from the motion; and the hand load whenever no force channel is given |
| Conditions | A fixed shoulder: its marker stays within 6 mm of its mean, or the estimate is refused. Planar motion, rigid segments, motion slow against the window. 50–1000 Hz, marker noise up to 2 mm |
| Resource bounds | At most 100 000 samples a run and 64 replicas. One linear pass a replica |
| Unsupported, said in the card | Muscle, tendon and ligament forces; a moving shoulder or trunk; out-of-plane motion; identifying segment parameters from the motion; clinical interpretation |

Before choosing the bounds, I ran a throw-away Python transcription of the pipeline (not in the repository, not evidence). The recursion matched the Lagrangian to 1e-15. Over 40 seeds with a half window of 10, the worst sample was 0.46 N·m off and the worst RMS was 0.12 N·m. A half window of 15 did better (0.14 N·m worst on one seed).

## What was built

| Item | Where | What |
| --- | --- | --- |
| The method | `crates/dynamics/src/inverse_dynamics.rs` | `arm` (the chain from the table), `Motion`, `Load`, `hand_force`, `reference` (Lagrangian), `recursion` (Newton–Euler at one instant, giving `Loads`), `Measurement` and `synthetic`, `estimate` (validation, fixed-base check, IK, unwrapping, Savitzky–Golay, recursion, giving an `Estimate` with loads, excluded edge samples, map, sources and the underdetermined list), `compare` (RMS and largest error, the reference's peak, `within`), `uncertainty` (replicas with cancellation and quota, plus parameter sensitivity), `bench_case` |
| Showcase | `crates/interface/src/driver/joint_loads.rs`, a line of its own in `driver/panel.rs` | The **"Joint loads"** button. It builds the segment lengths from `lince_world::skin::fixture::rig()` and the map from `lince_world::anatomy::pack_text()` |

## Completion checks (written, not run)

`crates/dynamics/src/inverse_dynamics/tests.rs`:

| Card check | Test | Expected |
| --- | --- | --- |
| Compare the claimed joint observable with independent reference data | `the_recursion_equals_the_lagrangian_on_exact_inputs`, `the_estimate_meets_the_reference_and_carries_its_map`, `without_noise_only_the_smoothing_bias_remains`, `the_smoothing_window_is_swept` | On exact inputs, the recursion and the Lagrangian agree to 1e-9 N·m at five times. A static horizontal forearm needs `(m₂c₂L₂ + m_L d) g` at the elbow and carries `(m₂ + m_L) g`. On seeds 179–181, 371 estimated samples (15 left out at each end, the first at 0.15 s) are within the bounds, with a peak between 5 and 20 N·m. The map and both sources are carried. Without noise the smoothing bias is under 0.15 N·m. Half windows of 10, 15 and 20 are each within the bounds |
| Expose uncertainty and underdetermined parameters in the native result | `the_uncertainty_is_exposed`, `an_unmeasured_load_is_underdetermined` | 16 replicas: σ between 1e-3 and 0.25 N·m, their mean within 0.3 N·m, a +10 % parameter shift between 1e-3 and 2 N·m. Without the force channel, the hand load is listed as underdetermined, the loads match the empty-hand reference, and they are more than 1 N·m off the loaded one at the elbow |
| Publish and replay cancellation, quota and affected behaviour | `a_moving_shoulder_and_malformed_inputs_are_refused`, `cancellation_and_quota_keep_the_replicas_done`, `a_replay_is_identical` | Refused: a 20 mm shoulder sway (`BaseMoved`), 10 Hz, a missing wrist sample, a NaN marker, 20 samples, three segments, and 401 samples against a quota of 100. A cancel after 3 replicas keeps 3 replicas and their spread. 16 replicas against a quota of 8, and one replica, are refused. The same seed replays to equal measurements and estimates, and another seed differs |

```sh
cargo test --locked -p lince-dynamics inverse_dynamics
cargo test --locked -p lince-interface --lib driver::joint_loads
```

## Laboratory showcase

The Laboratory panel's **"Joint loads"** button sits on its own line. The status comes first: `Joint loads: shoulder and elbow moments within the reference (RMS … and … N·m); σ … N·m over 16 replicas; replayed`. The lines below it show:

- the method, the segments and the joint–anatomy map
- the measurement's source
- shoulder and elbow errors against the reference
- the replica spread and the parameter sensitivity
- the underdetermined list
- the missing force channel
- the refused sway, the cancelled replicas and the replay
- the segment source, the unsupported list, the error bounds and the resource bounds

**Replay:** `crates/interface/cases/workspace-179-joint-loads.case` (tag `workspace`, registered in `BUNDLED`). **Not run.**

## Remaining limits

- **Synthetic measurement.** The "measured" motion is generated in code. The comparison proves the processing chain (IK, smoothing, recursion) against an exact model answer. It does not prove that a real subject's loads are right: that needs real motion capture with force data, its rights and its reference, which is a later selection.
- **Table parameters.** Segment parameters are a 70 kg table subject's, not identified from the person. The result is conditional on them, and the ±10 % sensitivity shows by how much.
- **Planar, fixed shoulder.** Two segments in one plane, with the shoulder held still. The trunk, out-of-plane motion and the wrist joint are outside the method.
- **Not covered.** Muscle forces (stage 181), forward dynamics (stage 180), tissue response (stage 182), and any clinical reading.
