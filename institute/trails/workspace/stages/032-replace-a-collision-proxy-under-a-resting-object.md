# Stage 032 — handoff note (agent, 2026-12-05)

Notes beside `032-replace-a-collision-proxy-under-a-resting-object.lingua`, which agents do not
edit. The stage is **not passed**: the code was written without compiling or running it (the
swarm's rule; CI compiles and tests `stage-*` pushes), so nothing below is measured or observed
yet.

## What was built

| Item | Where | Notes |
| --- | --- | --- |
| Render and collision products published apart, each with a generation tied to its source revision (08.T03, R0887) | `crates/world/src/support.rs`: `Generation`, `Channel`, `Offer`, `Published` | A `Channel` per purpose: `revise` (a newer source revision retires a staged product of an older one; the active one stays), `offer` (refused as `Obsolete` when made from a revision older than the newest, or not newer than the active or staged one), `commit` (staged becomes active, the replaced one is retired). The render channel commits at once; the collision channel at a physics step boundary. |
| The support switch at a physics step boundary, by revision (R0333, D08.5) | `crates/dynamics/src/world.rs`: `WorldCmd::SetSupport { id, revision, shape }`, `WorldCmd::ReviseSupport { id, revision }`; `World::support`, `World::support_reports` | The world takes commands only between steps, so a proxy is applied before the boundary's step. Per static id a `SupportState` (`crates/dynamics/src/support.rs`): the newest source revision, the revision in use, proxies refused. A proxy older than the newest revision, or not newer than the one in use, is refused and nothing changes: a late proxy for an earlier source never becomes active, and the old support holds until a valid replacement comes. |
| Sleepers kept asleep when their support moved less than the contact tolerance (D07.5) | `crates/dynamics/src/support.rs`: `SUPPORT_TOLERANCE` (0.5 units, 5 mm), `SUPPORT_REACH`, `column_tops`, `support_moved`; `World::set_static` | When a static changes (`SetStatic` or `SetSupport`), each sleeping body in its region gets the support's height under nine points of its bottom face in the old shape and the new one (box: a ray in the box's frame; mesh: the highest triangle over the column; grid: bilinear). Below the tolerance it stays asleep where it is (`SupportReport::kept`); otherwise it wakes (`woke`) and the solver gives contact and position on the new support. Awake bodies wake as before. Flat worlds (the planar engine) keep the old rule. |
| The kernel step | `DynamicsDomain::push` (stage 044a) | A `SetSupport` pushed between steps waits for the next boundary (`next_due` turns due), is applied there, then the step runs. |
| Laboratory showcase | `crates/interface/src/driver/stone.rs`, the Resting stone | A Castle in the store and a button on the Laboratory panel's events line ("Resting stone"). A block 40 cm × 40 cm × 20 cm of the stage 032a field at 1 cm samples; a stone 10 cm square, 8 cm tall, in a Dynamics world on the kernel's stepping interface. Each brick's render mesh and collision proxy (`StaticShape::Mesh` in world units, one static id per brick) are published on their own channels, the proxies sent as `SetSupport` with the block's edit count at the next step. "Carve under the stone" (a 16 cm square hollow 5 cm deep), "Shave under the stone" (the support lowered by 0.2 mm), "Send a late proxy" (the proxies the last swap replaced, sent again). A side view draws the block's top along the stone's row from the render products, and the stone (grey asleep, orange awake). |

## Tests (not run)

- `crates/dynamics/src/support.rs` (unit): column tops of a box, a mesh and a grid; `support_moved`
  under the body only (0.3 kept, a drop beyond reach infinite, a mesh proxy of the same support,
  support appearing or going, a support far below ignored, raised into the body); obsolete rules.
- `crates/dynamics/tests/support.rs` (integration, rapier):
  - `a_new_support_wakes_the_sleeper_onto_it_and_a_late_proxy_is_refused` — the first check: a
    card asleep on a slab at 200; revisions 2 and 3 announced, the old proxy holds; the proxy for
    revision 2 arrives late and is refused (never active, nothing wakes, the card does not move);
    the proxy for revision 3 (top at 100) wakes it, it falls and sleeps at 108 ± 1.5 straight
    below, at zero velocity; revision 2 again is refused.
  - `a_proxy_whose_support_moved_less_than_the_contact_tolerance_leaves_the_sleeper_asleep` —
    the second check: proxies moved 0.2 (box), 0.3 (as a mesh), 0.1 (box again) keep the card
    asleep at the same position for a second of steps each; a proxy raised by 3 wakes it and it
    rests on the raised top.
  - `the_support_switches_at_a_kernel_step_boundary` — on `DynamicsDomain`: a queued proxy is not
    applied between boundaries, is applied at the next one before its step, and the card comes to
    rest on the new support.
- `crates/world/src/support.rs` (unit): a late product for a superseded source never becomes
  active; a newer revision retires a staged product; render and collision commit apart.
- `crates/interface/src/driver/stone.rs` (unit, rapier and the field): the carve wakes the stone
  onto the hollow's floor (19 ± 0.5 cm, the render products' floor at 15) and the replaced proxies
  sent late are refused; the shave keeps it asleep where it was and moves the render top by
  0.02 cm.

Driver case `crates/interface/cases/workspace-032-collision-proxy.case` (tag `workspace`,
registered in `BUNDLED`): open the Laboratory, place the Resting stone, no late proxy yet, shave
(asleep where it was), carve (woke, asleep again in contact), late proxies refused.

## Replay

```bash
cargo test -p lince-dynamics --test support
cargo test -p lince-dynamics support::
cargo test -p lince-world support::
cargo test -p lince-interface stone
cargo xtask workspace showcase <new-directory>   # runs the workspace cases, this one included
```

## Remaining limits

- Nothing compiled, run or measured: no frame cost, swap cost or old/new staging peak recorded.
- The tolerance is a constant (0.5 units), not a `Tuning` field; the support test reads nine
  columns of a body's bottom face, so a change that only touches a side (a wall moved against a
  sleeping card) is not seen as support and does not wake it.
- A static id that is new (no old shape) counts any support it brings under a sleeper as a change
  of infinite size, even where another static held the body at the same height (a brick split):
  the sleeper wakes, conservatively.
- The physics thread (`thread.rs`, `DynCmd`) does not carry `SetSupport`/`ReviseSupport` yet: the
  wire's `DynCmd::SetStatic` keeps the old, unversioned path (now with the tolerance rule). The
  showcase drives the kernel's stepping domain directly.
- The Resting stone does not save its block's edit log; a reopened one starts from a new block.
  The field's meshes are not drawn in a spatial view; the side view stands for them.
- Contact mapping, deliberate penetration resolution and mount orientation through rebake
  (R0333's other clauses) and stage 033/080's walkability are not part of this stage.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
