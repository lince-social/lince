# Stage 007 — handoff note (agent, 2026-12-05)

Notes beside `007-keep-a-local-measurement-accurate-far-from-the-origin.lingua`, which agents do
not edit. Branch `stage-007`, cut from `stage-006` with `stage-019a` and `main` merged. **Nothing
here was compiled or run by the agent**: the code, the tests and the case wait for CI and the
manager's run. The stage is not passed, and nothing is measured.

## What was built

One coordinate scheme (M3): the frame forest, exact-decimal units, nearest-common-ancestor
relative poses and render units of stage 019a (`crates/world/src/scale`) are reused; the model
document of stage 005c (`crates/scene/src/doc*`) gains the unit each frame declares and the
canvas calibration, saved through the one store and the one command path. No second frame model,
no 128-bit cell, no `big_space`.

| Part | Where | What |
| --- | --- | --- |
| Frame units (D03.1, M3.R1, M3.R3) | `crates/scene/src/doc/unit.rs`, `doc.rs` | `FrameUnit`: exact metres per unit as a typed decimal, rounded once, from 1 fm to 10²¹ m. `Placement::unit` (`None`: one metre, as before): a placement is the frame its frame children are posed in, and their poses are written in its unit. A definition's own slots keep their metres. `Document::unit_metres`, `pose_unit`; `Document::frame` reads each pose in its parent's unit (`Pose::in_metres_of`) |
| Canvas calibration (03.T01) | same | `Calibration`: the metres of one canvas unit and the magnification, both exact decimals; `units_per_metre` is their exact ratio, rounded once. `Document::calibration` (default 0.01 m, magnification 1: the canvas's 100 units per metre). Magnification is kept apart from every pose |
| Ops and fields | `doc.rs`, `doc/field.rs` | `DocOp::Declare { slot, from, to }` and `DocOp::Calibrate { from, to }`, each with its guarded inverse; `Field::Unit(slot)` and `Field::Calibration`, so a unit or the calibration is one field for 005d's field-level acceptance |
| Store encoding | `crates/journal/src/model/codec.rs`, `tree.rs` | Op tags 18 (declare), 19 (calibrate), 20 and 21 (place and remove a placement that declares a unit; 10/11 and 16/17 keep their layouts). Field tags 9 and 10. Placement leaves gain column 12 (units), written only by a leaf one of whose placements declares one; the header gains the calibration as layout version 2, written only when it is not the default. A document that uses neither keeps every chunk, digest and revision it had |
| Fixture B13 | `crates/scene/src/doc/closeups.rs` | `distant_closeups()`: Sparse parent (1 km) at the root; Carrier (1 m) at 149,597,870.7 km, turned 20°; Inspection A (1 µm) at (4,000,000,000.25, 1,000, −250) m with the gauge marks 7 µm apart; Inspection B (1 nm) at (−4,000,000,000.5, −750, 300) m, turned 45°, with the gap marks 0.25 nm apart. `nested_chain()`: sixteen nested frames under the root (100 m down to 0.1 pm, each ~3.4·10⁵ parent units out and turned) and two step marks 7 units apart in the deepest. Both found again by name after a reopen |
| The document as frames | `crates/world/src/scale/document.rs` | `DocFrames::of(doc)`: one `Frames` forest, the document's root a frame of one metre and every placement a frame (pose as cell and offset, `f64` quaternion, uniform scale, unit as declared, reach from its children). `measure` between two placements in a chosen frame, with the stated error. `FramePose` gained `scale` (1 for B48, so 019a's numbers are unchanged bit for bit) |
| Error budget (D03.2, M3.R4) | `crates/world/src/scale/frame.rs` | `Frames::budget(from, to, p)`: per level, `LEVEL_ULPS` (8) units in the last place of what the level carries — the point there, the level's offset, the point's distance from either end's origin — in the target frame's units. Past 16 levels it reports `PathError::TooDeep`, as `rel` does |
| Two distant close-ups (03.T02) | `crates/world/src/scale/closeup.rs` | Two cameras, each kept in its close-up's frame and rooted there (render unit from that frame, M3.R5). Each reads both features through the model in their own frames and, where it draws them, from the GPU's cells and single-precision offsets |
| Clock (D03.7, D03.5) | `crates/interface/src/scene_doc/frames.rs` | The kernel's `Clock` and `Stamp` (`lince_wire::stepping`, stage 044a) — not a second clock: the frames' domain clock ticks at 1 kHz; a carrier move is stamped at microstep 0 of its tick and each camera's reading at microsteps 1 and 2 of the same tick. Geodetic epochs, cosmological distances and femtosecond clocks are not delivered here (D03.5) |
| Canvas link | `crates/interface/src/scene_doc/assembly.rs` | 005c's link of the bracket assembly to a Room member converts canvas units and metres through the document's calibration instead of the fixed 100 per metre (identical at the default) |
| Laboratory | `crates/workspace/src/scene/frames.rs`, `scene.rs`; `crates/interface/src/scene_doc/frames.rs`, `scene_doc.rs` | "Distant frames" in the Scene document inspector, Showoff only, collapsed by default, built with the same `look` controls as the 006 section beside it. Store `showoff-frames` in the Program's data directory |
| Driver case | `crates/interface/cases/workspace-007-distant-frames.case`, `BUNDLED` in `crates/interface/src/driver/suite.rs`, tag `workspace` | The showcase end to end |

## Completion checks

| Check | Covered by | Expected |
| --- | --- | --- |
| Move the parent frame and measure the same local feature from both cameras, against the fixture's independent dimensions and precision limits | `lince_world::scale::closeup::tests::moving_the_parent_frame_changes_no_measurement_from_either_camera`; `scene_doc::frames::tests::the_close_ups_keep_their_measurements_through_a_move_a_calibration_and_a_reopen`; the case | Both cameras give the same local reading of the gauge (7 µm) and the gap (0.25 nm), within the stated budget and below 10⁻⁹ of the dimension; each close-up draws its own feature within a thousandth of its size; after the carrier moves a million kilometres and turns, every reading and both draw lists are the same bit for bit and no canonical pose of the close-ups or marks changed; shifting both cameras' origins changes no local reading |
| Chain 16 nested frames, measure one feature through the common ancestor within the stated budget per level; a seventeenth level reports the limit | `closeup::tests::sixteen_nested_frames_answer_within_budget_and_a_seventeenth_reports_the_limit`, `every_level_of_the_chain_stays_within_its_budget`; the Program test; the case | The step through 16 levels in Nested frame 1 is within `budget` of 7 × (10⁻¹³ / 100); every ancestor of the chain likewise; in the root frame (17 levels) `TooDeep(17)`, shown as "Not answered: the step is 17 levels from the root frame, past the limit of 16." |

Persistence: `lince_journal::model::tests::frames_that_declare_units_and_a_calibration_survive_a_crash_and_a_snapshot`
(B13 built by edits; calibrate, move the carrier, declare a unit, add the chain, each one edit;
crash and reopen from the log; undo as a new edit; snapshot and reopen from the chunks).
Others: `lince_scene::doc::unit::tests::*`, `doc::closeups::tests::*` (ops, inverses, fields,
the 17th frame parent refused), `codec::tests::units_and_calibrations_read_back`.

## Showcase replay

Laboratory → **Showoff workspace** → Edit → **Workspaces** → **Scene document** → **Distant
frames** → **Open the distant close-ups**. Then **Move the carrier frame**, **Undo frames edit**,
the **Magnification** field and **Apply canvas calibration**, **Frame Inspection B** with **Unit
of Inspection B (m)** and **Declare frame unit**, **Chain sixteen nested frames**, **Measure the
step in the root frame**, **Reopen the distant close-ups**. Replay:
`crates/interface/cases/workspace-007-distant-frames.case` through
`cargo xtask workspace showcase <new-directory>`. **Not run.**

## Limits and open points

- **Not compiled, not run, not measured.** Ten and a hundred times the counts, two-view CPU/GPU
  cost and frame timing are the manager's run.
- **The Stage does not draw the close-ups.** The cameras' pictures are 019a's `view::Picture`
  (render unit from the root frame); the Stage's spatial views still draw with one fixed 1 cm
  unit (stage 008 owns D03.4's wiring).
- **Units govern frame children only.** A definition's slots keep metres wherever it is placed;
  a declaration keeps the children's numbers as written (they now mean the new unit), as 005c's
  reparenting keeps a pose as written.
- **Numeric authoring controls** (absolute/relative position, distance/angle fields of 03.T01) and
  sub-nanometre typed edits with undo through unit display (03.T04) are not built here beyond the
  unit field; the gap's 0.25 nm and the units are typed decimals kept as provenance.
- **Unsure to compile:** the closures over `doc`/`ops` passed as `&mut define` to `[&str; N]::map`
  in `closeups.rs`; `each_or(.., None, <Option<FrameUnit> as Codec>::get)` in `tree.rs`; the
  retain closure that adds frames in `DocFrames::of`; `doc::nested_chain()` called while a local
  `doc` is in scope in `scene_doc/frames.rs`.
- **The case** has not been run: whether every control of the opened section fits the 1920 × 2000
  output, and the case's matching (a trailing `*` only).
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
