# Handoff: `lince-av`

Media on the new interface core (`05l` §2, §3, §11; `05-staged-plan.md` "Media on the core"):
moving pictures and sound for native content. One media thread per source decodes; frames
reach the Stage through an exchange and are shown in an image slot, the frame chosen by the
source's clock at each latch; sound goes out through one mixer whose callback sets that clock;
microphones and cameras are acquired once and shared. The tools on top (calls, the Video
Castle, embedded media, sound and cues, the recorder, speech, the hand camera, capture, media
in messages) are other workstreams'. Every choice is in `DECISIONS.md` (MD-1 onwards).

**Parked by the owner's decision of 28 November.** The work now is to finish the frontend's
performance refactor; media on the core is a new capability and waits. What has landed stays
(slices 1 and 2: sources, the exchange, the Stage's side, measured). Nothing below "Parked
steps" is started in the tree. With no stream attached the Stage pays branches only (H1 before
and after the hooks, measured three times: `DECISIONS.md`, "Measurements").

## State (28 November, round 1, ended early)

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
| The Stage's cost | `examples/measure_stage.rs`, `scripts/measure.sh stage`, `scripts/h1-before-after.sh` | slice 2 measured on the GPU under the lock and the hang watcher (`DECISIONS.md`, "Measurements"): one composed frame for each video frame and none between; 0.4 ms of the Stage's CPU a video frame whatever the picture's size (1–1.3 % of a core at 24–30 frames a second), the copy 0.1–1.9 ms of GPU; never two late frames in a row; paused, no CPU and no wake-up; hidden, one wake-up (the rest). H1 with no stream, before and after the hooks: compose 0.419 and 0.428 ms paced, 0.285 and 0.284 ms back to back, inside the runs' spread; the paced pair twice more with five runs a side: over all 13 runs a side, 32 late frames of 7,800 due before and 31 after, every one late on the GPU at its floor clock and none on the CPU |
| Decoding at the displayed size, NV12, audio out, audio in, cameras, Content's node | — | not started in the tree: parked (below, in order, with their designs) |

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

- Sound: nothing plays sound. `Options` has no mute and FFmpeg sources report `Info::sound`
  without playing it; the clock of a source with sound will be the audio output's (parked
  step 4), which replaces MD-12's rule for such sources.
- A new layout empties the slot until its first frame (the Stage drops the texture at once):
  it happens only when a source changes its frames' size, which nothing does yet; parked
  step 1 keeps the picture.
- A stale frame for one refresh when a hidden stream is shown again: the frames queued before
  it was hidden are the newest available until the decoder's next one arrives, so the latch
  shows the newest of them first. It goes forward only.
- An ended source whose stream is hidden keeps its decoder until the consumer puts it to rest.
- GIF frames with more than 16 Mpx (reaching far past the picture) are refused; unknown
  extension blocks are refused as the `gif` crate's default does.
- `Media::Url` is built and not tested: the tests use no network.

## Parked steps, in order, with their designs

Parked by the owner's decision of 28 November. Each is to be taken up in this order when media
resumes; main's rulings on each are quoted where they exist.

### 1. Decode at the displayed size (approved by main, 28 November; not in the tree)

Why: a 1080p file shown as a 640 × 360 card costs its decoder 41 % of a core and 173 MiB where
24 % and 81 MiB would do, the media thread 2.3 ms a frame where 0.2 ms would do, and the GPU a
1.9 ms copy where 0.3 ms would do (`DECISIONS.md`, "Measurements"). GIFs are not scaled.

**The exchange** (`crates/wire/src/media.rs`; one edit, tell shell first: every crate rebuilds).
- The `scale` word becomes the displayed box in device px (`width | height << 16`, 0: not
  known): `StreamSource::set_shown(shown, size: Option<[u32; 2]>)`, `StreamSource::shown_size()`,
  `StreamWriter::shown_size()`; the producer is woken when it changes. `SIZE_SETTLE_NS` =
  300 ms. `RING` 8 → 16 (during a change the memories of two layouts are on their way).
- The box is sent in steps, with hysteresis, by these four functions (drafted and checked by
  hand against the values below, never compiled):

```rust
/// The next of 64, 96, 128, 192, 256, 384, … (a power of two, or one and a half times one).
pub fn size_step(side: u32) -> u32 {
    let side = side.clamp(64, 0x8000);
    let power = side.next_power_of_two();
    if side <= power / 4 * 3 { power / 4 * 3 } else { power }
}
/// The box as sent: its longer side raised to its step, the other side by the same factor.
pub fn shown_box(drawn: [u32; 2]) -> [u32; 2] {
    let [w, h] = drawn.map(|v| v.clamp(1, 0x8000));
    let (long, step) = (u64::from(w.max(h)), u64::from(size_step(w.max(h))));
    let raise = |v: u32| ((u64::from(v) * step + long / 2) / long).clamp(1, 0x8000) as u32;
    [raise(w), raise(h)]
}
/// What to send, given what was sent last. Clearly larger on a side: its step. Smaller: only
/// when an eighth more would still be clearly smaller. "Clearly": by more than a thirty-second.
pub fn next_shown_size(sent: Option<[u32; 2]>, drawn: Option<[u32; 2]>) -> Option<[u32; 2]> {
    let want = shown_box(drawn?);
    let Some(sent) = sent else { return Some(want) };
    let more = |a: u32, b: u32| a > b.saturating_add(b / 32);
    let less = |a: u32, b: u32| a.saturating_add(a / 32) < b;
    if more(want[0], sent[0]) || more(want[1], sent[1]) {
        return Some(want);
    }
    let roomy = shown_box(drawn?.map(|v| v.saturating_add(v / 8)));
    let smaller = !more(roomy[0], sent[0]) && !more(roomy[1], sent[1]) && (less(roomy[0], sent[0]) || less(roomy[1], sent[1]));
    if smaller { Some(want) } else { Some(sent) }
}
/// The producer's side: the longer side its frames need (a texel a device px along both
/// sides), as a step, never more than its frames at their largest (`full`).
pub fn needed_side(full: [u32; 2], shown: [u32; 2]) -> u32 {
    let [fw, fh] = full.map(|v| u64::from(v.max(1)));
    let long = fw.max(fh);
    let need = (u64::from(shown[0]) * long).div_ceil(fw).max((u64::from(shown[1]) * long).div_ceil(fh));
    let need = (need - need / 32).min(0x8000) as u32;
    u64::from(size_step(need)).min(long) as u32
}
```

  `shown_box([640, 360])` = `[768, 432]`; sent `[768, 432]`: drawn `[700, 394]`, `[500, 281]` and
  `[640, 361]` send nothing, `[769, 433]` sends `[1024, 577]`, `[450, 253]` sends `[512, 288]`,
  `[640, 480]` sends `[768, 576]`; `needed_side([1920, 1080], [768, 432])` = 768,
  `([1920, 1080], [2048, 1152])` = 1920, `([1920, 1080], [512, 512])` = 1024.
- **A new layout no longer empties the queue.** `StreamSource` keeps the layout before the
  current one with its generation (`before`) until a frame of the current one is latched or the
  stream rests: `look_at_layout` keeps the queued frames of the layout it replaces and drops
  only older ones (two changes with no frame latched between); `poll` takes a frame of either
  generation; `Latched` gains `layout` (which layout the frame is of); damage owed is kept per
  generation (a rectangle of one layout means nothing in another), and the first frame latched
  of a layout is whole. `configure`'s doc: frames queued before it are shown at their times.

**The Stage** (`crates/stage/src/stage/media.rs`, Media's file; no new hook in render's files).
- Two textures a stream at most: `tex` (the current layout's) and `shown_tex` with
  `shown_layout` (what the slot's record names: the one a frame was latched into last). A new
  layout drops `tex` only if nothing was latched into it; the record changes at the latch of
  the first frame of the new layout, and the texture shown until then goes with
  `gfx.drop_texture` (deferred until the frames that drew it are done). A change of layout never
  shows an empty slot. `Copy` and the `busy` entries carry their texture and row length; a copy
  given up is merged into a newer one only when both are of the same texture.
- The displayed box, in `stream_shown`: for each chunk naming the slot in an item a flat view
  of the output draws Live with its box on the target, the chunk's item-local bounds ×
  `placements.resolved[row].scale` × `View::px_per_unit()`, rounded (it does not depend on
  where the item is); the largest over views and outputs. A view in 3D: not known (`None`),
  and the producer keeps its full size.
- When it is sent: with the first "shown" (a decoder that starts then starts at that size),
  and from `media_arm` once the box has stayed the same for `SIZE_SETTLE_NS`, with one wake
  armed for that moment on an output that shows the stream. `StreamProbe` gains `shown_tex`,
  `drawn` and `size`.
- The size is the chunk's box, not the picture's own rectangle (`chunks_naming` gives chunk
  bounds): a picture sharing a chunk with other content is decoded larger than needed, never
  smaller. Content's media node should give the picture a chunk of its own.

**The producer** (`crates/av/src/source.rs`, `ffmpeg.rs`, `exchange/double.rs`).
- `Engine` gains `resize(shown, live) -> Resize::{Nothing, Jump}`, `aside(now) ->
  Aside::{Nothing, Wait, Soon}` and `fds() -> [Option<BorrowedFd>; 2]` (in `fd`'s place);
  `Step` gains `Layout` ("the frames are of another layout from the next one on"). The loop
  tells the engine when `(writer.shown_size(), live)` changes, `live` being "shown, playing,
  not ended, no seek pending"; `Jump` is `writer.seek()` and positioning again where the source
  stands; the layout is configured after each `Engine::seek` (not at open, so the first
  decoder starts at the displayed size and no full-size texture is made first); `pending()`
  also compares the size word; the sleep polls the second descriptor while `aside` waits.
- `FfmpegEngine`: `full` (the largest frames: the picture fitted into `Options::max_size`),
  `want` = `fit(full, [side, side])` with `side = needed_side(full, shown)`. Not live (paused,
  ended, hidden, not started): `Jump`, so the picture a paused source stands on is decoded
  again at the new size while the texture shown stays. Live: a second `ffmpeg` (`Next
  { process, layout, index, frame, filled, since }`) starts at the new size 0.3 s of frames
  ahead (two at least) and its first frame is read into its own buffer beside the frames
  (`aside`); the running decoder goes on. Between two frames (`change_over`): when that frame's
  index is the one the running decoder gives next, the new one takes over (`Step::Layout`, then
  the buffered frame is handed out first); when the pictures are past it, it drops that frame
  and reads on until it has caught up.
- `Screen` (the double): `show(shown, drawn)` sends `next_shown_size` at once; its picture is of
  the layout of the frame latched last.

**Main's three additions** (28 November):
- "While two decoders run side by side, the old one's frames keep being shown on time. Test
  that no frame is late or repeated across a changeover." Plan: a video whose frames name
  themselves (`tests/video_player.rs`), stepped one frame at a time on the virtual clock with a
  few real milliseconds between steps; every step latches exactly the next frame, `stats.late`
  stays 0, the layout changes once.
- "A changeover is abandoned cleanly if the size changes again before it completes: at most one
  extra decoder, ever." Plan: `resize` ends the waiting decoder before it starts another, and
  ends it when the size asked for is the one in use, when the source stops being live, at a
  seek and at a release; a decoder that fails to start, crashes or answers nothing for
  `stuck_after` is dropped and the frames stay as they are. Test with the `/proc` scan the video
  tests have.
- "For 3D, 'not known' is fine now." The follow-up is the projected size at the camera's rest,
  as pictures have (render's DR-88).

**Tests to write with it:** in `lince-wire`, the frames queued before a change shown at their
times with their layout, frames passed over across a change leaving no damage behind, frames
two changes back dropped, the four functions' values; in `media_null`, "a new layout shows the
picture before it until its first frame" and "the displayed size is told with shown and again
once it rests" (zoom in steps of 50 ms: nothing sent; one value 300 ms after the last step;
a zoom of 3 % back sends nothing); in `media_gpu`, a read-back between the new layout and its
first frame showing the old picture. Then measure a 1080p file in a 640 × 360 item.

### 2. NV12 with a colour matrix in the Stage's shader (approved in principle by main)

Main, 27 November: "approved in principle, after slice 2. It's a shader change in render's
files, so send me the exact lines first, with the colour handling stated (BT.601 or BT.709,
limited or full range, taken from the stream's own tags, never assumed). Run it on lavapipe
with validation before the GPU."

Design: `ffmpeg … -pix_fmt nv12` writes 12 bits a pixel where RGBx is 32, so the pipe, the
media thread's copy and the Stage's upload shrink 2.7 times, and FFmpeg's conversion to RGB
(about half of its cost at 1080p) goes. `PixelFormat::Nv12` in the exchange with the matrix and
the range in the layout word (from `ffprobe`'s `color_space` and `color_range`; a stream that
says nothing is converted by FFmpeg to RGB as today rather than guessed); the frame is one
memory, luma then interleaved chroma; the Stage makes an R8 and an RG8 texture (or one texture
of two planes) and the `Image` path samples both and applies the matrix when the surface
record's flag says so. Checked arithmetic for the plane sizes (odd sides round up).

### 3. One wake-up less a video frame (render's file)

Measured: five Stage wake-ups a video frame. The wake one refresh before a frame's vblank and
the latch that follows are one need; a frame clock that took damage for a named vblank would
make them one. Written up for render in `crates/stage/HANDOFF.md`, render's next steps, item 3.

### 4. Audio out (slice 3)

One mixer for the process, fed by voices; each voice is a ring of interleaved f32 at the
device's rate filled by its source's media thread (the sound of a file is a second `ffmpeg`,
`-vn -f f32le`, so pictures can stop while sound goes on). The output's callback mixes what is
due and stores each playing voice's `MediaClock` with every buffer (the time on the source's
timeline of the first sample, against the monotonic time that sample sounds): the clock of a
source with sound is then the audio's, and the latch needs no change (this replaces MD-12's
rule for such sources). Pause stops the voice and the clock; a seek flushes the ring with the
frames; mute is a gain of 0 with the clock running. Cues are short buffers played by the
mixer with no media thread. Devices: a null device (a thread that takes buffers at the
device's pace, on the virtual clock in tests) is the only one tests and measurements use;
`cpal` (pinned to the lock's 0.18.2) behind a `device` feature that is off by default and
never opened by a test. Measure the callback's time and a picture's offset from its sound.

Main's rule (the brief): "Never play sound through the real audio output."

### 5. Audio in (slice 4)

One acquisition of a microphone shared by its consumers (the recorder, speech, a call), each
with its own ring; a take of at most 120 s written as WAV; tests feed a generated tone
through the same path. Never the real microphone in tests.

### 6. The camera (slice 5)

One acquisition shared by a preview (a `StreamWriter`, shown as any stream) and a recogniser's
copies (the hand camera) at the size it asks for; tests feed generated frames. Never the real
camera in tests.

### 7. Content's node, then calls and capture (slice 6)

`w.media(..)` in Content with its owner: it allocates the image slot, draws the `Image` prim in
a chunk of its own (so the displayed size is the picture's), sends `ShellRequest::Stream` and
`DropImage` with the node's life. Then calls' tiles (frames from the network through a
`StreamWriter`) and capture.

### Smaller follow-ups

- A GIF copies its whole canvas into each frame memory (0.8 ms a frame at 1080p for a 64 × 64
  change): copy only what changed since that memory was last filled.
- What shows a slot ignores occlusion and an item's own clip (MD-16), and is found by a walk
  over the chunks naming pictures at each composed frame (cache it if a scene holds many).
- `Media::Url` is untested (no network in tests).
- The GPU's video decoder (VA-API) is left off: the owner's decision (main, 27 November).

Main's rules for FFmpeg processes stay: started without forking this process (no `pre_exec`),
never from the Stage thread, their environment through a hook the Program sets; a stuck,
crashed or missing `ffmpeg` ends the stream in an error state a tool can show; every size is
checked against the product's limits before any allocation or copy.
