# Stage 177 handoff note (agent, 2026-12-06)

These notes go with `177-simulate-an-attached-garment.lingua`, which agents do not edit. **Claude coded this stage at the owner's request.** It had been reserved for Codex. The stage has **not passed**. Following the swarm's rules, the code was written without being compiled or run. CI on the `stage-177` branch compiles it, runs clippy and runs the tests of the changed crates. Nothing has been measured on the reference machine, and the showcase case has not been run.

Branch `stage-177` was cut from `origin/main`. Stage 142 (with 143), 038 and 039 were already merged there, so merging `origin/stage-143` changed nothing. The selected nonlinear export named on the card does not exist yet: the method below needs no nonlinear material (small strain, linear line stiffness), so it does not wait for it.

## Selected method, reference and limits

The card marks this study deferred until one method is selected and its reference and limits are pinned. This is that selection, published in code as `lince_dynamics::garment::METHOD`.

| Item | Selection |
| --- | --- |
| Method | **`garment-warp-weft/1`**. A woven or knit panel is a lumped warp–weft–shear network. It has an areal density (kg/m²), line stiffnesses (N/m), a flat rectangular rest shape, mass-proportional damping (1/s), floor and sphere contacts, and an explicit map from its top nodes to links of the stage-142 articulated chain. Each `Attachment` holds a node at a fraction along a link plus an offset that turns with the link. Its point at rest must be the node's rest position within 1 µm, or the garment is refused |
| Tiers (D21.9, D18.6) | **Interactive:** small-step XPBD. Each substep does one Gauss–Seidel pass over compliant distance constraints (compliance 1/k, multipliers reset), then contact projection. It runs on the CPU within a projection budget a frame. **Validated:** backward Euler on the same network's energy. Each step is minimised by Newton's method with exact spring Hessians projected to positive semi-definite, Jacobi-preconditioned CG and an Armijo line search, with penalty contacts (10⁴ N/m). Its static drape is the network's exact equilibrium to 1e-10 N |
| Reference case | A 0.32 × 0.4 m knit panel of 5 × 11 nodes: 0.2 kg/m², 10 N/m warp and weft, no shear, damping 10 1/s. It hangs from the whole length of the B41 mechanism's upper link at rest. Authored in code (`panel`), nothing downloaded |
| Independent reference | The closed-form drape of a hanging panel without shear: the vertical drop at depth y is `u(y) = ρ·g·(H·y − y²/2)/Y_warp`, with no sideways motion. With lumped masses (half at the bottom row), the network's equilibrium equals it at every node. Bottom drop: 15.696 mm |
| Covered inputs | 2–32 × 2–32 nodes; 0.01–4 m a side; density 0.01–5 kg/m²; warp and weft 0.1–10 000 N/m; shear 0 or 0.1–10 000 N/m; damping 0–100 1/s; floor and sphere colliders |
| Conditions | Small strain. The closed form needs no shear, a fully attached straight top edge, a resting rig and no contact. Elsewhere the tiers are compared with each other |
| Error bounds | Validated: every node within 1 µm + 0.01 % of the bottom drop. Interactive (≥ 20 substeps at 60 Hz): within 3 % of the bottom drop. Tiers with shear: within 5 % of the shear-free drop of each other. Contact penetration: under 1 µm on the interactive tier, under the panel's weight / 10⁴ N/m on the validated tier |
| Resource bounds | At most 1024 nodes. Interactive: at most 16 384 constraint projections a 1/60 s frame (the reference uses 3760). Validated: at most 50 Newton iterations a step, and CG capped at 4 × the unknowns |
| Unsupported, said in the card | Bending, folds and wrinkles; self-contact; friction; Poisson coupling; the closed form with shear or a moving rig |

Before choosing the bounds, I checked the interactive tier's bias with a throw-away Python transcription of the same XPBD loop. That transcription is not in the repository and is not evidence. After 4 s it gave a worst node 0.93 % off at 20 substeps, 0.04 % at 40 and 0.10 % at 80. With 10 N/m shear, the bottom drop was 14.50 mm at 40 substeps.

## What was built

| Item | Where | What |
| --- | --- | --- |
| The garment | `crates/dynamics/src/garment.rs` | `Garment` (grid, origin, `Material`, `Attachment`s, `Collider`s), with lumped `mass`, the `springs` network (warp rows from the top, then weft, then diagonals), `validate` against the chain at rest, `reference_drop`, and a text form (`save` and `open`, shortest round-trip reals, refusals by line). `Sim` (tier, substeps) advances a `frame` while the chain moves from its last pose to a new one (hinges and tip, as `Chain::points` / `Articulation::points` give them). Held nodes follow their attachments, interpolated over the substeps. A refused frame restores the state. `hang` runs frames with a cancellation, which keeps the reached state. Readouts: `bottom_drop`, `reference_error`, `attachment_error`, `penetration`, `max_strain`, `fingerprint` and `work` (frames, steps, projections, Newton and CG iterations), plus wall time |
| Showcase | `crates/interface/src/driver/garment.rs`, a line of its own in `driver/panel.rs` | The **"Attached garment"** button (see below) |

## Completion checks (written, not run)

`crates/dynamics/src/garment/tests.rs`:

| Card check | Test | Expected |
| --- | --- | --- |
| Compare a drape measure with the independent reference | `the_closed_form_is_the_hanging_strip_formula`, `the_interactive_tier_holds_the_frame_budget_and_the_reference`, `the_validated_tier_meets_the_same_reference_tightly` | The closed form gives 15.696 mm. The masses sum to the panel's mass. The network has 94 elements without shear and 174 with. Interactive at 40 substeps after 240 frames: every node within 3 %, attachment error under 1e-12 m, 902 400 projections (3760 a frame). Validated at 1, 2 and 4 steps a frame: within 1 µm + 0.01 % |
| Check time-step sensitivity | `the_time_step_is_swept_on_both_tiers` | 20, 40 and 80 substeps each within 3 %, and 80 no worse than 20. Validated drapes at 1 and 4 steps a frame agree within 2 µm + 0.02 % |
| Reopen the saved attachment | `the_saved_attachment_reopens_and_replays` | `open(save(g)) == g` and the text is unchanged. The reopened garment replays to the same fingerprint and positions. A foreign head (line 1), a bad number (line 4) and an unknown item are refused |
| Interactive tier first, holding the frame budget; then the validated solver on the same reference | the tests above, `with_shear_the_tiers_agree_with_each_other` | The mean wall time a frame is under 16.7 ms (measured in the test's own build). With 10 N/m shear the closed form is refused, the tiers agree within 5 % of 15.696 mm, and the panel drops less than without shear |
| Contacts | `contacts_hold_on_both_tiers` | A floor 5 mm under the bottom edge, and a ball under its middle. Penetration is under 1 µm (interactive) and under weight/10⁴ (validated). The middle of the bottom edge drops under 80 % of its free drop |
| Explicit map to the authored rig | `the_garment_follows_the_mapped_rig`, `a_bad_map_or_material_is_refused` | Driven through stage 142's `Articulation` (the B41 rig's map) bending the upper link up to 20° down for 1.5 s: attachment error under 1e-9 m every frame, finite positions, strain under 0.5, and the far corner follows the link down. Refused: a wrong `along`, link 7, a node attached twice, no attachments, negative density, 40 columns, and a pose of another chain (the state is unchanged) |
| Cancellation and quota | `cancellation_and_quota_keep_the_reached_state` | A cancel after 10 frames stops at frame 10, and continuing from there matches a 10-frame run. 1000 projections a frame, 6 frames against a quota of 5, and 1 Newton iteration (`NonConverged`, state restored) are refused. So are 0 substeps |

```sh
cargo test --locked -p lince-dynamics garment
cargo test --locked -p lince-interface --lib driver::garment
```

## Laboratory showcase

The Laboratory panel's **"Attached garment"** button sits on its own line. The status comes first: `Attached garment: interactive tier within the reference (… % of the 15.696 mm drop), validated within (… %); inside the frame budget; reopened and replayed`. The lines below it show:

- the method and the panel
- the interactive drape, its work and wall time a frame
- the validated drape with its Newton and CG iterations
- the substep sweep
- the shear comparison
- floor penetration on both tiers
- the swing through the articulation
- the reopened replay, the cancellation and the refused over-budget frame
- the unsupported list, the error bounds and the resource bounds

**Replay:** `crates/interface/cases/workspace-177-attached-garment.case` (tag `workspace`, registered in `BUNDLED`). **Not run.**

## Remaining limits

- **Bending and folds.** The model has no bending stiffness, so a draped fold or wrinkle is not a validated quantity. The reference drape is flat, where bending carries no load.
- **One reference case.** Only the shear-free hanging panel has a closed form. Shear, contact and a moving rig are covered by tier-to-tier agreement and constraint errors, not by an independent reference.
- **Planar chain.** Attachments ride stage 142's planar chain, whose links turn about z. A skinned 3-D body (stage 038's surface) is not yet an attachment target.
- **Frame budget.** The frame budget is the mean wall time of the test's own build over 240 frames, not a named-machine percentile.
- **Not covered.** Source-edit transfer of a running garment, the GPU, and strands (stage 178).
