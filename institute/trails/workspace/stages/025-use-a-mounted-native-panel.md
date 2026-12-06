# Stage 025 — handoff note (agent, 2026-12-05)

Notes beside `025-use-a-mounted-native-panel.lingua`, which agents do not edit. Branch
`stage-025`, cut from `origin/stage-022` (its provider, coded and not merged), then merged with
`origin/stage-codec-placement` (main plus the codec registry) and `origin/main`. **Nothing here was
compiled or run by the agent** (the swarm's rule): the code, the tests and the case wait for CI.
The stage is not passed.

## Stage 022 carried onto main

Stage 022 was cut before stages 005d, 006, 007 and the codec registry, so the merge rebuilt its
model changes on main's model rather than taking either side:

| Where | What |
| --- | --- |
| `crates/scene/src/doc.rs`, `doc/nest.rs` | `Placement::mount` beside `behaviors` and `unit` (and in `Placement::new`); `frame_link`; `check_mount`; `check_parent` walks supports; `DocOp::Mount` in `slot`, `inverse` and `apply`; a support with an attached mount is in use; a mounted placement takes no frame parent. `Document::frame` reads an attached mount's local pose in its support's unit, an unattached one's last pose in the root frame |
| `crates/scene/src/doc/field.rs` | `Field::Mount(slot)`: written by `DocOp::Mount` and by placing or removing; read by `DocOp::Mount` with the placement, its parent and the support it attaches to |
| `crates/journal/src/model/codec.rs` | On the registry: op tag **22** for `DocOp::Mount`, field tag **16**, and the mount as **bit 2** of the placement record (ops 40/41). Stage 022's own tags 23 and 24 are not written (the registry lists them retired). The registry rows are updated; the codec test of unknown bits no longer counts bit 2; a new test `a_mount_reads_back_as_op_22_and_bit_two_of_the_placement_record` |
| `crates/journal/src/model/tree.rs` | Placement leaf column **13** (mounts), written only by a leaf holding a mounted placement, through the registry's `optional` list |
| `crates/journal/src/model/query.rs` | A mount moves its frame descendants' projected positions (touched placements follow supports too) |
| `crates/journal/src/model/delegation.rs` | A delegated copy does not share its source's mount |
| `crates/journal/src/model/tests.rs` | Stage 022's store test, unchanged, after main's tests |
| `scene_doc.rs`, `workspace/src/scene.rs`, `driver/suite.rs` | Both sides kept: stage 022's Surface mount section beside 005d, 006, 007, 012, 016 and 017's |

Stage 022's note still says "tags 23 and 24": on this branch they are 40 and 41 with bit 2.

## What stage 025 built

| Part | Where | What |
| --- | --- | --- |
| Mounted panel (07.T03, D04.4) | `crates/scene/src/doc/panel.rs` | `Content`: the Record the panel shows, its instance (started once), its text and caret, its size on the face and a `Lifecycle` (started, mounted, unmounted, focused, resized) that counts instead of restarting; an explicit byte form (`encode`/`decode`). `Focus` (canvas or a panel) and `Key` (text, backspace, left, right, Escape). `panel_pose`, `hit` (a ray from the eye against the mounted panel's plane, mapped to the panel's logical pixels from its top left, 1,000 px a metre at scale one), `click` (focus to the panel, or back to the canvas), `Content::key` (only the focused panel takes keys; Escape gives the focus back), `resize` (0.1 to 4 m a side), `unmount` (one edit: the pose set to where the mount held it, then the mount cleared: `UNMOUNTED_BODY`, no gravity) and `remount` |
| Drawing rules (D07.9) | same | `buffer_scale` (projected pixel density from the eye, obliquity included, quarter steps from 0.25 to 4); `callbacks` (`Run`, or withheld: `OffScreen`, `Distant`, `FacingAway`, `Occluded`); `popup` (inside, moved inside, or `Overlay` over the canvas when larger than the panel) |
| Laboratory | `crates/interface/src/driver/mounted_panel.rs`, `panel.rs` ("Mounted panel"), `driver.rs` | Stage 022's wall and Sand on a store in a scratch directory; the whole workflow below, with the Record view's bytes written beside the store and read back |
| Driver case | `crates/interface/cases/workspace-025-mounted-panel.case`, in `BUNDLED`, tag `workspace` | The bench end to end |

## Completion check

| Check | Covered by |
| --- | --- |
| Type into the mounted view, return focus to the canvas | `doc::panel::tests::typing_needs_the_focus_and_escape_gives_it_back_to_the_canvas` (keys refused before the click; the click at the centre maps to (200, 150) px and focuses; "Hellp", backspace, "o, wall" gives "Hello, wall"; Escape gives the canvas the focus and its keys do not reach the panel; a click beside the panel leaves the canvas focused; an off-centre click maps to (300, 100) px) |
| Reopen the mount: content identity and lifecycle survive | `the_content_keeps_its_identity_through_a_reopen_a_resize_and_a_remount` (the content's bytes read back equal; same Record, instance 7, started once; resize; unmount leaves it where it was and no longer clickable; remount where it stands; counts 1 started, 2 mounted, 1 unmounted); the bench reopens the one store (the Sand still attached to the turned wall) and the Record view |
| Moving the containing space (07.T03) | `turning_the_wall_carries_the_panel_and_its_input_mapping` (the panel at (0.06, 1.2, −2.3); the old ray misses; a ray from in front of the turned face lands at the centre) |
| D07.9 | `drawing_follows_the_projected_density_and_stops_when_unseen` |
| Showcase | `driver::mounted_panel::tests::the_mounted_panel_keeps_its_content_through_focus_and_a_reopen` and the case |

## Replay

```sh
cargo test -p lince-scene doc::panel
cargo test -p lince-journal model::
cargo test -p lince-interface mounted_panel
lince-interface drive crates/interface/cases/workspace-025-mounted-panel.case
```

In the program: Laboratory → **Mounted panel**. Observed: not run.

## Limits

- **Not compiled, not run.** Places least sure to compile: the merged `DocOp::Mount` and
  `Field::Mount` arms (every exhaustive match was looked for by hand); `Option<Mount>::filter` on
  a borrowed field in `field.rs`; the four-way `zip` in `tree.rs`; `PanelError`'s `Debug` derive
  over `MountError`.
- **The panel is a model of the desktop Sand, not the drawn Sand** (stage 022's limit): the
  canvas Sand is not drawn on the wall, so the click is a ray against the panel's plane, not the
  Stage's hit test, and the keys go to the panel's `Content`, not to the Sand's own editor. The
  Record view's text, size and lifecycle are kept as bytes beside the store (`record-view` in the
  bench), standing for the Record in the Cell's store; the mount itself is the one store's.
- D07.9 is the rules (scale to ask for, callbacks to withhold, popup placement); no compositor
  client is asked for a buffer scale and no mips are built here (stage 026's Park adapter).
- Remote focus/pixel grants (07.W03's remote denial) are not exercised: the panel is local.
- The card's completion box and handoff line are the owner's to fill in the `.lingua`.
