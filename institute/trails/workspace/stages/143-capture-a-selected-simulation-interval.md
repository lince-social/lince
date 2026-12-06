# Stage 143 — handoff note (agent, 2026-12-05)

Notes beside `143-capture-a-selected-simulation-interval.lingua`, which agents do not edit. The
stage is **not passed**: the code was written without compiling or running it (the swarm's
rule), so every test below is unverified until CI or the owner runs it.

Branch `stage-143`, cut from `stage-142` (which carries 039 and 038). No codec entries.

## What was built

- **`StateBytes`** (`crates/wire/src/stepping.rs`): a `Stepping` domain whose state can be
  written as bytes and read back with the same state hash. Stage 142's `Articulation`
  implements it (`crates/dynamics/src/articulation.rs`, format `LART1`, every field of its
  live state, reads checked).
- **`crates/kernel/src/capture.rs`** (20.T01, 20.T02, D20.1, D20.3–D20.5):
  - `Plan`: selection, source, snapshot stride (steps), observed outputs and their stride,
    body count, byte and time budgets. Only outputs can be observed; nothing is recorded
    outside a started capture.
  - `Capture::start / input / advance / stop`: the caller routes the domain's inputs through
    the capture, which logs each at the domain's time, steps the domain one tick at a time,
    caches the observed outputs, snapshots every stride (state bytes, hash, commands so far)
    and stops logging at a budget (`Status::Truncated`, with the end and its hash). `bytes()`
    is the actual counter and `estimate(duration)` the visible estimate.
  - Storage: records gathered into chunks (written at every snapshot and past 16 KiB) named by
    their BLAKE3 hash under `chunks/`; a text manifest (format, domain, selection, source,
    clock, strides, budgets, start, status, end, final hash, chunk list = pins) rewritten
    atomically after every chunk. An interrupted capture therefore reopens as a partial
    recording whose coverage ends at its last snapshot.
  - `Recording::open` checks every chunk against its hash and reads up to the first missing or
    damaged one; `coverage`, `bytes`, `lines` (status, interval, size, commands, snapshots,
    stride and seek bound, budget, missing chunks, the cache's bytes per body-second marked
    "scrubbing only, never replayed", and per observed port its sample count and time bounds).
  - `Recording::replay` restores the first snapshot in an inert copy, applies the recorded
    commands at their times and advances to the end, checking the recorded final hash (or, for
    a partial recording, the last snapshot's). `verify` checks every snapshot on the way.
  - `lince-kernel` now depends on `blake3 =1.8.7` (Cargo.lock edited by hand).
- **Laboratory → Capture** (`crates/interface/src/driver/panel/capture.rs`, beside "Physical
  rig"): "Record 1 s" (the mechanism swinging, motors from 0.4 s), "Interrupt at 0.6 s",
  "Reopen", "Replay"; status first, then the recording's lines. Scratch folders under the
  system temporary directory, one per capture, the previous one removed.
- **Driver case** `crates/interface/cases/workspace-143-capture.case`, tag `workspace`,
  registered in `BUNDLED`.

## Which test covers which check

`cargo test -p lince-kernel capture`, `cargo test -p lince-dynamics articulation` and
`cargo test -p lince-interface driver::panel::capture`.

| Check | Test |
| --- | --- |
| Start and stop a short capture; replay from the first snapshot to the recorded final hash | `capture::tests::a_short_capture_replays_to_its_final_hash` (481 commands, 5 snapshots, every snapshot verified, 60 cache samples per port, lines) |
| Interrupt and reopen the partial artifact; which observations exist, size and time bounds | `capture::tests::an_interrupted_capture_reopens_as_a_partial_recording` (coverage to the last snapshot, replay to its hash; a damaged chunk ends what is read) |
| Budgets | `capture::tests::a_budget_stops_the_capture_and_the_rest_still_replays` (time and byte budgets) |
| Only what the plan names | `capture::tests::a_plan_records_only_what_it_names` |
| Snapshot bytes | `articulation::tests::state_bytes_restore_the_same_state` |
| Showcase | `driver::panel::capture::tests::a_capture_is_recorded_reopened_and_replayed`, case `workspace_143_capture` |

## Not done, unverified, limits

- **Nothing compiled or run.** Least sure: the byte-budget test's margin (about 6.6 kB of
  records against a 5 kB budget, estimated by hand), the manifest parsing helper's lifetimes,
  and the hand-edited Cargo.lock entry.
- The recording is a folder of content-addressed chunks and a manifest, not yet a document of
  the one store (D20.3 is met in shape: content addresses and pins; the store adapter is not
  written). Retention policy beyond the pin list (expiry, demand) is not implemented.
- Sources that do not replay (D20.4, workers and cameras) are not captured: only `StateBytes`
  domains are. Gaps appear only as missing chunks.
- Records still gathered when a capture is interrupted are lost; that is stated on the page.
- Only one domain per capture; the capture drives the domain itself rather than through the
  kernel's `Master`.
- The card's handoff line and boxes are the owner's to fill in the `.lingua`.
