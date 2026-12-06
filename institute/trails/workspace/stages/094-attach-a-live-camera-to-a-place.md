# Stage 094 — handoff note (agent, 2026-12-05)

Notes beside `094-attach-a-live-camera-to-a-place.lingua`, which agents do not edit. Branch
`stage-094`, cut from `main` (020 and 016 merged). **Nothing here was compiled or run by the
agent** (the swarm's rule): the code, the tests and the case wait for CI. The stage is not passed.
No test opens a network, a camera or a GPU.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Descriptors (CFE.T01, CV.R01 to CV.R03, DCV.8) | `crates/av/src/feed.rs` | `Descriptor`, versioned (`VERSION` 1) with an explicit byte form (`encode`/`decode`, validated, trailing bytes refused): stable `SourceId`, namespaced provider, camera, view, revision; `Binding` (place, optional component, frame); pose relative to that frame; `Motion`; `Image` (advertised and delivered size, encoding, still or video, rate); `Intrinsics` (focal, centre, calibration resolution, k1 k2); `Shutter`; `Clock` (domain, uncertainty). Every metadata value is a `Known<T>`: absent, unknown, estimated, calibrated. `CONVENTION` names the units and axes. `Transport` (endpoint and the *name* of a credential) is kept beside the descriptor, never in it; its `Debug` hides the credential; `rotate_transport` keeps the camera |
| Feeds, leases, release (CFE.T03/T04, CV.R04, CV.R08) | `crates/av/src/feed.rs` | `Feeds::attach` starts nothing; `grant(viewer, Metadata | Pixels)` opens the one acquisition with the first pixel viewer; `revoke` drops that viewer's lease and, with the last pixel viewer, closes the provider and drops the preview. `pump(now)` reads each open provider, counts duplicates, late (out-of-order) frames, oversize and malformed input, keeps only the newest admissible frame of the turn, decodes it into the shared pool and makes it the transient `Preview` (`FrameMeta` + `Lease`); a delivered size or encoding change bumps the generation and the descriptor revision; a quiet source is `Stalled` after `STALL_NS` (2 s), its stale preview kept with its age. `set_pose`/`set_intrinsics` bump revision and generation. `frustum(source, parent, far)` composes the parent frame's pose with the camera's |
| Providers (CFE.T02, CV.R01) | `crates/av/src/feed/ingress.rs` | One `Provider` trait (`offer`, `open`, `poll`, `close`) and `Offer` (encodings, still/video, limits, operations). `EspWire`: **the ESP demo's actual protocol**, recovered from `crates/ailuros/firmware/iroh/src/client.rs` and `crates/ailuros/protocol`: kind byte + big-endian length, 4,096-byte control/metadata and 512 KiB data limits, a JSON metadata frame `{epoch, sequence, captured_at, content_type}` (unknown fields refused, as the engine's `deny_unknown_fields`) then the data frame. It reads any `std::io::Read` (the device's stream in the program; `Loopback`, an in-memory connection, in tests and the Laboratory). `SyntheticRoom`: an in-process plugin producer (`plugin:lince.synthetic-room`) with a control to change its size or stall; `room_frame` is the fixture's oracle (light sequence off/on/dim/on, a moving square) |
| Decode (DCV.1) | `crates/av/src/feed/decode.rs` | `Decoder` trait with `DecodePath` (`Hardware { modelled }`, `Cpu`, `Pipe`); `Pool` of a fixed number of NV12 surfaces (rows aligned to 64, `MOD_LINEAR`), handed out by `Lease` (`same` = one surface, nothing copied); a surface is reused only when no lease holds it, and a full pool drops the frame. `Feeds` prefers a hardware decoder and **refuses a decoder behind a pipe** (`FeedError::NoDecoder`) |
| Camera model (DCV.4, DCV.5) | `crates/av/src/feed/model.rs` | Intrinsics scaled to the delivered size; ray with distortion undone, projection; `frustum`; `row_time_ns` (rolling shutter: start + row × line time + half the exposure); `normalised_luma` (gain/bias invariant: the auto-exposure response); `ground_ellipse` (pixel σ through the ray-to-plane Jacobian by central differences, plus the pose's horizontal covariance); `coverage` (ray cast against scene boxes: observed, occluded, outside the view, unknown). The pose is `Known<PoseEstimate>` with the estimator's residual and 6 × 6 covariance |
| Fixture (CV.F01's part) | `crates/av/src/feed/fixture.rs` | The doorway camera (ESP wire, 1080p, calibrated intrinsics and shutter, estimated pose 2.5 m up looking down 30° along +X) and the table camera (plugin, VGA, pose absent, intrinsics unknown); `feeds()` builds both on a 4-surface pool |
| Laboratory | `crates/interface/src/driver/camera_feeds.rs`, `panel.rs` ("Camera feeds"), `driver.rs` | The room is a placement of a model document on **the one store** (scratch directory), the doorway camera a placement posed in the room's frame; the room is moved by an accepted `DocOp::Move` and the frustum read again from the store's pose; then format change, stall, observer, revocation; the store is reopened and every file audited |
| Driver case | `crates/interface/cases/workspace-094-camera-feeds.case`, in `BUNDLED`, tag `workspace` | The bench end to end |

`lince-av` gains `serde_json` (workspace version; `Cargo.lock` edited by hand: one name in
`lince-av`'s list).

## Completion checks

| Check | Covered by |
| --- | --- |
| Move the parent frame: updated frustum | `feed::tests::moving_the_parent_frame_moves_the_frustum_and_not_the_descriptor` (apex (0,0,2.5) → (1,0,2.5), forward turned 90° with the parent, saved bytes unchanged, the uncalibrated camera has no frustum); the bench moves the room through the one store and checks the frustum against the store's composed pose |
| Change stream format: metadata | `a_format_change_takes_a_new_generation_and_the_delivered_size` (VGA → 1280 × 720: delivered size, revision + 1, generation + 1 in the descriptor and the frame's metadata; a pose edit is a generation too) |
| Stall one source | `a_stalled_source_is_stale_while_the_other_stays_live` (stalled since its last frame, preview kept with age 3 s, the other live; the producer's backlog bounded to a batch; recovery on the next frame) |
| Revoke a viewer: lease release | `revoking_viewers_releases_their_leases_and_the_last_releases_the_camera` (surfaces held 1 → 2 → 2 → 0, acquisition closed with the last pixel viewer, the metadata viewer keeps the descriptor) and `registering_a_camera_starts_nothing_and_metadata_access_has_no_pixels` |
| Absence of saved raw frames | `the_saved_descriptor_holds_no_transport_and_no_frame` (round trip, < 1 KiB, no endpoint, credential name or codec bytes; rotating the endpoint leaves the bytes identical; four states survive); the bench audits every file of the scratch store and descriptors for codec bytes, a decoded row, the endpoint and the credential name |
| A 1080p feed decoded on the GPU's video path into shared buffers; no raw frame crosses a pipe | `a_1080p_feed_is_decoded_into_one_shared_surface_and_never_through_a_pipe` (three viewers on one 1920 × 1080 NV12 surface, pitch 1920, pixels equal to the oracle, path `Hardware { modelled: true }`, 29 encoded bytes over the wire; a pipe-only decoder set is refused). **Modelled**, see below |
| Malformed/oversized input, duplicates (CFE.T04) | `duplicates_late_frames_and_hostile_input_are_counted_and_bounded`, `invalid_descriptors_and_damaged_bytes_are_refused`; the camera model in `the_camera_model_carries_time_exposure_and_uncertainty` |

## Replay

```sh
cargo test -p lince-av feed
cargo test -p lince-interface camera_feeds
lince-interface drive crates/interface/cases/workspace-094-camera-feeds.case
```

In the program: Laboratory → **Camera feeds**. Observed: not run.

## What is real and what is modelled

- **Real:** the ESP wire's framing and metadata exactly as the firmware sends them; the
  descriptor, its byte form and the four states; leases, the bounded pool, release; the one
  store's placement and move; the camera model's arithmetic.
- **Modelled:** the GPU decode. There is no VA-API binding in the workspace (no `libva`/`cros-libva`
  in `Cargo.lock`), so `SurfaceDouble` is a CPU double behind the `Decoder` trait that writes NV12
  surfaces laid out as a VA surface exported as a dmabuf (64-byte pitch, linear modifier) and says
  `modelled: true`. It decodes the synthetic codec only; JPEG (what the ESP camera sends) and
  H.264 are the real decoder's and are refused by the double as unsupported. "No raw frame
  crosses a pipe" is proved for the double: the feeds refuse `DecodePath::Pipe` (the existing
  FFmpeg route) and only encoded bytes cross the connection.
- **Modelled:** the network. `EspWire` reads any `Read`; the program's iroh stream to the device
  is not wired here, and the tests and the Laboratory use `Loopback`.
- **Modelled:** the pose estimator of contract 09 (DCV.5): the pose arrives as a
  `Known::Estimated(PoseEstimate)` with residual and covariance; no estimator runs.

## Limits

- **Not compiled, not run.** Places least sure to compile: the disjoint borrows of
  `self.sources`/`self.decoders`/`self.pool` inside `Feeds::pump`; `vec![Box::new(..)]` coercing to
  `Vec<Box<dyn Decoder>>` in the fixture and test; the `grant` closure's inferred parameter types
  and the `room_pose` closure over `&ModelStore` in the bench.
- The descriptor's metadata beyond the pose and the parent is saved as its own versioned bytes
  beside the store (`cameras/<id>.descriptor` in the bench), not as one-store ops: carrying it in
  the model codec needs new ops (the registry reserves tags 70–74), which this stage did not add.
  The camera's pose and binding are the one store's placement and go through its undo/revision.
- Native inspector controls to add a source and edit its pose and calibration numerically
  (CFE.T03's ordinary inspector) are not built; the Laboratory shows the workflow as lines.
- Cadence, acquisition age and decode cost are counted (`Stats`), not measured on hardware.
- The card's completion boxes and handoff line are the owner's to fill in the `.lingua`.
