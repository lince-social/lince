# Stage 008 — handoff note (agent, 2026-12-05)

Notes beside `008-inspect-one-model-in-flat-and-spatial-views.lingua`, which agents do not edit.
Branch `stage-008`, cut from `stage-007` (not merged yet) with `main` and `stage-007` merged
again before the push. **Nothing here was compiled or run by the agent**: the code, the tests and
the case wait for CI and the manager's run. The stage is not passed, and nothing is measured.

## What was built

One model, two views, no second model: the document's frame forest of stage 007
(`DocFrames`) is built once and drawn by 019a's view walk (`crates/world/src/scale/view.rs`)
through the engine's two camera types, `lince_world::camera::Camera` (perspective, the Stage's
spatial camera) and `OrthoCamera` (orthographic, the flat view's camera). Edits go through the one
store and the one command path (`ModelStore::accept`), undo is the guarded inverse as a new edit.

| Part | Where | What |
| --- | --- | --- |
| Orthographic projection in the view walk (03.T03) | `crates/world/src/scale/view.rs` | `Projection` (`Perspective` default, `Orthographic { half_height, depth }`) on `Lens`; `Picture::ortho`; the walk's pixel test uses pixels per unit for an orthographic view; `Picture::project` goes through the view's own projection. Near entries are now placed at their own position (not `pos + (p − pos)`), so two views rooted at one frame draw them bit for bit the same whatever their origins (D03.3) |
| One model in two views (D03.3, D03.4, M3.R5) | `crates/world/src/scale/inspect.rs` | `inspect(doc, ids, views)`: one `DocFrames` and its elements (the one instance list), each `ViewSpec` a camera kept in a document frame and rooted there, so its render unit, GPU cell and near plane come from that frame. `Inspection::pick` (through each view's projection, GPU-placed cells and `f32` offsets) answers the occurrence's `SlotId`; `point_drawn`/`point_error`/`point_true_size`; `shared(a, b)` |
| Specimen fixture (B23 subset), exact units (D02.5, 03.T04) | `crates/scene/src/doc/specimen.rs` | `specimen()`: Specimen (1 nm frame) at (0.25, 0.75, 1) m; Point fixture at (40, 25, 0) nm, 1 nm across (`POINT`); Probe A at x = 0.4 nm, Probe B at x = 0.40002 nm (20 fm apart). `convert` (exact decimal unit conversion, refused when inexact), `same_value`, `exact_metres`, `reexpress` (a frame's unit changed with every child kept in place: one `Declare` plus a `Move` per child, typed coordinates converted exactly), `DISPLAY_UNITS` (nm, pm, Å, m) |
| Laboratory | `crates/workspace/src/scene/views.rs`, `scene.rs`; `crates/interface/src/scene_doc/views.rs`, `scene_doc.rs` | "Flat and spatial views" in the Scene document inspector, Showoff only, collapsed by default, built with the same `look` controls as the sections beside it. Store `showoff-specimen` in the Program's data directory; the views' selection and display unit are kept apart from the model in `showoff-specimen.views` (03.T07) |
| Driver case | `crates/interface/cases/workspace-008-flat-and-spatial.case`, `BUNDLED` in `crates/interface/src/driver/suite.rs`, tag `workspace` | The showcase end to end |

No store format change: every edit uses op tags that 005b–007 already encode (`Move` with typed
decimals, `Declare`).

## Completion checks

| Check | Covered by | Expected |
| --- | --- | --- |
| Select the same occurrence in both views | `lince_world::scale::inspect::tests::a_pick_in_either_view_selects_the_same_occurrence`; `scene_doc::views::tests::*`; the case | A pick where either view draws the point fixture, Probe A or Probe B selects that occurrence's `SlotId`, the same from both views, also after both origins shift; a pick on empty space selects nothing |
| … and reopen it | `scene_doc::views::tests::the_specimen_keeps_its_selection_and_its_exact_values_through_views_edits_and_a_reopen`; the case | Reopening reads the store and the views' own file only; "Reopened the specimen: Probe B is still selected.", lengths still in pm, both views draw the selection |
| Two distinct sub-nanometre authored values stay distinguishable in the source | `lince_scene::doc::specimen::tests::units_convert_exactly_and_back`, `reexpressing_the_specimen_keeps_every_authored_dimension`; `inspect::tests::a_unit_change_and_an_edit_keep_the_drawing_and_the_selection`; the Program test; the case | 0.4 nm and 0.40002 nm (four decimals show both as 0.4 nm) stay distinct in nm, pm, Å and m; through a typed 10 fm move, a change of the specimen's unit to 1 pm (every authored dimension the same exact metres), both undone, and a reopen |
| A point fixture one nanometre across is drawn within a thousandth of its size | `inspect::tests::both_views_draw_the_point_fixture_at_its_true_size`, `both_views_share_one_instance_list_with_their_own_origins`, the unit-change test | Both views (orthographic and perspective) rooted at the specimen: render unit 1 nm, GPU cell 64 nm, near plane 0.5 nm; the point's drawn diameter within 10⁻¹² m of 1 nm and its poles within 10⁻¹² m of their places through the nearest common ancestor; after the unit change, render unit 1 pm and the same check |

## Showcase replay

Laboratory → **Showoff workspace** → Edit → **Workspaces** → **Scene document** → **Flat and
spatial views** → **Open the specimen**. Then **Orthographic view: pick Probe B**, **Perspective
view: pick Probe B**, **Show lengths in pm**, the **X of Probe B (pm)** field and **Apply typed
x**, the **Specimen unit (m)** field and **Change the specimen unit**, **Undo specimen edit**
twice, **Reopen the specimen**. Replay:
`crates/interface/cases/workspace-008-flat-and-spatial.case` through
`cargo xtask workspace showcase <new-directory>`. **Not run.**

## Limits and open points

- **Not compiled, not run, not measured.** Conversion/selection latency, two-view CPU/GPU and
  residency cost are the manager's run.
- **The Stage does not draw the specimen yet.** Both views are `view::Picture`s (cells, `f32`
  offsets, rotations and scales in the view's render unit, with the engine's camera types), the
  form a Stage view would take; the Stage's spatial views still draw the workspace World with one
  fixed 1 cm unit and a 5 mm near plane. Wiring D03.4 into `crates/stage` means giving each
  spatial view a root frame and re-expressing its World rows in that frame's unit — a change to
  the Stage loop and the World's row tables that was not attempted blind.
- **Picking in the showcase** picks at the pixel where the chosen view draws the occurrence (there
  is no picture on screen to click); the pick itself goes through the view's projection to the
  drawn element under that pixel, as a click would.
- **Unit changes** are exact for decimal ratios; a unit whose ratio has no exact decimal (a third
  of a nanometre) is refused, not rounded. Coordinates that came from a pointer are scaled in
  binary and never shown as exact.
- **Unsure to compile:** `SPECIMEN_PARTS.map(&mut define)` over a `const` array in `specimen.rs`;
  the `if let [a, b] = exact.as_slice() && let Some(d) = …` let chain in `scene_doc/views.rs`;
  the `view::probe_error` path inside `Inspection::point_error`, whose parameter is also named
  `view`; the bit-for-bit equality of both views' entries, which rests on near entries now being
  placed at their own position in `view.rs` (a change 019a's and 007's tests also run through).
- **The case** has not been run: whether every control of the opened section fits the 1920 × 2000
  output, and the pixel lines matched with a trailing `*`.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
