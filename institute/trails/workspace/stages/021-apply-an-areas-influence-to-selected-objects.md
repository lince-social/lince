# Stage 021 — handoff note (agent, 2026-12-05)

Notes beside `021-apply-an-areas-influence-to-selected-objects.lingua`, which agents do not edit.
The stage is **not passed**: the code was written without compiling or running it (the swarm's
rule); CI compiles, lints and tests it. Nothing below is measured yet. Built on stage 020's branch
(`stage-020`, its provider) merged with `main`.

## What was built

The existing Area editor and rules are extended, not redesigned: the Areas tab keeps its sections,
the canvas label (`Spec::effects`) is unchanged, and every existing force law, reach, immunity
mode and filter keeps its behaviour. What was already there and is reused as it is: the region
(shape, size, depth, reach), the target (its canvas handle, "Target X/Y", "Reset target to the
centre"), the falloff (force law Simple/Newtonian, reach), membership by the Protein filter, and
the six immunity modes.

| Design item | Where | What |
| --- | --- | --- |
| Membership and immunity on selected objects (04.T02, R0892, R0900) | `crates/wire/src/dynamics.rs` (`AreaSpec::members`, `AreaSpec::immune`), `crates/dynamics/src/areas.rs` (`affects`) | An Area names bodies it affects as if its filter allowed their Records (with or without a Record) and bodies immune to it (never affected; immunity wins over membership). Both empty: the old rule exactly. Sorted rows, binary searched |
| The same, from the Program | `crates/wire/src/cards.rs` (`DrawnArea::members`, `immune`), `crates/stage/src/stage/cards.rs` (`inner_area`), `crates/stage/src/stage/cards/area_targets.rs` (`rows_of`) | The Program names elements; the Stage turns them into rows when it builds the Area for Dynamics |
| Target bound to cursor, camera or item (R0327) | `crates/wire/src/cards.rs` (`TargetAnchor`, `TargetBinding`, `DrawnArea::binding`), `crates/stage/src/stage/cards/area_targets.rs`, hook in `Stage::on_mail` (`area_targets_due`) | The Stage resolves the anchor (pointer over the Area's canvas via `view_at`; that canvas's camera centre; another element's centre in the same workspace) once per turn; when it moved, every force target becomes anchor + offset (owner units × scale) and the Area is sent again (`DynCmd::SetArea`). An unresolved anchor (pointer elsewhere, element gone or moved to another workspace) keeps the last resolved point — never the origin. The region never moves with the target. With nothing bound the turn's check is one branch; an anchor at rest sends nothing |
| D04.6 (idle Area costs nothing) | no change to Dynamics stepping | An idle Area does nothing: at rest no step runs work for it (checked in `area_members.rs`); a bound target at rest sends no command (checked in `area_target_binding_null.rs`). D04.6's broad-phase sensor volume is the existing Areas grid + membership events; no new settle-to-target effect was added, so no critically damped attractor was needed |
| Native controls | `crates/workspace/src/areas.rs` (`Spec::binding/members/immune`, `Anchor`, `Binding`, `Areas::apply_to_selected/remove_selected/follow/selected_objects`, `Areas::lost`, `forget` pruning), `crates/workspace/src/areas/page.rs` | "Matching Sands" gains **Selected objects**: status "Area objects", **Add selected objects**, **Make selected objects immune**, **Remove selected objects** — acting on the canvas selection minus Areas while the Area stays chosen in "Selected Area". "Forces and reach" gains **Target follows** (Nothing / Cursor / Camera / Selected object), its status "Target follows status" (says when a followed object was removed: the target stays where it last was) and **Follow offset X/Y** |
| Saved through the model | `crates/interface/src/areas.rs` (`MEMBERS`, `IMMUNE`, `FOLLOWS`, `FOLLOW_OFFSET`, `FOLLOW_ITEM`, `Refs`, `saved_refs`, `refs_settings`, `Placed`, `placed`, `resolve`), `crates/interface/src/store.rs` (`declare_in` registers every element's placement id) | The card names no new store, so the existing scene path is kept: the Area's placement settings, through the saver (`saving::watch`, no undo step, as the other Area settings). Elements are saved by placement id (`Value::Pid`); on restore, ids naming elements not declared yet wait (`Refs`) until they are, and are saved as they were meanwhile |
| Showcase | `crates/interface/src/area_influence.rs`, `crates/component-hosts/src/lib.rs` (`AreaInfluencePage`), `crates/workspace/src/edit.rs`, `crates/interface/src/window.rs`, `crates/interface/src/lib.rs` | The Area's real controls on the Showoff playground (Areas tab), plus an **Area influence** section in the edit panel's Workspaces tab that measures the two checks on `lince_dynamics::World` |
| Driver case | `crates/interface/cases/workspace-021-area-influence.case`, `crates/interface/src/driver/suite.rs` | tagged `workspace`, registered in `BUNDLED` |

## How to replay

```bash
cargo test -p lince-dynamics --test area_members
cargo test -p lince-dynamics areas::tests::members_are_affected_and_immune_bodies_never
cargo test -p lince-stage --test area_target_binding_null
cargo test -p lince-stage --test area_bodies_null --test camera_bound_null
cargo test -p lince-workspace ar_objects_and_a_bound_target_are_said_and_bounded
cargo test -p lince-interface what_an_area_names_of_other_elements_is_saved_by_placement
cargo test -p lince-interface area_influence
cargo xtask workspace showcase <new-directory>   # includes workspace-021-area-influence.case
```

In the program: Laboratory → **Showoff workspace** → Edit → **Areas** → Selected Area
"showoff · physics playground" → **Matching Sands**; click a pebble on the canvas →
**Make selected objects immune**; **Forces and reach** → Target Y 150 (the eligible pebbles move
down, the circle stays) → **Target follows** Camera / Selected object / Nothing. Then
**Workspaces** → **Area influence** → **Compare an immune object**, **Leave the Area idle**.

| Completion check | Tests | Case step | Expected |
| --- | --- | --- | --- |
| Move the target and compare two otherwise identical objects, one immune: only the eligible object follows | `crates/dynamics/tests/area_members.rs` `only_the_eligible_object_follows_a_moved_target` (two 144 × 96 cards mirrored about the centre, both matching the filter, one immune; target near the top, then near the bottom; immunity then lifted), `a_member_with_no_record_is_attracted`; `area_influence::tests::the_comparison_shows_only_the_eligible_object_following`; `area_target_binding_null.rs` (target bound to an element, then the camera, with an offset; region unmoved; members/immune rows sent) | "Make selected objects immune", Target Y 150, "Compare an immune object" | eligible rests within 10 units of each target; the immune card moves less than 1e-6; moving the target reports 0 crossings; lifted immunity, it follows too |
| With no membership change the Area costs no work per frame; stage 001's Area flow unchanged | `area_members.rs` `an_idle_area_costs_no_work` (240 steps at rest: no crossing, nothing moved, still at rest); `area_target_binding_null.rs` ("nothing sent while the anchor rests", "… camera rests"); existing `area_bodies_null.rs`, `dynamics/tests/showoff.rs`, `thread.rs` | "Leave the Area idle"; `workspace-showoff.case`, `workspace-physics-toggle.case` unchanged | "0 crossings, 0 bodies moved, still at rest"; the stage-001 cases pass as before (with both lists empty `affects` is the old rule) |

## Limits and open points

- **Not compiled, not run, not measured.** Places most likely to need a fix from CI: the disjoint
  `&mut` borrows of `s.immune`/`s.members` in `Areas::apply_to_selected`; `refs_settings`'s
  `&|i| reg.pid_of(i)` coerced to `&dyn Fn(ItemId) -> Option<Pid>`; the effect/watch closures in
  `interface::areas::declare` capturing `reg` and `pending`; `area_targets.rs` reaching
  `Cards`/`Owner` private fields and `inner_area` from a child module, and `camera_view_of` made
  `pub(crate)`; the null-stage test's timing (it waits for the aimed `SetArea` rather than sleeping
  where a camera may glide).
- **No third target coordinate.** 04.T02's 3D target (R0896) and region shapes (sphere, plane with
  thickness, extruded shape, surface patch: R0891) are not built; a z target would be the new
  settle-to-target effect D04.6 asks to integrate as a closed-form critically damped attractor.
  Rotated Rooms/caves (R0903) are not exercised: stage 021's Areas are flat and unrotated.
- **The target's handle shows the set target, not the bound one.** While bound, the canvas handle
  and "Target X/Y" show `Spec::target`; the force arrows (the watched Area's real forces) show where
  it pulls. The Stage does not report "unresolved" to Content: an unresolved cursor or camera keeps
  the last point silently; only a removed followed object is said on the page.
- **Membership by object is per element, not per Record**: an added element is affected whatever
  the filter; an immune one is not affected by this Area at all (forces, sorting, size, and its
  shield). Other Areas' effects on it are unchanged. Up to 256 objects per list.
- **Saving is the scene path** (placement settings, no undo step), like every other Area setting;
  the one-store command path for Areas as model data is not this stage's.
- **How near the target a body rests.** A pulled body falls asleep once it creeps slower than
  the sleep speed (2 units/s), which under the simple law and the canvas damping (4/s) happens at
  roughly d ≈ 2 ÷ (slow root of λ² + 4λ + strength/R). The first CI run of the showcase used the
  old playground's strength 180 in an 800-unit Area (R = 400): the eligible card fell asleep about
  17 units short and the 10-unit check failed. The showcase now pulls at 500, as
  `area_members.rs` does (rest within about 6 units). The engine was right; the fixture was weak.
- The case's pebble motion check (`wait for group "Physics 1" moving`) depends on the playground's
  pebbles resting near its centre first, as `workspace-showoff.case` shows they do.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
