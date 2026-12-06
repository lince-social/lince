# Stage 035 — handoff note (agent, 2026-12-05)

Notes beside `035-navigate-as-a-supplied-character.lingua`, which agents do not edit. Branch
`stage-035`, cut from `main`, with `origin/stage-030` (its provider, not yet on main) and
`origin/stage-036` (the supplied starter character, `crates/scene/src/doc/character.rs`) merged.
**Nothing here was compiled or run by the agent** (the swarm's rule): the code, the tests and the
case wait for CI. The stage is not passed.

Merges: stage 030 against main conflicted in Topology (`canvas_host/topology.rs`, `controls.rs`):
main's wall doorway and 030's mesh copies are both kept. Stage 036 conflicted in the Workspaces
tab's section list, the component host pages, `scene/doc.rs`'s module list and the journal model
tests: all kept (036's store test appended after main's); `character_appearance` moved to its
rustfmt place in `interface/src/lib.rs`.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Anchors (05.T14) | `crates/world/src/navigate.rs` | `Anchors::of_starter(doc)`: read from the supplied character's definition: the eye at its head anchor's height (1.6 m), forward away from its back anchor (+Y), feet at its body's origin, up +Z |
| Controlled occurrence, movement owner (05.T14, DEX.2) | same | `Navigation`: `claim(doc, room, who, occurrence)` (only a copy of the supplied character; one owner at a time; the body starts at the copy's pose, facing its source forward turned by the copy's yaw, dropped on the floor, or `Support::Missing` when nothing holds it); `release`; `drive(room, who, occurrence, intent, dt)`: only the owner; bounded speed 1.4 m/s, acceleration 3 m/s², turn 120°/s, step 0.35 m, slope 45° (`STARTER_LIMITS`); a `Missing` body waits visibly and does not move |
| Walk (D05.6) | same | The selected design's second option: a capsule against stage 032a's distance field (`field::query::walk` and `drop_figure`: step-up, slope limit, snap to the floor), query only. `Room::starter()`: floor, a wall across the room with a 1.2 × 2.2 m doorway, a 0.2 m step. `solver_starts` stays 0: nothing joins a physics world |
| Cameras (05.T14) | same | `View`, one per participant, local: `FirstPerson` (at the eye anchor along the body's forward), `ThirdPerson { distance, height }` (ray-cast from the head against the room's field; pulled in front of the first surface with a 0.1 m margin), `Fly` (moved by `fly` alone; follows no body). A view reads a body and never moves one |
| Presence | same | `Navigation::presence` gives the owner's bounded `Presence` (49 bytes: occurrence, owner, sequence, feet, heading, walking); `Remote` keeps each occurrence's latest by sequence, drops repeats, older and malformed updates; it moves nothing physical and no camera |
| Presentation | same | `Body::presentation`: walking or standing; the supplied character brings no clips, so the supplied pose is shown either way |
| Laboratory | `crates/interface/src/driver/character_walk.rs`, `panel.rs` ("Walk the supplied character"), `driver.rs` | The workflow below as lines |
| Driver case | `crates/interface/cases/workspace-035-character-walk.case`, in `BUNDLED`, tag `workspace` | The bench end to end |

## Completion check

| Check | Covered by |
| --- | --- |
| Walk the supplied character through the room while a second participant observes; the local camera, the movement owner and the remote presence stay independent | `navigate::tests::walking_through_the_room_keeps_camera_owner_and_presence_apart`: Ben can neither claim, drive nor release Ana's copy; 40 turns of 0.1 s take it through the doorway and over the step (feet past y = 5, highest 0.2 m), Ben's `Remote` sees exactly her feet after 40 updates of 49 bytes and his camera never moves; a repeated or damaged update is dropped; Ana's switch to first person and her free fly leave the body and Ben's picture as they were; no solver start. Also `the_starter_declares_its_eye_and_forward`, `a_third_person_camera_stays_on_the_near_side_of_a_wall`, `a_copy_off_the_floor_is_shown_unsupported_and_does_not_move`; the bench's test and the case |

## Replay

```sh
cargo test -p lince-world navigate
cargo test -p lince-interface character_walk
lince-interface drive crates/interface/cases/workspace-035-character-walk.case
```

In the program: Laboratory → **Walk the supplied character**. Observed: not run.

## Limits

- **Not compiled, not run, not measured.** Places least sure to compile or to hold: the walk
  through the doorway and over the step depends on the field's spans and gradients at the
  room's edges (the composed-walk test of stage 080 walks a similar doorway); the third-person
  ray's hit distance; the quaternion-to-yaw arithmetic in `claim`.
- The walk is D05.6's distance-field option, not Rapier's kinematic controller; colliders per
  support tile are not built.
- Presence is the bounded update and its ordering, carried in memory; it is not yet sent through
  stage 016's authorized query server or a network transport, and access checks on who may
  observe are not applied.
- The supplied character is not drawn walking (no clips, no skinning); the bench reports positions.
- Camera obstruction is resolved against the room's field only, not against other permitted
  geometry in the place.
- The card's completion box and handoff line are the owner's to fill in the `.lingua`.
