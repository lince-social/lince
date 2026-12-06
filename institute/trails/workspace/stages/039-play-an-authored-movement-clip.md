# Stage 039 · Play an authored movement clip

Notes beside `039-play-an-authored-movement-clip.lingua`, which agents do not edit. The stage is **not passed**. The code was written without compiling or running it, as the swarm's rule requires; stage CI compiles and tests it. No figure below has been measured or observed yet. It builds on stage 038's rig, pose and fixture arm (`crates/world/src/skin*`), which is not merged either.

## What was built

D11.3 motion storage, in `crates/world/src/motion.rs` and `crates/world/src/motion/`. It is pure Rust. `lince-world` now depends on `lince-wire` (path dependency, `Cargo.lock` updated) for the kernel's time and stepping interface. No codec entries: no op tags, Field tags or columns.

| Item | Where | Notes |
| --- | --- | --- |
| Keyframes on the shared pose coordinates | `motion/curve.rs`: `Key`, `Interp`, `Curve` | A channel's coordinate is a joint's turn about one axis of its rest frame, the coordinate `Pose::set_bend` and `Pose::bend` use (stage 038). Keys sit at kernel times (`lince_wire::stepping::Time`, ns) with values in degrees. `Smooth` segments are cubic Hermite with Catmull–Rom slopes, wrapped across the end of a looping clip; `Linear` segments are straight. |
| Clips (source) | `motion/clip.rs`: `Axis`, `Channel`, `Clip`, `compose` | A joint's rotation is its X, Y then Z channel (`qx · qy · qz`). `Clip::validate` bounds the duration (600 s), channels (768), keys per curve (1,024) and values (±1,440°), and refuses unordered keys, keys past the end, repeated channels, missing joints and looping curves that do not end where they start. Each refusal has its reason. |
| Sampled clip with a stated error | `Sampled::bake`, `Sampled::at_rate`, `Sampled::measure` | The samples are a uniform grid on the kernel's clock (`Clock::fixed(SECOND / rate)`) plus every key time. So each interval lies inside one segment of every curve, where the curve's second derivative is linear. The stated error is the exact bound `h²/8 · max(|f''(a)|, |f''(b)|)` per interval, plus what f32 storage adds. `bake` takes the lowest of 30, 60, 120 and 240 Hz within the tolerance, or refuses. `measure` compares the samples with the authored curves every millisecond and at every interval's middle. |
| Retarget map | `motion/retarget.rs`: `Map`, `retarget`, `RetargetError` | The map is by name or explicit. A retarget is supported when every driven joint has a counterpart, no two share one, ancestry among driven joints is the same on both rigs, and each counterpart's rest frame (in the rig's space) is turned less than 1° from the source's. Lengths and undriven joints may differ. Otherwise it is refused with the reason (`Unmapped`, `Missing`, `Duplicate`, `Hierarchy`, `Axes`). The result appends "Name on rig XXXXXXXX" to the clip's lineage. |
| Blending under instance-local state | `motion/play.rs`: `Occurrence`, `Transition`, `blend` | Each occurrence keeps its own clip and start time, transition (target, start, its own length), blend weight, distance, rate, next update and pose. Poses blend joint by joint (normalised lerp, same hemisphere) with a smoothstep weight. Starting a transition during one completes the first at once. |
| Kernel clock and lower rate far away | `Motion` implements `lince_wire::stepping::Stepping` | It runs at 60 Hz (`FULL`). Beyond 20 m it drops to 15 Hz (`REDUCED`). Within 15 m it returns to the full rate and updates at once; the gap stops flicker. Each occurrence has four ports: `<name>.clip` (input, clip index), `<name>.distance` (input, metres), `<name>.blend` and `<name>.rate` (outputs). Snapshots, state hash and restore are included. Playback is a walk of the samples and never enters a solver (D11.2). |
| Inspecting a joint curve | `clip::inspect`, `CurveView::line` | It returns keys, the authored curve, the samples, and the stated and measured errors. |
| Fixture | `motion/fixture.rs` | **Idle** is 2 s: shoulder −84° ↔ −80° and elbow 12° ↔ 16°, smooth. **Walk** is 1 s: shoulder −65° → −115° → −65° smooth; elbow 15, 35, 20, 40, 15° at quarter seconds, smooth; wrist X 0 → 12 → 0° linear. The tolerance is 0.1°, which by the bound's arithmetic gives Idle 30 Hz and Walk 60 Hz (Walk at 30 Hz is about 0.3°). The transition is 0.4 s. Retarget rigs: the longer forearm (stage 038) is compatible; `turned_wrist` (the wrist's rest frame turned 90° about Z) is not; `mechanism` (Base, Link, Tip) needs an explicit map. |

## Completion checks (unit tests, not run)

`crates/world/src/motion/tests.rs`:

- `the_idle_to_walk_transition_plays_on_two_occurrences_at_different_times`:
  - A enters Walk at 0.5 s and B at 1.25 s, through their `clip` ports, and a `Stepping` advance plays them.
  - While A blends, its elbow lies between Idle's and Walk's, and B is untouched.
  - Both end on Walk at their own phase: A at −115° shoulder, B a quarter step behind. Each pose equals the sampled Walk at its own local time.
  - Walk's elbow curve is inspected: 5 smooth keys, 60 Hz, measured error at most the stated one.
  - The longer forearm retargets, with its lineage. The turned wrist is refused (`Axes`, Wrist, 90°), while Idle, which never drives the wrist, carries over.
  - The mechanism is `Unmapped` by name. An explicit map works; bad maps give `Missing`, `Hierarchy` and `Duplicate`.
- `the_sampled_clip_stays_inside_its_stated_error_and_a_distant_occurrence_updates_less_often`:
  - For both clips, the measured error (every 1 ms and every interval's middle) is positive and at most the stated error, per channel too. Every stored sample is the authored value.
  - The chosen rates are 60 and 30 Hz. The 30 Hz Walk is outside the tolerance, but its own bound still holds. Impossible and non-positive tolerances are refused.
  - With A at 3 m and B at 30 m, over the second (1 s, 2 s] A updates 60 times and B 15. B's pose is held between updates. Brought to 3 m, B updates at once and then 60 times a second.
  - The hysteresis holds at 18 m and 25 m. Bad inputs are refused. A snapshot restores the same hash.
- `invalid_clips_are_refused_with_their_reason`.

`crates/interface/src/driver/motion.rs` runs the Laboratory player's own lines through the same flow.

## Laboratory showcase

The **Movement clip** (`crates/interface/src/driver/motion.rs`) is on the Laboratory shelf, button "Movement clip" right after "Rigged arm", and in the store (Castles). It uses the existing look: a panel, ordinary buttons, status lines and dot canvases like the Rigged arm's.

- **Views:** "Occurrence A" and "Occurrence B" each show the arm's 152 vertices deformed by that occurrence's pose. "Joint curve" shows the authored curve in grey, the samples in blue and the keys in gold.
- **Time:** "Play 0.25 s", "Play 1 s", "Restart". Play advances a `lince_kernel::Master` holding the `Motion` domain by exactly that span, so a run is the same every time.
- **Control:** "A walks", "B walks", "Send B away" (30 m), "Bring B near" (3 m), sent as port inputs.
- **Curve:** "Clip", "Curve".
- **Retargets:** "Retarget to a longer forearm", "Retarget to a turned wrist".
- **Lines:** status, A, B, event, curve, error, retarget.

Driver case `crates/interface/cases/workspace-039-movement-clip.case` (tag `workspace`, registered in `BUNDLED`):

1. Open the player; both occurrences idle. Check the error line and the elbow curve.
2. A walks at 0 s; after 1 s it walks and B still idles.
3. B walks at 1 s; at 1.25 s B is blending; at 2.25 s it walks.
4. Show the wrist curve (3 linear keys).
5. Send B away: 15 Hz at 30 m. Bring it near: 60 Hz.
6. Retarget to the longer forearm (accepted), then to the turned wrist (refused, 90°).

## Replay

```bash
cargo test -p lince-world motion::
cargo test -p lince-interface driver::motion
cargo xtask workspace showcase <new-directory>   # the workspace cases, this one included
```

## Remaining limits

- Nothing has been compiled, run or measured. The rates and errors above are the bound's arithmetic. The D11.10 count of characters at full rate is not recorded.
- Clips are fixtures in code. A clip text form saved in the store, keyframe editing in the Laboratory, undo, glTF animation import and export, and capture (stage 20) are not done.
- Root motion is not in these clips; an occurrence's placement is owned elsewhere. Stride, turn, acceleration, standing/walking/running/flying profiles, contact targets, controllers and layered masks (the rest of 11.T08) are not done.
- Distance is an input from outside. Nothing feeds it from a camera yet. Skinned surfaces are drawn as 2D side views, not in a spatial view.
- Retargeting needs rest frames oriented alike within 1°. Rest-pose correction between differently oriented rigs is refused, not converted.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
