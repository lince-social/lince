# Handoff: `lince-av`

Media on the new interface core (`05l` §2, §3, §11; `05-staged-plan.md` "Media on the core"):
moving pictures and sound for native content. One media thread per source decodes; frames
reach the Stage through an exchange and are shown in an image slot, the frame chosen by the
source's clock at each latch; sound goes out through one mixer whose callback sets that clock;
microphones and cameras are acquired once and shared. The tools on top (calls, the Video
Castle, embedded media, sound and cues, the recorder, speech, the hand camera, capture, media
in messages) are other workstreams'. Every choice is in `DECISIONS.md` (MD-1 onwards).

## State (27 November, round 1)

| Part | Module | State |
| --- | --- | --- |
| The media clock | `src/exchange.rs` (`MediaClock`) | built, tested: one atomic word, playing or paused (MD-3) |
| The frame exchange | `src/exchange.rs` (`stream`, `StreamWriter`, `StreamSource`) | built, tested (12 tests, one with two threads): layouts, memory by ownership, the latch by the clock, damage carried over passed frames, seeks, wakes each way (MD-2, MD-4–MD-6) |
| A consumer for tests | `src/exchange/double.rs` (`Screen`) | built: plays the Stage's side with plain memory |
| GIF and FFmpeg sources | — | next |
| The Stage's side | `crates/stage/src/stage/media.rs`, `crates/wire/src/media.rs` | approved by main (27 November), not started: slice 2 |
| Audio out, audio in, cameras | — | slices 3–5 |

## Build and test

- Only through the guard: `crates/av/scripts/cargo.sh test -p lince-av` (the dev shell,
  `target/next-media`, two jobs). A commit's own tree: `SNAP=<snapshot dir>
  crates/av/scripts/cargo.sh check -p lince-av --tests` (into `target/next-media-snap`, check
  only).
- Tests never play through the real output and never open a real camera or microphone: tones
  and frames are generated, media files are made locally, and there is no network.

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
