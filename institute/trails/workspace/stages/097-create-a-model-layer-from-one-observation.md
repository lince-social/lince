# Stage 097 — handoff note (agent, 2026-12-05)

Notes beside `097-create-a-model-layer-from-one-observation.lingua`, which agents do not edit.
Branch `stage-097`, cut from `stage-041` with `stage-096` merged (096 was not on main yet; it
merged without conflict). **Nothing here was compiled or run by the agent**: the code, the tests
and the case wait for CI and the manager's run. The stage is not passed.

No recording, camera, dataset or model provider is used. The frames are generated in code
(`observation::fixture`), and the model is an implemented one (`Blobs`, a difference-of-frames
detector over real pixels), not a learned vision model. 096's `lince-av` watch is not called:
`lince-journal` does not depend on `lince-av`, and Model once needs regions of one window rather
than a watch's events.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Camera and calibration (DCV.4, DCV.5) | `crates/journal/src/model/observation.rs` | `Camera`: id, image size, optional `Calibration` and a generation bumped by every `recalibrate`. `Calibration`: pinhole intrinsics, pose in the target's frame (position and rotation), pixel noise, and the pose estimator's position sigma and pixel residual. `ground(u, v)` casts a pixel's ray onto the target's floor plane (Y = 0); `covariance(u, v)` propagates the pixel covariance through the ray-to-plane Jacobian (central differences) and adds the pose variance; `ellipse` gives the one-sigma semi-axes and angle |
| Frames and window | same | `Frame`: camera, clock domain, exposure start, exposure, rolling-shutter readout, luma. `Frame::captured(row, height)` is the exposure midpoint of a row. A window is 1 to 8 frames of the camera's size, one clock, in time order; `model_once` never keeps one |
| Vision model (OMD.T01) | same | `trait VisionModel { info(); detect(camera, frames) }`. `Blobs` (difference blobs 1): last frame against first, each with its mean removed (so an auto-exposure change of the whole image is no event), connected changed regions over 40 levels of at least 4 pixels |
| Model once (OMD.T02) | same | `model_once(store, model, Task { target, floor, camera, window })` gives an `Observed` candidate: target, revision and log position, camera, clock, window times, frame count, model, calibration generation (or none), image-space `Region`s (box, confidence, capture time), and with a calibration ground `Proxy`s (position typed to the millimetre, footprint from the corners' rays, ellipse, capture time; no height: a single view gives none) and `Coverage` (the floor the image corners reach within the target's box, and the unknown share). Without a calibration the regions remain and no spatial output is given |
| Adoption | same | `Observed::adopt(desk, store, delegation, camera, proxy)`: refused when image-space only (`ImageOnly`), when the camera's calibration generation moved on (`OldGeneration { made, now }`), when the document changed (`Stale`) or the budget is short; otherwise every proxy is queued and answered on stage 041's desk as an `Operation::Place` in the target's frame, so receipts, scope, the room's box and undo are 041's. The authored table is untouched |
| Attribution | same | `Layer { observed, slots, receipts }` saved beside the store (magic `LINCEOBS`, format 1, CRC-32C, temporary file, sync, rename) and read back by `Layer::open`: derived data and identities only |
| Fixture | `crates/journal/src/model/observation/fixture.rs` | A room 4 × 2.7 × 5 m with an authored table, a "Observed proxy" part, a ceiling camera 3 m above the floor's middle looking straight down (64 × 48, focal 40 px), its calibration and a recalibration 0.2 m along X, synthetic frames (floor 90, table 60, an 8-pixel object at 220), and an auto-exposure frame (+30, no object) |
| Laboratory | `crates/interface/src/driver/observed_layer.rs`, `driver.rs`, `driver/panel.rs` | "Model once", beside "Furnish a room": the run on a scratch store (`tempfile`, removed with the run), in a thread; lines for the target, the image-space region, the calibration, the proxy, the coverage, the auto-exposure check, the recalibration, the rejection, the adoption, the hand move and the reopened attribution with a search of every file for a frame row |
| Driver case | `crates/interface/cases/workspace-097-model-once.case`, in `BUNDLED`, tag `workspace` | The showcase's status and lines |

## Completion check

| Check | Covered by |
| --- | --- |
| Inspect and adopt an observed layer | `lince_journal::model::observation::tests::an_observed_layer_is_adopted_an_old_generation_refused_and_the_target_reopens` (region box, confidence and rolling-shutter capture time; proxy at 2.9, 0, 3.1 m with a 0.6 m footprint and a 0.0425 m ellipse; coverage 0 to 4 × 0.7 to 4.3 m, 28 % unknown; adoption with Fiote's actor in the receipt; the authored table unchanged; a native move of the proxy) |
| Change calibration and reject a result with the old generation | the same test: recalibrated to generation 2, the generation 1 result is `OldGeneration { made: 1, now: 2 }` and the revision is unchanged; a new run lands at 3.1, 0, 3.1 m |
| Reopen the target with attribution and no archived media | the same test: the layer file read back equal, the store's revision, receipts and proxy kept, and no file under the scratch directory holds the object's frame row |
| Image-space result without calibration; false events; bounds | `image_space_only_exposure_changes_and_bad_windows` (region kept, no proxy, adoption `ImageOnly`; auto-exposure gives no region; reversed, mixed-clock, wrong-size and 9-frame windows; no model; a NaN calibration; a stale document) |
| DCV.4 covariance | `the_pixel_covariance_becomes_a_ground_ellipse` |

## Not done, and places unsure to compile

- No learned model and no Fiote model dispatch; no live camera (094/095); a single straight-down
  view in the fixture, so the general rotation path is only exercised by the "camera looking up"
  check. No occlusion ray cast against scene geometry: unknown is "outside the view", not
  "hidden behind something". Coverage is the box of the corners' ground points, exact only for
  a straight-down camera.
- Proxies are point placements of one "Observed proxy" part; footprint, ellipse and capture time
  live in the attribution file, not in the document.
- Unsure: the `while next < changed.len()` flood fill borrowing `changed` mutably inside; the
  `Generation` wrapper used to encode `Option<u64>`; `Layer` deriving `PartialEq` through `Done`;
  `.map(<[u8]>::to_vec)` in the laboratory.

## Replay

```sh
cargo test -p lince-journal -- model::observation
cargo test -p lince-interface -- driver::observed_layer
lince-interface drive crates/interface/cases/workspace-097-model-once.case
```

Observed: not run.
