# Stage 046a — handoff note (agent, 2026-12-05)

Notes beside `046a-grow-a-pattern-in-a-field-of-cells.lingua`, which agents do not edit. The stage
is **not passed**: the code was written without compiling or running it (the swarm's rule; CI on
the `stage-046a` branch compiles it, runs clippy and the tests), so nothing below is measured or
observed yet. Built on stages 032a (the sparse field and its stencil kernel) and 044a (the event
kernel and its master), merged into this branch.

## What was built

| Item | Where | What |
| --- | --- | --- |
| AUT.T01, M5.R4 — rules in the kernel's typed form | `crates/automata/src/rule.rs` (`RuleDef`, `compile`, `CellRule`) | A rule names its neighbourhood (four or eight in the plane), its states (2 to 4) and its next state as a bounded expression of the event kernel over `state`, `n` and one count per state. `lince_kernel::expression` checks it with the one checker; the kernel's one evaluator then fills the transition table over every state and count. A mismatched rule is refused with the kernel's own `Refusal` (`RuleError::Refused`). Presets: `life` (B3/S23) and `two_species` (Life's births and survivals, a cell born as most of its parents) |
| M7.R4 — one stencil kernel | `crates/world/src/field/stencil.rs` | The kernel of 032a, extended rather than duplicated: `Rule::DIAGONALS` gathers the four diagonal rows of the x–y plane across brick edges (`Rows::diagonals`), `Rule::PLANAR` walks only the plane z = 0 (the other planes keep their samples). `TypedField::step` is generic over the rule; `TypedField::brick` reads a brick's samples and `TypedField::changed` says whether the last step changed any. Diffusion and the 3D automaton are unchanged |
| AUT.T01, M5.R6 — the activity | `crates/automata/src/garden.rs` (`Garden`, `Pattern`, `GardenState`) | A typed field (one component, unit `1`) over whole bricks of a region; outside it the empty background is a fixed boundary. Implements `Stepping`: clock of 10 ms a generation, inputs `x`, `y`, `paint`, outputs `live`, `generation`, state = generation + cells, FNV-1a state hash over the rule's table, region, generation and cells. A generation that changed no cell puts the field at rest: `next_due` is `None` until a cell is painted (M5.R3) |
| Master input | `crates/kernel/src/master.rs` (`Master::set_input`) | One small addition: an input from outside reaches a domain through the master (painting a cell, running or paused) |
| AUT.T02 — Laboratory controls | `crates/interface/src/driver/garden.rs` | The **Cell garden** Castle, on the Laboratory panel's shelf (button "Cell garden", beside "Block of clay") and in the store (Castles). The field is one picture (256 px, drawn as a texture at 512 px); press or drag through "Garden" to paint with the brush. Run, Pause, Step, Reset (the master's shared controls) and Undo; Rule (Life-like, Two species), Paint (state), Region (64, 128, 256), Speed (5, 10, 30, 60 a second); Scatter seed, Clear, "Check a mismatched rule". Generations run as jobs; while running a Content timer asks for the next one at the speed set; paused or at rest no timer is set. A cell painted at generation 0 changes the seed Reset returns to. The placement saves rule, region, speed, seed, state and generation; a reopened garden builds the seed and restores the state |

## B52 proofs (unit tests, written but not run)

`crates/automata/tests/b52.rs`:

- `a_blinker_and_a_pulsar_return_to_their_start_after_their_periods` — period 2 and 3 on
  256 × 256, not back before.
- `a_glider_moves_one_cell_diagonally_every_four_generations` — 400 generations move it by
  (100, 100) on 256 × 256; at the far corner it meets the fixed boundary.
- `the_same_seed_gives_the_same_state_hash_at_generation_1000` — two runs from one scatter seed.
- `the_stencil_kernel_equals_a_cell_by_cell_reference_across_brick_edges` — 24 generations of both
  presets on 64 × 64 against a per-cell reference using the rule's own table.
- `a_paused_field_makes_no_wake_ups` — through `Master` and `drive`: 100 wake-ups in a running
  second, 0 in a paused minute, Step while paused, Reset to generation 0.
- `a_field_at_rest_makes_no_wake_ups_until_a_cell_is_painted` — a block rests after one
  generation; a blinker painted through `Master::set_input` wakes it.
- `a_rule_with_mismatched_types_is_refused_by_the_shared_checker` — `if n == 3 then true else
  state` refused as `Mismatched values: a truth value if a whole number`; a rule mixing a count
  and metres refused too.
- `paint_while_paused_step_once_undo_save_and_reopen` — undo by the master's snapshots; save as
  the pattern's text; reopen from the seed plus the saved state gives the same hash.
- `a_region_of_256_by_256_steps_inside_the_frame_budget` — `#[ignore]`d timing (median < 1/60 s),
  for a release build: `cargo test --release -p lince-automata -- --ignored`.

Also unit tests in `rule.rs`, `garden.rs`, the new stencil test
`the_kernel_gathers_the_diagonals_of_the_plane_across_brick_edges` in
`crates/world/src/field/tests.rs`, and the Castle's own tests in `driver/garden.rs`.

## Laboratory showcase

Driver case `crates/interface/cases/workspace-046a-cell-garden.case` (tag `workspace`,
registered in `BUNDLED`): open the Laboratory, place the Cell garden, paint, step, undo, switch to
Two species and back, run, pause, step, reset (the "Cell garden check" line says the state hash
matches the seed's), and the mismatched rule refused. **Not run.**

## Replay

```bash
cargo test -p lince-automata
cargo test -p lince-world field::
cargo test -p lince-interface garden
cargo xtask workspace showcase <new-directory>   # the workspace cases, this one included
```

## Remaining limits

- Nothing compiled, run or measured: the frame-budget figure for 256 × 256 is shown in the
  "Cell garden timing" line and the ignored test, but no number is recorded here.
- The planar automaton uses one plane of each 8³ brick; the other seven planes are held but not
  stepped (their memory is the cost of sharing the one field container).
- Two species is a discrete two-species automaton, not the reaction–diffusion pair AUT.T02 names:
  the kernel steps components independently (032a's limit), so a coupled two-component rule is
  left for the kernel's next extension.
- The picture is updated with `World::set_image_pixels` once decoded; until the first decode a
  change may show one update late. Whether the picture node lets the pad take the drags (as the
  Block of clay's thumb does) is unverified.
- Undo keeps up to 64 states in memory (64 KB each at 256 × 256); it is not saved.
- The state is saved when the garden pauses, steps, is painted or reset, not every running
  generation.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
