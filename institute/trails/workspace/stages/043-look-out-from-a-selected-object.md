# Stage 043 — handoff note (agent, 2026-12-05)

Notes beside `043-look-out-from-a-selected-object.lingua`, which agents do not edit.
**Not compiled, not run** (the swarm's rule; CI compiles and tests). The stage is not passed.
Branch `stage-043`, cut from `stage-024` (its provider; it does not use 028's work), with `main`
merged.

## What was built

EXP.T02's Observe and Follow on ordinary objects, driving stage 023's one camera, and DEX.5's
budgets (no accepted byte changed, no wake-up at rest).

| Part | Where | What |
| --- | --- | --- |
| Observe and Follow | `crates/stage/src/stage/spatial/navigate/observe.rs`, `navigate.rs` | An `Observed` subject is its id, its bounds' half extents in its own frame and an optional authored `Viewpoint` (a position and heading/elevation in its frame); nothing is inferred from a name, and no rig or body is needed. `anchor(subject, how)` is inspectable: **Observe** stands at the declared viewpoint, or else at the top of the bounds (`ABOVE` = 10 cm over it) looking along the subject's own −Y, level in its frame; **Follow** stands behind (+Y) and above at four bounding radii (60 units to 40 m), looking at the centre. `Navigator::look(how, orientation, subject, pose)` starts or changes an observation (keeping the view to return to); **object-relative** turns the camera with the subject, **world-relative** keeps the offset and orientation taken at the start. `track(Sighting)` reads the subject's current pose each frame and never writes it; the same pose moves nothing (no wake-up at rest); `Sighting::Gone` or `Denied` holds the view and says why (`SUBJECT_GONE`, `ACCESS_LOST`), later poses unread. `release()` returns to the view before, exactly, in its mode (Walk with its feet). While looking the navigation input is held; choosing a controller ends the observation. Refusals: no usable bounds, an unreadable pose, release with nothing observed. |
| Fixture | `observe.rs` | `moving_box()` (a 40 cm box, no viewpoint) going round `circuit(frame)` (1.2 m radius, 0.02 rad a frame, heading along the circle) in 023's first room; `lamp()` (1.6 m, a declared viewpoint at its head) at `lamp_pose()`. |
| Showoff | `crates/interface/src/observe_follow.rs`, `crates/component-hosts/src/lib.rs` (`ObserveFollowPage`), `crates/workspace/src/edit.rs`, `crates/interface/src/window.rs`, `lib.rs` | The "Observe and Follow" section of the edit panel's Workspaces tab, collapsed by default. Its accepted source (the box and the lamp as placements) is a model document on the one store in the Program's data directory (`showoff-observe`); the box's live pose is the round. "Open the moving box and the lamp", "Follow the moving box", "Follow it world-relative", "Release and compare" (the store's revision and the box's accepted pose against the start of the following), "Look out from the lamp", "Look out from the box", "Hold still", "Revoke access while following", "Remove the box while following" (one accepted edit; the host then sees it gone), "Release"; lines "Observe and Follow readout" and "Observe and Follow status". Steps run in a thread on simulated 60 Hz frames. |
| Driver case | `crates/interface/cases/workspace-043-observe-follow.case`, `BUNDLED`, tag `workspace` | The section's steps in order. |

No codec, store, Session or Showcase change.

## Completion check

| Check | Covered by |
| --- | --- |
| Follow a moving noncharacter occurrence, release it and compare its source and pose with the initial state; show loss of the subject or access | `crates/stage/tests/observe_null.rs`: `follow_a_moving_box_release_it_and_find_its_source_and_pose_unchanged` (300 frames round the circle: the camera stays at the follow distance (1e-3 units), looks at the box (2e-3 rad), behind it as it turns, moving on every frame the box moved; released: the camera exactly as before, Fly again; the source document and the box's accepted pose equal to their initial state while its live pose went round); `losing_the_subject_or_access_holds_the_view_until_release` (gone and denied: status, no jump, later poses unread, release returns; from Walk, release returns to Walk with its feet); `observe_from_a_declared_viewpoint_or_from_the_bounds_object_or_world_relative`; `an_observed_subject_at_rest_moves_nothing_and_input_is_held` (DEX.5: 120 frames at rest, no camera move; the keys move nothing while looking, and fly once released); `observe_follow::tests::the_sequence_follows_releases_unchanged_observes_and_loses_the_subject` (with the store: revision and accepted pose unchanged after following; access revoked; the box removed from the store); the driver case |

## Replay

```bash
cargo test -p lince-stage --test observe_null
cargo test -p lince-interface observe_follow
cargo xtask workspace showcase <new-directory>   # runs the workspace cases, this one included
```

In the program: Laboratory → **Showoff workspace** → Edit → **Workspaces** → **Observe and
Follow**, then the case's order. Expected: following at 1.47 m with 120 camera moves while the
box goes 2.40 rad round; world-relative, the orientation held; "Release and compare": back to Fly,
the source revision and the box's accepted pose unchanged while its live pose moved 1.62 m; the
lamp's declared viewpoint at 0.00, −0.10, 0.70 m in its frame; the box's bounds anchor at 0.00,
0.00, 0.30 m; held still: 0 camera moves; access revoked and the box removed: the view held (0
camera moves) with the reason.

## Limits

- **Not compiled, not run, not measured.** Wake-ups are counted as camera moves, not timed.
- Not wired into the Stage's spatial views, the selection or the object list: the live desktop
  camera, its selection and inspector are untouched. Wiring means `look` from a selection's
  Observe/Follow action with the occurrence's resolved pose and bounds each frame.
- A declared viewpoint is fixture data, not a stored field of the definition yet.
- The box's motion is a scripted round standing for a simulation or a moving frame; access
  withdrawal is a flag standing for a grant revoked (stage 016's grants are not consulted).
- No camera obstruction handling while following (stages 035, 080); no smoothing of the follow
  camera; no sensor image (looking from an anchor shows only what the camera sees).

## Least sure to compile or pass

- `observe.rs`: the field borrows in `Navigator::track` (`self.looking.as_mut()` beside
  `self.status`, `self.camera`, `self.moved`); `Option<Looking>::map_or` copying the observation.
- `observe_null.rs`: the f32 quaternion tolerances (distance 1e-3 units, angle 2e-3 rad); Walk
  admitted at the room's start.
- `observe_follow.rs`: `Exhibit` must be `Send` (it holds a `ModelStore`); the "1.47 m" and
  "2.40 rad" of its texts.
