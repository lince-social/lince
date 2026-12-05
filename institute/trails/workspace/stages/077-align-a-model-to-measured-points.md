# Stage 077 — Align a model to measured points

**Belongs to Codex.** This stage is built by the Codex agent, not by the Claude swarm. Every provider handoff on its card is either merged into main or not needed, so it can be built in parallel with everything else, on its own `stage-077` branch cut from origin/main.

### Codex handoff

The world crate exposes a weighted rigid and similarity registration service in `registration.rs`. It reports fitted, independent and leave-one-out distances, degenerate axes, and a linearized covariance for predictions away from the control centroid. The `register-points` command accepts rows `fit|check x y z X Y Z sigma` on stdin, with target coordinates and uncertainties in metres. Pass a numeric metres-per-unit scale for a rigid fit or `estimate` for a similarity fit.

The CI replay is `cargo test --locked -p lince-world measured_axes_scale_and_independent_check`. The fixture rotates a model through 90 degrees and doubles its scale. No compiler or test ran locally. Native point picking and a saved model-to-frame association still require the imported-layer editor.

The native **Measured registration** Castle accepts named local and physical frames, numeric point picks, independent check coordinates and a known or estimated scale. Accepted control pairs, frame names and fit evidence reopen through the placement's ordinary scene settings. Invalid edits retain the last accepted registration. Interactive selection directly on the imported model still awaits a point-picking surface.

**Surface picking follow-up.** The **Pick model control points** Castle opens the ordinary glTF/GLB model asynchronously and draws its existing top-down material preview. Press any visible surface; a full-detail collider ray chooses the nearest local XYZ. Pair it with a measured target and uncertainty as a fit control or withheld check. Register and reopen the stored model path, frames, pairs and report. The top-down view cannot pick occluded/vertical faces; their coordinates can be supplied numerically. Initial implementation limits above concerning direct surface picking are superseded for visible top-down faces.
