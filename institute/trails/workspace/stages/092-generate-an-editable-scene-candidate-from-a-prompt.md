# Stage 092 — handoff note (agent, 2026-12-05)

Notes beside `092-generate-an-editable-scene-candidate-from-a-prompt.lingua`, which agents do not
edit. Branch `stage-092`, cut from `stage-041` (083 is already on main). **Nothing here was
compiled or run by the agent**: the code, the tests and the case wait for CI and the manager's run.
The stage is not passed.

**No real model runs here.** The swarm's rule is that no test or showcase contacts a model provider
or the network, so the worker is a `ScriptedWorker` behind the `Worker` trait. The card asks for a
real model-backed Fiote worker and WC.W10 says a hand-authored fixture cannot substitute for real
model execution: that part of the card is **not covered**. A real worker is a `Worker`
implementation that sends the `Job` to Fiote's model invocation and returns its recipe text; the
validation, layout, candidate, preview and adoption below are the path it would publish through.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Worker contract (GEN.T01) | `crates/journal/src/model/generation.rs` | `trait Worker { capabilities(); generate(&Job) -> Result<Text, Text> }`. `Capabilities`: model, version, modalities (`prompt`), operations (`place`), relations (`at`, `against`, `near`, `on`), object limit, seeded. `Job`: prompt, units (`m`), target box, permitted assets by name, landmarks by name with positions, seed, attempt, and earlier failures |
| Recipe and validation (GEN.T02) | same | One line a step: `place <asset> as <key> size <w> <h> <d> <relation>`. Each step is checked for an implemented and advertised operation, a permitted asset of the room (by name, resolved to its definition), a key (lowercase, digits, dashes, unique), sizes within the box, an implemented and advertised relation, and referents that exist (an earlier key or a landmark). Any problem refuses the recipe with `line N: why`; the worker is asked again with every problem, at most `MAX_REPAIRS` (2) times; `Failed::Exhausted` keeps all details. At most 32 objects, 8 KiB of recipe |
| Layout and settle (DWC.4) | same | The worker emits relations, the solver places: from each relation's position it searches a half-metre grid outward for a footprint inside the box keeping `CLEARANCE` (0.5 m, or the step's clearance) from landmarks and floor pieces; `on` stands a piece on its support's top if its footprint fits and the support holds nothing else. A settle check confirms floor or support contact and the box height. Positions are typed to the millimetre |
| Request checks (GEN.T03) | same | Before dispatch: prompt 1 to 1,024 bytes of plain text, the worker takes prompts and advertises an implemented operation, the room is a box of the document with permitted assets, at most 8 landmarks, each a placement in the room whose footprint fits (a contradictory landmark is `Failed::Invalid`) |
| Candidate envelope (GEN.T04) | same | `Candidate`: method (worker, model, version, seed, reproducible), prompt and its revision, the validated recipe and its revision, target revision, log position and frame, the retained landmarks with their captured poses, every object (key, asset, name, position, size, support, provenance: method, recipe step, estimated), the settle result, the attempts and the failures |
| Native preview | same | `Candidate::preview`: a `model::overlay` preview over the held revision, one unpublished edit placing every object; nothing else sees it |
| Adoption | same | `Candidate::adopt(desk, store, delegation)`: refused if the store moved on (`Stale`) or the delegation has fewer edits than objects (`Budget`); then each object is queued and answered on stage 041's desk as an `Operation::Place` in the room, so receipts, scope, the room's box and undo are 041's; afterwards every landmark's pose is compared (`Landmark`) |
| Fixture | same | `village_square()`: a square 24 × 8 × 24 m with a fountain (the named landmark, 4 × 2.5 × 4 m) in its middle, and a catalogue supplying a bench, a tree, a kiosk, a lantern and a tower; `square_grant()` permits all but the tower |
| Laboratory | `crates/interface/src/driver/scene_candidate.rs`, `driver.rs`, `driver/panel.rs` | "Generate a scene", beside "Furnish a room": the run on a scratch store (`tempfile`, removed with the run), in a thread; lines for the worker, the target, each refused line, the candidate, each object, the settle check, the preview, the adoption, the hand edit and the fountain |
| Driver case | `crates/interface/cases/workspace-092-scene-candidate.case`, in `BUNDLED`, tag `workspace` | The showcase's status and lines |

## Completion check

| Check | Covered by |
| --- | --- |
| Generate a small fictional scene while preserving one named landmark | `lince_journal::model::generation::tests::a_scene_is_generated_around_the_fountain_and_one_object_is_edited_by_hand` (6 objects at their solved positions, 5 on the floor and a lantern on the kiosk, every floor footprint clear of the fountain, the fountain's pose unchanged in the preview and after adoption); `driver::scene_candidate::tests`; the case |
| Edit one generated object by hand | the same test: bench-2 moved natively after adoption, with the local operator's receipt; a second adoption of the same candidate is then stale |
| Reject an invalid or unsupported generated operation | the same test (an asset not permitted, `explode`, `hanging`, each with its line, kept in `failures` and told to the repair); `invalid_and_unsupported_recipes_and_requests_are_refused` (a worker that never repairs is stopped after 3 attempts with 9 details; no worker; a worker that takes no prompt; a relation it does not advertise; a landmark larger than the room); `the_solver_keeps_clear_of_the_landmark_and_refuses_what_cannot_settle` (a position on the fountain moved to the nearest clear spot, 8.5 m; a piece too large for its support; a size taller than the box) |

## Not done, and places unsure to compile

- Not a real model execution (see above); no reference images; no cost or compute admission; the
  seed is only recorded, the scripted worker being deterministic anyway.
- Footprints are axis-aligned boxes with no rotation; the "physics settle check" is a geometric
  contact check, not a physics run. No overlap check between pieces stacked on different supports.
- Preview slots and adopted slots differ (the desk mints the adopted ids); `Adopted::slots` maps
  each recipe key to its adopted slot, which stage 093's three-way diff will need kept.
- The candidate is not saved; reopening generated data without rerunning the provider is
  WC.W10's, not this card's.
- Unsure: the slice pattern `let [_, asset, as_word, key, size_word, w, h, d, relation, rest @ ..] =
  words else` and the `&&str` bindings it gives in `step`; `ScriptedWorker<impl FnMut(&Job) ->
  Result<Text, Text> + '_>` as the return type of the test helper `repairing`; the `refused`
  closure used by two `map_err`s in `adopt` (it must be `Copy`).

## Replay

```sh
cargo test -p lince-journal -- model::generation
cargo test -p lince-interface -- driver::scene_candidate
lince-interface drive crates/interface/cases/workspace-092-scene-candidate.case
```

Observed: not run.
