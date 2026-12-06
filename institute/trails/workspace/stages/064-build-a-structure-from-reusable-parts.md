# Stage 064 — handoff note (agent, 2026-12-05)

Notes beside `064-build-a-structure-from-reusable-parts.lingua`, which agents do not edit. Branch
`stage-064`, cut from `stage-062` (relations of 034, exact part histories of 062), with
`origin/main` merged. **Nothing here was compiled or run by the agent**; the stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| The structure on the one store | `crates/world/src/building.rs`: `building`, `Structure` | A room on a 4 × 3 m slab: four walls placed from two shared definitions ("Wall 4 m", "Wall 2.6 m"), each fixed on the slab by a relation ("On slab", stage 034); a door (900 × 2100 mm) in the south wall and a window (1200 × 1000 mm, 900 mm sill) in the north wall. Every part is a stage 062 exact block (its source dimensions, `Placement::shape`); every definition requires its material, a material definition (Concrete, Oak, Glass: the assignment). |
| Openings as hole features (D07.1) | `building::walls`, `DOOR_LIMITS` | An opening is a placement framed in its wall, held by a prismatic joint along the wall ("Along wall") whose limits keep it inside the wall; moving it is posing one coordinate (`relation::pose`: one `Relate` and one `Move`), never a topology edit of the wall. |
| Drawings from the accepted geometry | `building::plan`, `section`, `elevation`, `Drawing` | Read from the document each time through `walls`: the plan cuts every wall 1.2 m above its bottom and leaves a gap for each opening the cut crosses (rectangles per solid piece, and a text line per wall); section A–A cuts a wall along its centre line with its openings as holes (heights in the root frame); the elevation projects the wall's outer face. |
| Sources | `building::sources` | Each definition with its block dimensions and its materials. |
| Laboratory showcase | `crates/interface/src/driver/structure.rs` | The Castle "Structure" (store kind `workspace.structure`; a button on the Laboratory panel's assembly row), over stage 034's bench Castle, its store in `<data>/workspace-structure/<item id>`. Rows: the south wall's plan line, section A–A, the elevation, the sources, the store; field "Door centre from the south wall's centre (m)"; "Move door", "Reopen structure". |
| Driver case | `crates/interface/cases/workspace-064-structure.case`, in `BUNDLED`, tag `workspace` | Pictures `workspace-064-structure`, `-moved`, `-reopened`. |

No new codec numbers: placements, relations (bit 6, op 50) and shapes (bit 7, op 51) of stages 034
and 062.

## Completion check and what covers it

| Check | Covered by |
| --- | --- |
| Move an opening and inspect its new position in plan and section | `building::tests::a_moved_opening_shows_in_plan_and_section` (door from 0.55–1.45 m to 2.05–2.95 m along the wall in the plan text and lines and in section A–A; past the wall's end refused); `structure::tests::a_moved_door_shows_in_plan_and_section_and_reopens`; case |
| Save and reopen with the source dimensions and material assignments intact | `structure::tests` (the sources line identical after reopen, the door where it was moved); `building::tests::the_structure_is_valid_and_its_walls_share_definitions` (four walls from two definitions, materials read from `requires`); case |

## Replay

```sh
cargo test --locked -p lince-world building
cargo test --locked -p lince-interface driver::structure
lince-interface drive crates/interface/cases/workspace-064-structure.case
```

Place **Structure**: "Plan at 1.2 m: south wall 4 m long, Door 0.55–1.45 m · N lines" and "Section
A–A: Wall 4 m 0–4 m from 0.2 to 2.9 m; Door 0.55–1.45 m from 0.2 to 2.3 m". 0.5 in the field,
**Move door**: Door 2.05–2.95 m in both. **Reopen structure**: "Reopened: dimensions, materials and
the door's position as saved", the sources line unchanged. Observed: not run.

## Remaining limits

- Drawings are line segments and text, not yet drawn in a view or exported; no hidden-line removal
  (D10.2's hidden-line view), no hatching, no associative dimensions on the drawing.
- Walls are blocks without joins: corners overlap or butt as placed; no roofs, furniture or system
  presets; openings are rectangular and do not cut the wall's exact solid (the wall's volume does
  not lose the opening; takeoff of 11.T02 is later work).
- The shared definitions carry no dimensions of their own: each placement holds its block (stage
  062's placement-level history). A definition-level parameter set is later work.
- Density and mass are not read (no material-property stage yet).
- Completion boxes and the card's handoff are the owner's.

## Least sure to compile

- `crates/world/src/building.rs`: `walls`'s `let (Some([..]), Ok(frame)) = (..) else`, and the
  `filter_map` closure using `?` on `Option`; `sources`'s `BTreeMap` keyed by `(String, [u64; 3])`.
- `crates/interface/src/driver/structure.rs`: the `find` closure with a block expression after `&&`.
