# Stage 095 — handoff note (agent, 2026-12-05)

Notes beside `095-let-fiote-inspect-a-live-frame.lingua`, which agents do not edit. Branch
`stage-095`, cut from `stage-094` (its provider; 017 is on `main`). **Nothing here was compiled or
run by the agent** (the swarm's rule): the code, the tests and the case wait for CI. The stage is
not passed. No test or showcase calls a model provider, opens a network or a camera.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Expiring frame references (CV.R03, DCV.8) | `crates/av/src/feed.rs` | `Feeds::frame_ref(source, viewer, now, ttl)` issues a `FrameRef` (token, viewer, the frame's `FrameMeta`, expiry) only to a viewer allowed pixels; the reference carries metadata, never pixels: the surface is held for it inside the feeds. `resolve` uses it once and refuses it when revoked, expired or stale (the source's generation changed: format, pose or calibration); the reference is spent and its frame released whatever the answer. `peek` reads it without spending it; `release_ref` gives it back; `expire(now)` sweeps unused ones. Revoking a viewer, downgrading it to metadata, a failed provider or the last consumer's release retire its references (remembered as revoked, at most 64 a source) |
| Vision operators and Fiote (VSN.T01, CV.R05 inspect-once, CV.R09) | `crates/av/src/feed/vision.rs` | `Operator` (declares name, version, modality, frame count, outputs, where it runs, whether it needs calibration; reads a `Lease` in place). `LightAndObject`: an actual image operator on a 64 × 48 sampling of the luma: the background's median classifies the light (off, dim, on) and the samples that stand 40 levels from it give the object's centre in the delivered picture's pixels, with a confidence and its coverage (the whole picture, image space). Fiote is an `Actor` (`answer(&Ask) -> Choice`), `Scripted` in tests and the Laboratory. `Ask` carries the reference, the camera's descriptor, the operators on offer and, **only when the grant lets pixels go to the provider**, a 64 × 48 thumbnail; metadata-only viewers get no reference at all |
| Budget (DCV.6) | same | `Inspector` with `Budget { per_second }`: checked before a reference is issued (an over-budget request holds no frame) and again before the run; the operator runs on the CPU on the sampling, never on the frame's GPU path. `ask` (Fiote) and `native` (the inspector's control) give the same `Pending`; `run` resolves and infers |
| Laboratory | `crates/interface/src/driver/frame_inspection.rs`, `panel.rs` ("Inspect a frame", beside "Camera feeds"), `driver.rs` | Fiote, the native control, then Fiote again on frames 1, 31 and 61 (light off, on, dim; the object moving), each compared with the fixture; the visitor revoked between ask and run; the owner answered, then an over-budget request |
| Driver case | `crates/interface/cases/workspace-095-frame-inspection.case`, in `BUNDLED`, tag `workspace` | The bench end to end |

## Completion check

| Check | Covered by |
| --- | --- |
| Change the visible input and compare the model observation with the independent fixture | `feed::vision::tests::fiote_and_the_native_control_see_the_input_change_as_the_fixture_says`: frames 1, 31 and 61 of the 1080p doorway feed; the light (off, on, dim) equals the fixture's level classified, the object centre is within one sample step (30 × 22.5 px) of the fixture's square centre; Fiote and the native control use the same path; afterwards no reference holds a surface |
| Revoke access before inference: rejection and frame release | `revoking_access_before_inference_is_refused_and_releases_the_frame`: surfaces held 2 → 1 on revocation, `Refusal::Reference(RefRefused::Revoked)`, no run counted; the owner is still answered |
| Expiring references, stale mappings, budget, pixel permission | `expired_and_stale_references_are_refused_and_released`, `the_budget_caps_inspections_before_any_frame_is_held`, `pixels_reach_fiote_only_when_granted_and_metadata_access_gets_no_reference` (also: an offline provider spends nothing) |
| Showcase | `driver::frame_inspection::tests::the_frame_inspection_agrees_with_the_fixture_and_refuses_after_revocation` and the case |

## Replay

```sh
cargo test -p lince-av feed::vision
cargo test -p lince-interface frame_inspection
lince-interface drive crates/interface/cases/workspace-095-frame-inspection.case
```

In the program: Laboratory → **Inspect a frame**. Observed: not run.

## What is real and what is modelled

- **Real:** the reference lifecycle (issue, spend once, revoke, expire, stale), the budget, the
  permission split (metadata, pixels, pixels to the provider), and the operator: it reads the
  decoded pixels and its answers are compared with the fixture's parameters, not with its own
  output.
- **Modelled:** Fiote. The card asks for "an actual supported vision model"; the swarm's rule
  forbids calling a real one, so Fiote is a scripted `Actor` choosing among the offered operators.
  An image-capable provider would be another `Actor` given `Ask::image` (or a provider attachment
  of the referenced frame); a learned model (`tract-onnx`, `candle`) would be another `Operator`.
  Neither crate is in the workspace.
- **Modelled:** the GPU decode, as in stage 094 (`SurfaceDouble`).

## Limits

- **Not compiled, not run.** Places least sure to compile: `Feeds::frame_ref`'s borrows of
  `a.preview` and `a.refs` and the write to `self.next_ref` after them; `Scripted(pick)` with a fn
  item as the closure; the `seen` vector captured by the scripted closure in a loop in the tests;
  the `#[allow(clippy::too_many_arguments, reason = …)]` on `Inspector::ask`.
- Stage 017's selection context is not yet attached to the vision `Ask` (the camera's descriptor
  and binding are); the delegation `Desk` of 012/017 still speaks model-document operations only.
- One frame at a time: windows of several frames and several sources (VSN.T03) and watches are
  stage 096's.
- The card's completion box and handoff line are the owner's to fill in the `.lingua`.
