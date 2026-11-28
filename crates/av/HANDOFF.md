# Handoff: `lince-av`

Media on the new interface core (`05l` §2, §3, §11; `05-staged-plan.md` "Media on the core"):
moving pictures and sound for native content. One media thread per source decodes; frames
reach the Stage through an exchange and are shown in an image slot, the frame chosen by the
source's clock at each latch; sound goes out through one mixer whose callback sets that clock;
microphones and cameras are acquired once and shared. The tools on top (calls, the Video
Castle, embedded media, sound and cues, the recorder, speech, the hand camera, capture, media
in messages) are other workstreams'. Every choice is in `DECISIONS.md` (MD-1 onwards).

## State (28 November, round 1)

| Part | Module | State |
| --- | --- | --- |
| The media clock | `crates/wire/src/media.rs` (`MediaClock`), used here as `exchange` | built, tested: one atomic word, playing or paused (MD-3) |
| The frame exchange | `crates/wire/src/media.rs` (`stream`, `StreamWriter`, `StreamSource`) | built, tested in the wire crate (14 tests, one with two threads): layouts, memory by ownership, the latch by the clock, damage carried over passed frames, seeks, rest, wakes each way, memory let go when the consumer goes (MD-2, MD-4–MD-7) |
| A consumer for tests | `src/exchange/double.rs` (`Screen`) | built: plays the Stage's side with plain memory |
| GIF | `src/gif.rs` (`Gif`, `GifEngine`) | built, tested (7 unit tests against the `image` crate's decoder, 11 through the media thread): the timeline without decoding, one canvas, damage per frame, the product's limits (MD-8) |
| Standard video | `src/ffmpeg.rs` (`FfmpegEngine`), `src/process.rs` | built, tested with the dev shell's `ffmpeg` (7 tests on files whose frames name themselves) and with fault scripts (`tests/faults.rs`, 8): exact seeks, hidden and at rest, stuck, crashing, missing, wrapped, the environment hook (MD-9, MD-10). Pictures only: sound is slice 3 |
| The media thread | `src/source.rs`, `src/player.rs` (`Player`, `Media`, `Options`, `Event`, `State`) | built, tested on a virtual clock: play, pause, seek, the end, hidden, at rest, failures, closing (MD-11–MD-14) |
| Measurements | `examples/measure.rs`, `scripts/measure.sh` | slice 1 measured under the lock, quiet (`DECISIONS.md`, "Measurements"): a 640 × 360 video at 24 costs the media thread 0.21 ms a frame and the decoder 1.8 ms; 1080p at 30, 2.3 ms and 13.3 ms (41 % of a core, 173 MiB resident); a small-change GIF 0.1 ms a frame; hidden, nothing runs |
| The Stage's side | `crates/stage/src/stage/media.rs` (this workstream's), hooks in render's `stage/{windows,compose,images}.rs` and the shared `stage/{mod,proto}.rs`, `ShellRequest::Stream` | built (slice 2), tested: `crates/stage/tests/media_null.rs` (7: the latch by the clock with one composed frame per frame, one wake for a frame not yet due, hidden and at rest, no wake-ups at rest, a new layout, `DropImage`, a lost device and the Stage stopping), `crates/stage/tests/media_gpu.rs` (lavapipe with validation and GPU-assisted validation, then the GPU under the hang watcher: exact texels, a damaged rectangle copied alone, alpha, rest, drop), `tests/stage_null.rs` here (a real GIF through the real Stage on one virtual clock). MD-15–MD-19; `crates/stage/HANDOFF.md`, "Media streams" |
| The Stage's cost | `examples/measure_stage.rs`, `scripts/measure.sh stage`, `scripts/h1-before-after.sh` | slice 2 measured on the GPU under the lock and the hang watcher (`DECISIONS.md`, "Measurements"): one composed frame for each video frame and none between; 0.4 ms of the Stage's CPU a video frame whatever the picture's size (1–1.3 % of a core at 24–30 frames a second), the copy 0.1–1.9 ms of GPU; never two late frames in a row; paused, no CPU and no wake-up; hidden, one wake-up (the rest). H1 with no stream, before and after the hooks: compose 0.419 and 0.428 ms paced, 0.285 and 0.284 ms back to back, inside the runs' spread; the paced pair again with five runs each from a cool package: late frames 1, 2, 2, 2, 3 before and 3, 1, 1, 1, 2 after, every one late on the GPU at a low clock (closed) |
| Audio out, audio in, cameras | — | slices 3–5 |

## API

- `Player::open(Media::{Gif(path), File(path), Url(address)}, Options { position, paused,
  max_size, stuck_after }, events) -> (Player, StreamSource)`: returns at once; the source
  opens on its own media thread and answers `Event::Ready(Info)` or `Event::Failed(Error)`.
  `StreamSource` goes to the Stage for the image slot that shows the stream.
- `Player::{play, pause, seek, position, duration, state, clock}`; dropping the handle closes
  the source without waiting, `join` waits for its thread.
- `Event::{Ready(Info), State(State), Failed(Error)}` through the callback, on changes only;
  `Error`'s `Display` is the text a tool shows (the product's words where it has them).
- `process::set_command_hook` (the Program's environment for child programs, once) and
  `process::set_tool("ffmpeg" | "ffprobe", path)`.
- `exchange::*`: the contract with the Stage (`lince_wire::media`, re-exported), and
  `exchange::double::Screen`.
- For a tool: the component allocates an image slot, draws an `Image` prim that names it, and
  sends `ShellRequest::Stream { slot, source }` with the `StreamSource` `Player::open` gave;
  `DropImage { slot }` ends the stream. Content has no node for this yet (slice 6): tests play
  Content with a hand-written chunk.

## Build and test

- Only through the guard: `crates/av/scripts/cargo.sh test -p lince-av` (the dev shell,
  `target/next-media`, two jobs). The tests need the dev shell's `ffmpeg` and `/bin/sh`.
- A commit's own tree: `SNAP=<snapshot dir> crates/av/scripts/cargo.sh check -p lince-av
  --tests --examples` (into `target/next-media-snap`, check only).
- The Stage's side: `crates/av/scripts/cargo.sh test -p lince-stage --test media_null`; the GPU
  test is built with `test -p lince-stage --test media_gpu --no-run` and run first on lavapipe
  (`tools/run-guarded.sh media bash crates/stage/scripts/lavapipe.sh test <binary>`), then on
  the GPU (`tools/run-guarded.sh media tools/hang-watch.sh <binary>` with
  `LINCE_STAGE_CACHE_DIR=/home/user/.claude/jobs/c9fcd6a7/tmp/stage-cache`). A change to
  `crates/wire` or to a shared enum is checked with `ENGINE=1 crates/av/scripts/cargo.sh check
  -p lince-next` (it runs in the shared `target/next-backend` and takes its turn there).
- Measure: `crates/av/scripts/cargo.sh build -p lince-av --profile fast --example measure`
  (or `measure_stage`), record the tree beside the binary (`git rev-parse HEAD; git status
  --porcelain; git diff | sha256sum` into `target/next-media/fast/examples/<name>.tree`), then
  `crates/av/scripts/measure.sh` (the sources alone) or `crates/av/scripts/measure.sh stage`
  (the real Stage on the GPU's headless host, every run under the hang watcher; run the
  example once on lavapipe first, `lavapipe.sh test <binary> <a directory>`, after any change
  to a GPU path). Either takes the lock, waits for quiet, runs three times with the ambient
  conditions and releases. Results in `target/next-media/measure/<time>-<what>/`.
- H1 before and after a change to the Stage's frame path: two `stage-proof` binaries built
  from clean snapshots into `target/next-media/bins/stage-proof-{before,after}` (with main's
  word: a snapshot build is otherwise check only), then `crates/av/scripts/h1-before-after.sh`
  (`paced` for five paced runs each with every frame's record, then `scripts/h1-late.py <out
  dir>` for where each late frame was late).
- Clippy is part of the check (the workspace denies its warnings): `crates/av/scripts/cargo.sh
  clippy -p lince-av -p lince-wire --all-targets` and `clippy -p lince-stage --lib --test
  media_null --test media_gpu` after every change, before a commit.
- Tests never play through the real output and never open a real camera or microphone: tones
  and frames are generated, media files are made locally, and there is no network.

## Known gaps and open questions

- Sound: `Options` has no mute yet and FFmpeg sources report `Info::sound` without playing
  it; the clock of a source with sound will be the audio output's (slice 3), which replaces
  MD-12's rule for such sources.
- A stale frame for one refresh when a hidden stream is shown again: the frames queued before
  it was hidden are the newest available until the decoder's next one arrives, so the latch
  shows the newest of them first. It goes forward only.
- An ended source whose stream is hidden keeps its decoder until the consumer puts it to rest.
- GIF frames with more than 16 Mpx (reaching far past the picture) are refused; unknown
  extension blocks are refused as the `gif` crate's default does.
- `Media::Url` is built and not tested: the tests use no network.

## The approved plan (main, 27 November)

1. `lince-av` alone: clock and exchange (done), GIF and FFmpeg sources, a consumer that latches
   by the clock; decoding stops when nothing shows the stream. Measured: media-thread and
   `ffmpeg` CPU per frame, memory, frames passed over.
2. The Stage's side: `crates/wire/src/media.rs` (this crate's `exchange`, moved),
   `ShellRequest::Stream`, `crates/stage/src/stage/media.rs` and the hooks main approved in
   `stage/mod.rs`, `windows.rs`, `compose.rs`, `images.rs`. Conditions: with no stream a frame
   pays branches only (H1's compose time and frames on time before and after, under the lock);
   null-host tests for the latch by the clock, the producer stopping when not shown, exactly
   one wake for a frame not yet due, no wake-ups at rest, `stop_surfaces` and a lost device
   ending the streams and giving the memory back; lavapipe with validation and GPU-assisted
   validation first, then the GPU under the hang watcher; notes in the render and shell
   sections of `crates/stage/HANDOFF.md`.
3. Audio out: mixer, a null device, the clock; a file's sound in step with its picture; cues.
4. Audio in: one acquisition, several consumers, a take of at most 120 s as WAV.
5. Camera: one acquisition, a preview stream and a recogniser's copies.
6. Content's node (`w.media(..)`), with its owner; then calls' tiles and capture.

Main's rules for FFmpeg processes: started without forking this process (no `pre_exec`), never
from the Stage thread, their environment through a hook the Program sets; a stuck, crashed or
missing `ffmpeg` ends the stream in an error state a tool can show; every size is checked
against the product's limits before any allocation or copy. For later: the `shown` word
carries the displayed size, bucketed and sent at rest, so producers scale to it.
