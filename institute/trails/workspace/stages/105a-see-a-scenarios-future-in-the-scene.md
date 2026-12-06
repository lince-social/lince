# Stage 105a — handoff note (agent, 2026-12-05)

Notes beside `105a-see-a-scenarios-future-in-the-scene.lingua`, which agents do not edit. Branch
`stage-105a`, cut from `stage-105` (its provider; 005d is on main). **Nothing here was compiled or
run by the agent**: the code, the tests and the case wait for CI and the owner's run. The stage is
not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Binding | `crates/interface/src/operations/scene.rs` | `ScenarioScene`: fixture B56's accepted scene (a plot, a water tank, an old fence) as a model document on the one store (`ModelStore::create_dir`), and the scenario as an `Overlay` of kind Scenario over its held root, in the planner's name. Each queued edit carries the calendar day it takes effect on stage 105's calendar: the fence removed and the tank moved on Mon 14 Dec, and the shed's five parts on three delivery dates (foundation and floor Mon 14, the walls Wed 16, the roof Fri 18 December). `view(principal, position)` applies the queued edits up to that date to a copy of the accepted document and compares it with the accepted one: `Style::Ghost` (only in the scenario), `Moved` (shown at both places), `Removed` (marked), `Accepted`. Nothing is written to draw it |
| Keep and Discard | same | `keep(part)`: the part's edit alone in a draft overlay, the proposal, published through the store's field-level acceptance: one receipt; the rest is held again over the new revision. `discard()`: the scenario's queue dropped, the accepted revision compared before and after |
| Grants | same | The scenario is granted to the planner; a principal without the grant gets the accepted scene alone, with no scenario row or name |
| Not accepted objects | same | At planning, an accepted edit naming a scenario occurrence is submitted and refused (`Refusal::Op`), nothing written; the lines count scenario occurrences carrying no Record |
| Laboratory | `crates/interface/src/driver/scenario_scene.rs`, rows in `driver/panel.rs` | "Show in scene" beside "Delay preview"; "Earlier", "Later", "As visitor", "As planner", "Keep Shed foundation", "Discard the rest" and the "Scenario time" slider (0 to 3: before any delivery, then each date), all the old `look` and slider controls; the lines in the Laboratory's results |
| Driver case | `crates/interface/cases/workspace-105a-scenario-in-the-scene.case`, in `BUNDLED`, tag `workspace` | The card's showcase: Show in scene, move through the dates, visitor, keep the foundation, discard the rest |

## Completion checks and what covers them

| Check | Covered by | Notes |
| --- | --- | --- |
| 1. Plan a shed in a scenario; its parts appear ghosted on their delivery dates as the slider moves | `operations::scene::tests::the_parts_appear_ghosted_on_their_delivery_dates` (0, 2, 4 and 5 ghosts at the four positions; the moved tank at both places, the removed fence); the case | The ghosts are listed with their style; see the limits for drawing them in the 3D view |
| 2. Discard the scenario and compare the accepted scene's revision before and after: equal | `discarding_leaves_the_accepted_revision_equal`; the second half of `keeping_one_part_gives_one_receipt_and_an_ordinary_occurrence`; the case | The revision is the store's content-addressed root |
| 3. Keep one part: one proposal, one receipt, an ordinary occurrence; a restricted visitor sees no scenario not granted | `keeping_one_part_gives_one_receipt_and_an_ordinary_occurrence` (one receipt in the store, the foundation `Accepted`, four ghosts left); `a_visitor_without_a_grant_sees_no_scenario`; the case | |

## Design items

- **D13.12 Scenario in the scene** — the style flag is computed per occurrence by comparing the
  scenario's document at a date with the accepted one; the Laboratory lists it. *Not done:* the
  desktop's 3D view does not yet draw the ghost style (translucent material, a marker for
  removed, a line between a moved occurrence's places); that needs the workspace renderer's
  material path and is the remaining part of SCV.T01.
- **D13.4 Scenarios as overlays** — the scene's scenario is the one store's own `Overlay` of kind
  Scenario: unpublished edits over a held root, a proposal is a draft overlay published through
  acceptance, discarding drops the queue. Stage 105's operational scenario stays the tabular
  preview, as D13.12 says.
- **M1** — one store; receipts from its log; the revision its root hash.

## Remaining limits

Grants are principal names held by the scenario, not stage 016's source grants. The scenario's
dates are declared per edit; they are not read from stage 105's delay preview, which plans
mineral and product, not the shed.

## Unverified

Everything compiles only in CI. Places I am least sure of:

- `operations/scene.rs`: the closure `edit` capturing `planner` while `planner` is later moved into
  the struct; `keep`'s borrow of `self.scenario.document()` ending before `self.scenario` is
  replaced; the slice pattern `([receipt], 0)`.
- `driver/scenario_scene.rs`: the `Rc<dyn Fn(&mut World, &str, Vec<String>)>` callback built in
  `panel.rs`; `RefCell` borrows released before `show` runs; the slider effect setting the
  panel's signals.
