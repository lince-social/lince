# 005a — the physics toggle case, repaired

`crates/interface/cases/workspace-physics-toggle.case` failed on the CI binary of main d097ebb66:
the control push passed, but after "Physics: On" → "Physics: Off" → "Physics: On" the same
`right-drag` left "Physics 2" still (`stays at [1686.0 605.4 89.2 59.5]`).

## Cause

The case, not the engine. Both pushes were made in edit mode. A right press in edit mode selects
what it moves (`press_selection`, `crates/stage/src/shell/select.rs:686`), so the control push
selected the pebble, and with something selected edit mode shows the **Item controls** panel
(`crates/workspace/src/item.rs` `sync`, `crates/workspace/src/item/controls.rs`): pinned 12 px in
from the top right, 300 px wide, its card as tall as its page up to the toolbar. On the
1920 × 1080 output it spans x 1608–1908; the playground and its pebbles lie at x 1529–1839, and
"Physics 2" at x 1686–1775. The second push pressed the panel's card, so the pebble never moved.
That is also what the earlier local prints saw: the pressed row was the panel's (authored, no
body), not the pebble's.

The physics switch was checked apart on CI (this branch's runs):

- `crates/stage/tests/area_bodies_null.rs`: a drawn Area makes a saved element inside it a body;
  `configure_dynamics` off and on again leaves it the body, sends no `RemoveBody`, and tells
  Dynamics physics is back on.
- `crates/dynamics/tests/thread.rs` (`physics_turned_off_and_on_again_still_moves_a_pushed_pebble`):
  the Showoff's playground on the physics thread; a pebble pushed up and let go without a throw
  (as the driver does) is pulled on by the Area before the switch and after it.

Both pass, so the Stage change d097ebb66 made for this (`configure_dynamics` marking the
workspace's Area bodies when the switch changes) is withdrawn: it rested on a cause that was not
there.

## Repair

The case pushes the pebble outside edit mode both times — a right press moves an item there
without selecting it, and no edit-mode panel covers the canvas — and turns edit mode on only for
the switch on the edit panel's General page, off again before the second push. Before each push
it checks that no Item controls panel is on the output. The components' look and behaviour are
unchanged.

## What the replay will prove

On the CI-built binary, the case shows that in the Showoff the playground's Area pulls a pushed
pebble back and lets it settle, before the workspace's physics is turned off and on from its
settings and after, with the switch going through the settings file, `Job::WorkspaceDynamics`
and `Stage::configure_dynamics` to the physics thread.
