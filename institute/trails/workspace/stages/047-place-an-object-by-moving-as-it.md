# Stage 047 — handoff note (agent, 2026-12-05)

Notes beside `047-place-an-object-by-moving-as-it.lingua`, which agents do not edit. Branch
`stage-047`, cut from `main` (providers 044 and 046 are there). **Nothing here was compiled or run
by the agent**: the code, the tests and the case wait for CI and the owner's run. The stage is not
passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Profile | `crates/interface/src/possession.rs` | `Profile` (top speed, acceleration, turn rate about the parent's up axis, the local forward axis, the snap of a committed position) and `compile`: the profile as one `lince_kernel::Form` checked by the kernel's one checker and evaluated by its one evaluator (DEX.3). Ports: forward and turn intents (dimensionless, clamped to ±1) and a step (seconds); the speed is a state slot (m/s); the change of speed is limited by acceleration × step; outputs are the advance (m) and the turn angle (rad) |
| Movement | same | `Possession::step` turns the proposed pose about the parent's up axis and moves it along its local forward axis by the form's advance: authored, kinematic, no solver island (DEX.2); `press` holds an intent for a time, then releases it so the profile brings it to rest |
| Place | same | `Possession::enter` holds a preview overlay over the store's revision (the captured root). Steps change only the proposed pose; the accepted pose is beside it. `cancel` drops the preview. `commit` snaps the position to typed millimetres and publishes one guarded move: one receipt. A move from a capture another writer has since overtaken is kept as a conflict and nothing commits. `Committed::undo` applies the guarded inverse as a new edit. `reopen` reads the store back from disk |
| Laboratory | `crates/interface/src/driver/possess.rs`, a row in `driver/panel.rs` | "Possess Bracket assembly 1", "Forward", "Turn left", "Turn right", "Cancel possession", "Commit placement", "Undo placement", "Reopen store"; the lines show the accepted and proposed poses, the other copy and the store's receipts |
| Driver case | `crates/interface/cases/workspace-047-possess-to-place.case`, in `BUNDLED`, tag `workspace` | The completion check end to end |

## Completion check and what covers it

| Check | Covered by | Notes |
| --- | --- | --- |
| Move and turn one of two shared-definition objects; cancel once, then commit, undo and reopen with the other copy's pose intact | `possession::tests::move_turn_cancel_commit_undo_and_reopen_keep_the_other_copy` (cancel writes nothing; the commit is one receipt at (0.854, 0, −0.354) m turned 45°; the second copy and the shared assembly definition unchanged; undo and reopen give both starting poses); `the_profile_compiles_to_the_one_form_and_limits_speed`; `a_move_from_a_stale_capture_does_not_commit`; the case | |

## Design items

- **DEX.2 Movement** — authored kinematic translation and turn; nothing is simulated. *Not done:*
  supported-surface following over navigation queries and collision against query-only
  colliders (no kinematic character controller exists yet in the tree).
- **DEX.3 Profiles** — in code: a profile is typed data compiled to the one form.

## Remaining limits

The intents come from Laboratory buttons (keyboard-accessible), not a configurable input binding
or a held key; the viewpoint does not follow the possessed occurrence in a 3D view; Play (POS.T03),
grants and revocation (POS.T04) are later stages'. No codec change.

## Unverified

Everything compiles only in CI. Places I am least sure of:

- `possession.rs`: the `clamp` closure building nodes on `&mut Form`; the unit checker accepting
  every product (speed × step, acceleration × step, rate × step); `Checked` being `Debug`.
- `driver/possess.rs`: closures coerced to `fn(&mut Session) -> Result<String, String>` in the
  actions array; `drop(held)` on one arm before `show`.
