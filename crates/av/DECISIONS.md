# Decisions taken while building `lince-av`

Media on the new interface core: moving pictures and sound for native content. What media does
for the user comes from the product (`01` §7.5, the old modules read for behaviour only); how
it is built follows the design (`05l` §2, §3, §11; `02d` §8.2 "Media and embedded content";
`04c` C7 point 3; `02f` §13–14; `05n` §1–2). Every place where the code fills a gap the design
leaves, departs from it or chooses between readings is listed here. **gap**: the design does
not cover it; **deviation**: done differently; **interim**: stands in until another
workstream's part lands; **reading**: a choice between possible readings.

## The crate

- **MD-1 — The crate is `crates/av`, package `lince-av`** (gap: `05x` names no media crate).
  `lince-media` is the backend's (desktop capture and peer media, `crates/media`), which stays
  the source side of calls. This crate holds the producers of frames and sound for native
  content and depends on `lince-wire` only among the workspace's crates: no engine, no GPU
  binding, no async runtime. `lince-stage` appears only as a test dependency.

## The exchange

- **MD-2 — The exchange is `lince_wire::media`** (the contract crate holds what crosses
  threads; main's ruling of 27 November: the file is this workstream's). It was written and
  tested here first, as `src/exchange.rs`, because editing the contract crate rebuilds every
  workstream, and moved to `crates/wire/src/media.rs` with slice 2; `lince_av::exchange` now
  re-exports it and keeps `double::Screen`, the consumer for tests.
  `ShellRequest::Stream { slot, source }` carries the consumer's end to the Stage, and
  `DropImage` ends the stream.
- **MD-3 — The media clock is one atomic word, at rate 1** (gap: the design says "the audio
  clock" and names no representation). Playing, the word holds `media − monotonic`; paused,
  the position. Any thread may store it and every reader is one load, so the Stage reads it at
  the latch without a lock, a retry or a second word to tear. The audio callback stores it for
  the voice it plays with every buffer (which also absorbs the device's drift); a source with
  no sound stores it once from the monotonic clock. A playback speed would need a rate beside
  the offset and a way to read both together; the product has none, so it is left out.
- **MD-4 — A frame's memory holds the whole picture; its damage names what changed** (gap).
  The latch may pass frames over, so a frame cannot rely on what the frame before left in the
  texture. The producer therefore fills every memory completely and says which rectangle
  differs from the frame published before; the consumer copies and redraws only that. When
  frames are passed over, their damage is carried into the frame that is taken
  (`StreamSource::latch`), and a frame latched but never copied hands its damage on
  (`carry_damage`). The first frame after a seek or a new layout carries the whole picture
  whatever its producer says.
- **MD-5 — Three memories per stream, the consumer's, moving by ownership** (reading of `02f`
  §14.3 "the decoder and three frames"). One is being filled, one is queued, one is read by the
  frame in flight; a producer with none at home sleeps, which is the whole of the back-pressure.
  The consumer makes the memory (mapped upload memory on a GPU host, so the pipe is read
  straight into what the copy command reads; plain memory on the null host), and a memory is a
  `Box<dyn FrameMemory>` that moves through the rings, so exactly one thread can touch it at a
  time and neither crate needs `unsafe` for it. A memory that no longer serves the layout
  (too small, or more than twice too large) returns to the consumer to be released.
- **MD-6 — Seeks and layouts are generations, not messages** (gap). The producer bumps an
  epoch word at a seek and a generation inside the layout word at a new size; frames carry
  both, and the consumer drops what is older when it next looks. Nothing has to be acknowledged
  and no ring has to be drained in step.
- **MD-7 — Rest is the consumer's decision** (reading of `02f` §13 "Suspension" and §14.3: "2 s
  later the decoder and three frames are freed"). A producer knows only whether something shows
  its stream; the consumer knows since when nothing has. So one side keeps the policy: after
  `REST_NS` hidden the consumer calls `StreamSource::rest`, which releases every queued frame
  and sets the shown word to "at rest"; the producer then gives up its decoder and surrenders
  the memory at home, and a memory that comes back from a frame in flight is not recycled.
  Shown again, the consumer grants memory anew and the producer's first frame is whole. A
  source that is merely hidden keeps its decoder (a process blocked on its pipe, a canvas) so
  that a pan back within two seconds costs nothing.

## The Stage's side (`crates/stage/src/stage/media.rs`)

- **MD-15 — A latched frame reaches its texture by one copy command, from memory the producer
  filled** (reading of `04c` C7 point 3: "a streaming source may additionally upload its one
  newest frame per output frame"; `02d`'s "one write to the surface record" describes buffers
  the GPU decoded into). A stream has one texture (`create_owned`, as a shared-memory window)
  and three upload memories; the producer fills a memory off the Stage thread, the latch takes
  the newest frame due, and the frame that shows it records one `upload_texture` of the damaged
  rectangle before its pass. The slot's record names the texture from the first copy on and is
  not written again. No new Vulkan call sequence: the path is the one shared-memory windows
  use, with sizes bounded by the layout (sides at most 8,192) and the rectangle cut to it by
  the exchange. A frame given up before submission records its copy again in the next one. A
  ring of host-written textures (render's DR-81) would take the copy off the GPU and onto the
  media thread; it is left for a measurement to decide.
- **MD-16 — What shows a slot is judged by the Stage, with the frame's views** (gap: the
  design pauses a source when its owner's demand falls below Live, which Content hears; that
  demand reaches one zoom step and a margin past the screen). After a frame's views are built,
  a stream is shown on that output when a chunk naming its slot belongs to an item a view of
  that output draws Live with its box on the target (a view in 3D: Live is enough). The answer
  over all outputs is the producer's `shown` word. Judged in compose, so a pan that ends as
  the item comes into view starts its stream; nothing is judged while no stream is attached,
  and Content takes no turn. Not judged yet: an item wholly behind an opaque window, or a
  chunk scrolled out of its item's clip, still counts as shown.
- **MD-17 — A frame composes the output once, at the refresh it belongs to** (gap). A queued
  frame's time on the source's clock gives the first vblank whose picture is presented at or
  after it. Damage arms an output for the next vblank it can still make, so the chunks naming
  the slot are damaged one refresh before that vblank and no sooner: until then the output
  holds one wake (`FrameClock::request_wake`, as S-10's timed commits). Composed earlier, the
  frame would draw the old picture again for nothing; the null-host tests count one composed
  frame per frame latched and none before a frame's time. A paused clock arms nothing; the
  producer's `kick` asks for another look when it runs.
- **MD-18 — Two seconds hidden, a stream rests: no texture, no memory** (`02f` §14.3). The
  Stage keeps the time nothing has shown the slot and one wake on the first output's clock;
  when it fires the stream is put to rest (MD-7): queued frames and the texture go, the slot
  shows what Content drew under it, and the memories frames in flight still read are released
  as those complete. Shown again it gets a texture and memories anew and its producer's next
  frame is whole. A stream that is only hidden keeps everything, so a pan back costs nothing.
- **MD-19 — Frame memory is the Stage's wherever it is dropped; a lost device ends the
  streams** (main's condition). A memory is a `Mem` around the Stage's upload memory; dropped
  on any thread it goes home through a channel and is released on the Stage thread, and
  `StageStatus::stream_bytes` counts what is made and not yet let go (tests and measurements
  read it; it is zero after `DropImage` or a stopped Stage once the producer has let go). A
  copy that reports the device lost ends every stream at the next turn, as `stop_surfaces`
  does: their producers learn that nobody holds the stream.

## Sources

- **MD-8 — A GIF is decoded as it plays, one canvas held** (deviation from the product, which
  decoded every frame into memory first, up to 64 MiB). `gif::Gif` reads the frames' headers
  once when the file is opened (no pixel decoded: the timeline and the limits), then composes
  frame after frame onto one canvas as the clock asks, reading the file in order through the
  decoder's own buffer. The product's limits that still mean something are kept and checked
  before anything is allocated: a file of at most 32 MiB, a picture of at most 1920 × 1080, at
  most 600 frames, a frame delay of at least 20 ms, played once ("seek to 0 to replay"). The
  64 MiB bound on decoded frames is gone with the frames. Compositing follows GIF89a as the
  `image` crate does (the product's decoder; checked frame by frame in the tests): the frame
  before is kept, cleared to transparent or restored; a frame's transparent index leaves the
  canvas; a frame reaching past the picture is cut to it. The damage of a frame is its
  rectangle joined with what the frame before had cleared or restored, so a small animation
  copies and redraws a small rectangle. Going backwards starts again from the first frame
  (frames build on each other); catching up composes the frames in between and copies none.
- **MD-9 — Standard video stays an external FFmpeg, one process for the pictures** (the
  product's rule, `05l` §2; the dev shell's FFmpeg libraries are a GPL build, and a process
  cannot take the interface down with it). `ffprobe` is asked once for the picture's displayed
  size (rotation and pixel shape applied), its rate, the duration and whether there is sound.
  The size decoded is that size fitted into the caller's limit and the product's 1920 × 1080,
  never enlarged; the rate is the picture's own, at most 60 (the displays' focus). A decoder
  is started only when a frame is wanted, writes raw RGBx frames of exactly that size to a
  pipe, and is read without blocking straight into the frame memory. A seek is a new process.
  - **Exact positions.** The frame shown at `at` is frame `k = ⌊at · rate⌋`; FFmpeg passes by
    every frame before the time it is given, so it is given half a frame before `k`, and its
    frame `n` is shown from `(k + n) / rate`. Checked against a lossless file whose every
    frame names itself: seeks to a boundary, between two, forwards and backwards.
  - **A file is only a file.** It is named through the `file:` protocol with a protocol
    whitelist, so a name is never read as an option or another protocol and a playlist cannot
    reach the network; an address gets a 10 s read timeout instead.
  - **Memory.** FFmpeg's defaults keep many raw frames in its queues (362 MiB resident for a
    1080p picture, measured 28 November). One frame queued before the output, each frame
    written with one call (`-avioflags direct`) and one decoding thread (two above about 720p
    at 30 frames a second) bring that to about 170 MiB at 1080p and 90 MiB when the same file
    is decoded at 640 × 360.
  - **Reads.** A frame that fits the pipe (1 MiB: up to about 590 × 440 RGBx) arrives in one
    read. A larger one is taken in pipefuls: woken by the frame's first bytes, the thread
    would chase the writer a few pages at a time (about 100 reads a 1080p frame), so in the
    middle of a frame it looks again after 0.3 ms instead (`Step::Soon`).
  - **Later, with the owner's word:** the GPU's video decoder (`-hwaccel vaapi` with the scale
    and the conversion on the GPU) would take most of the decoder's CPU away; it is a new GPU
    path on the live machine and cannot be tried on lavapipe, so it is not turned on here.
    NV12 through the pipe with a colour matrix in the Stage's shader would cut the bytes moved
    by 62 %.
- **MD-10 — External programs: no fork, the Program's environment, always ended** (main's
  rules of 27 November). A program is run by its full path (found once on `PATH`, or named by
  the Program with `process::set_tool`) through `std::process::Command` with no `pre_exec`,
  which the standard library starts with `posix_spawn`; only media threads start one.
  `process::set_command_hook` is applied to every command before it starts (the Program takes
  the Stage's driver variables out of it). A child runs in a process group of its own and is
  killed with its group and reaped when it is dropped, while its number cannot have passed to
  anything else; if the interface dies first, the child's next write gets `EPIPE`. A decoder
  that gives nothing for `Options::stuck_after` (10 s, the product's read timeout) fails the
  source with `Error::Stuck`; one that ends with an error fails it with the last line it
  wrote; one that is missing fails it with the product's words ("FFmpeg is required for
  standard video: …"). Its error text is drained as it comes, so it can never fill a pipe.

## The media thread

- **MD-11 — One loop for every source, asleep unless it has a frame to make** (`05n` §1; gap:
  the design names the thread and not its loop). A turn handles commands, the end, rest, and
  at most one frame; then the thread sleeps in `poll` on its wake (a command, memory back,
  shown, hidden or at rest), on the decoder's pipe while its data is awaited, and on one
  deadline at most (the media's end, a decoder's patience). There is no periodic timer:
  memory coming back from the consumer is what paces a source, so it stays two frames ahead of
  the frame shown and no further. A paused, ended, hidden or failed source takes no turn.
- **MD-12 — A silent source begins when its first frame is out, and then runs on unseen**
  (gap). With no sound the media thread sets the clock. It holds the clock at the position
  until the frame of that position is published and starts it then, so a decoder that takes
  150 ms to start loses nothing and a source that was never shown has not begun. Once running
  the clock is never stopped by hiding: a source that fell behind (it was hidden, the machine
  was busy) repositions its decoder at the clock's position (`Engine::catch_up`) instead of
  showing what is over, and drops what it had queued. The end is the clock reaching the
  media's length, whether or not the decoder gave its last frame; if it had not (the stream
  was hidden), the picture of the end is owed and shown when the stream next is.
- **MD-13 — A component hears about changes, and asks for the position** (reading of `05aa` "It
  never makes Content run per frame"). `Event`s (ready with the source's description, state
  changes, a failure) go through a callback the Program gives, on changes only;
  `Player::position` reads the clock whenever the component wants a number. Nothing is sent per
  frame. `Player::settle` and `Player::turns` exist for tests and measurements only.

## Sound (`src/audio`)

- **MD-20 — The mixer mixes interleaved stereo `f32` at 48 kHz, whatever the device** (gap: the
  design names "the audio clock" and no format). One format for every voice means a source's
  sound decoder is started once with fixed arguments, before any device is open, and a device
  that closes and opens again with another format changes nothing for the sources. The device's
  side converts on the way out, only where the device differs: channels mapped (one: the two
  mixed; more than two: the first two), the rate changed by linear interpolation, samples
  converted. The system's output is asked for the mixer's own format first, so on a sound
  server the conversion is its (better) resampler's and this one is not used. A clip (a cue, a
  recording, speech) is one channel at its own rate and is resampled as it plays, as the
  product did.
- **MD-21 — Devices are behind a trait and opened by one thread** (`audio::device::Backend`,
  `audio::service`). A `cpal` stream cannot leave the thread that made it, and opening a device
  can take tens of milliseconds: the audio thread (`av-audio`) is the only one that opens, holds
  and closes devices, and nothing else ever waits for one. The system's devices are
  `audio::system::System` behind the `device` feature (off by default, `cpal` 0.18.2 as the
  lock has it); `audio::device::Null` is the only device tests and measurements use: `manual`
  moves when the test's `Pump` moves it, on the test's clock; `paced` takes a buffer every 10 ms
  on a thread, and is what sound plays to when no output works.
- **MD-22 — A source with sound runs on its sound's clock, set by the device's callback**
  (the hand-off's step 4; this replaces MD-12's rule for such sources). The sound of a file is a
  second `ffmpeg` (`-vn`, `f32le`), read by the same media thread into a voice of the mixer: a
  ring of half a second. With every buffer the device takes, the callback stores the voice's
  `MediaClock`: "the first frame of this buffer is at `media` on the source's timeline and is
  heard at `sounds_at`" (the callback's time plus the device's own delay). So the latch needs no
  change: pictures follow what is heard, and the device's drift is absorbed buffer by buffer.
  While the source stands (opened, paused, sought, ended) the media thread holds the clock at
  the position and the callback takes nothing. It runs when the first sound is in the voice
  (a twentieth of a second) and, where something shows it, the picture of its position is out;
  a source with sound does not wait for a picture nothing shows ("picture decoding pauses;
  audio continues", `05l` §2). Sound that has not arrived stops the clock (the pictures wait
  with it); a mute is a gain of 0 with the clock running; after the last sample the clock runs
  on by itself. When the callback starts the clock it wakes the media thread, which kicks the
  consumer (a paused clock arms nothing, MD-17). A sound decoder that fails or gives nothing
  for `stuck_after` is dropped with `Event::SoundFailed`, and the source plays on silent on the
  media thread's clock; a file with sound alone has no picture (`Info::size` is `[0, 0]`) and
  is as long as its sound.
- **MD-23 — Two writers, one clock word: the callback's stores are guarded** (gap). The media
  thread sets the clock at a pause, a seek and the end; the callback sets it with every buffer.
  A buffer in flight when the user pauses or seeks must not put the old position back, so the
  callback reads the clock's word before it mixes a voice and stores with a compare-and-swap
  against it (`MediaClock::play_if`, `pause_if`): a store by the media thread in between wins.
  If the pause came before the word was read, the callback sees "not playing" after its store
  and puts the word back (`restore_if`). The media thread itself never reads the clock for the
  position it stood the source at: it keeps that (`stand`), so a transient word cannot move a
  decoder to a wrong place.
- **MD-24 — The callback takes no lock, allocates nothing and frees nothing** (`04` thread
  rules; gap for sound). Voices reach the Renderer through a ring and leave it through another;
  the audio thread, woken for it, drops them and runs a clip's `on_end` there. Controls are
  atomic words (gain, playing, the seek's cut as a seqlock). The Renderer's only writes outside
  its own memory are the clocks, counters and at most one eventfd write per event (a writer
  waiting for room, a clock started, a voice over). The microphone's capture function follows
  the same rules.
- **MD-25 — A device is open only while something sounds or listens** (the owner's priority:
  the least resources). The output opens when the first sound needs it (a clip, or a voice that
  plays) and closes two seconds after the last (`OUTPUT_IDLE_NS`, as a stream's rest); a paused
  video keeps no device open. A microphone opens for its first consumer and closes with its
  last. At rest the audio thread sleeps with no timer: its one deadline is the output's two
  seconds. An output that cannot open or stops is reported (`AudioEvent::OutputFailed`, the
  product's words) and sound plays to the paced null device, so voices still run and clips
  still end; the system's device is tried again the next time one is needed or chosen.
- **MD-26 — One acquisition of a microphone, a ring for each consumer** (`05l` §3 applied to
  sound; the hand-off's step 5). The capture function writes what the device gives, mixed to
  one channel at the device's rate, into every consumer's ring; a consumer that does not read
  loses its own oldest sound and nobody else's (`Listener::lost`). A `Listener` is read by its
  own thread (speech, a call) and may be woken; a `Take` is gathered by the audio thread
  (woken when its one-second ring is half full) into one recording of at most 120 s
  (`MAX_TAKE_SECONDS`, the product's limit), ended by `finish`, by its limit, or by its
  microphone stopping (what it had is kept, then the reason is told). A take is a `Clip`: the
  sound library's WAV files are the components' (`sound/library.rs`, reused as it is).

## Cameras (`src/camera.rs`)

- **MD-27 — One acquisition per camera: a thread that gives each frame to every consumer**
  (`05l` §3; the hand-off's step 6). `Cameras::camera(index)` is the same acquisition for the
  same index. A viewer is a stream like any other (`Camera::preview` gives the `StreamSource`
  for an image slot): each frame captured is copied into the memory of every viewer that is
  shown and has a memory at home, with its capture time on the camera's clock (the time since
  it first opened), so the latch shows the newest and a viewer that is late misses frames and
  never queues them. A recogniser gets copies (`Camera::frames`): the newest frame, scaled by
  the nearest pixel to the size it asked for, as RGB on memory of its own that it gives back;
  a frame it did not take is replaced, so recognition sees the present and the frame path never
  waits for it. Frames are RGBx from the device (`nokhwa` decodes into the acquisition's one
  buffer), at most 4 Mpx as the product had it.
- **MD-28 — The camera is on only while a consumer needs frames** (the owner's priority; `05l`
  §3: "released when its last consumer goes"). A consumer is a recogniser, or a viewer that is
  shown or was within the last two seconds (the stream's rest, MD-7, so a pan back costs
  nothing). With every viewer at rest and no recogniser the device is released and the thread
  sleeps on its wake with no timer; with no consumer left the thread ends, and the next
  consumer starts one. A camera that fails says why (`CameraEvent::Failed`, `CameraState`) and
  is opened again only when a consumer is added or `Camera::retry` is called: never in a loop.
  The system's cameras are `camera::system::System` behind the `device` feature (`nokhwa`
  0.10.11, as the lock has it); `NullCameras` generates frames that name themselves, paced or
  given one by one by a test's `CameraPump`.

## Content's node (`crates/content/src/media.rs`, under main's one-off)

- **MD-29 — A component shows a stream with `World::media`, and gets the stream as a `MediaSource`**
  (the hand-off's step 7; gap: the design says what the Stage does with a stream and not how a
  component, which depends on Content alone, names one). A component cannot hold a `StreamSource`: it
  crosses to the Stage once and is gone when the node is. So what a component holds is a
  `MediaSource`: the pictures' size and a function that gives a consumer end, made by the
  Program around a `Player` (`Player::stream`, a new end while the source plays on) or a
  `Camera` (`Camera::preview`, one more viewer). `World::media` calls it once per node made:
  an item released by a zoom and built again shows the stream again, and the sound of a video
  never stops for it. The node is an owner node, so its chunk holds the picture and nothing
  else: a frame damages that chunk alone, and the displayed size the Stage tells the decoder
  is the node's box (the picture's own rectangle when the node is laid out by the pictures'
  shape). The slot is of the pictures' range and comes back the same way. Content takes no
  turn for a frame; a component learns of state changes through whatever the Program posts to it
  (`World::poster`), never per frame.

## Decoding at the displayed size

- **MD-30 — A stream is decoded at the size it is shown, and a change of size never empties the
  picture** (the hand-off's step 1, approved by main on 28 November; main's ruling 5 of 27
  November). Measured before: a 1080p file shown 640 × 360 costs its decoder 41 % of a core and
  173 MiB where 24 % and 81 MiB do, and the GPU a 1.9 ms copy where 0.3 ms does.
  - *The consumer says how large.* In `stream_shown` the Stage takes the box of each chunk
    naming the slot in an item a flat view draws Live on its target — the chunk's own bounds
    by the placement's scale and the view's px per unit, which does not depend on where the
    item is — and keeps the largest over views and outputs; a view in 3D makes it "not known"
    and the producer keeps its full size (the projected size at the camera's rest is the
    follow-up, as pictures have in render's DR-88). The size is sent in steps (64, 96, 128,
    192, …: `size_step`, `shown_box`) with hysteresis (`next_shown_size`: up when clearly
    larger, down only when an eighth more would still be clearly smaller), with the first
    "shown" — so a decoder that starts then starts at that size and no full-size texture is
    ever made — and afterwards only once the box has stayed the same for `SIZE_SETTLE_NS`
    (300 ms), with one wake armed for that moment: a zoom under way restarts nothing.
  - *The exchange keeps two layouts.* `configure` no longer empties the queue: frames of the
    layout before are still latched at their times, each saying its layout
    (`Latched::layout`), until the first frame of the new layout is latched; the first frame
    latched of a layout is whole, and damage is owed only within a layout. Two changes with no
    frame latched between drop the oldest frames. The rings hold 16 messages (the memories of
    two layouts are on their way during a change).
  - *The Stage keeps two textures for that moment.* The slot's record names the texture a
    frame was latched into last; the new layout's texture is made beside it and the record
    moves to it with its first frame, when the old texture goes. A copy carries its texture
    and its layout and is recorded only into a texture the stream still has, of that layout.
    No new command to the device: the same create, copy and drop as before, in another order.
  - *The producer follows.* `needed_side` gives the longer side frames need for the box, as a
    step, never more than the pictures have. Standing or hidden (`live` false: no frames
    flow), the decoder is positioned again where the source stands and decodes the picture at
    the new size, while the picture shown stays. Playing, a second `ffmpeg` starts at the new
    size 0.3 s of frames ahead (two at least), its first frame is read beside the frames, and
    between two frames, when the pictures reach that frame, it takes over (`Step::Layout`);
    if the pictures are past it, it drops frames until it has caught up. At most one extra
    decoder ever: a new size, the size in use again, a seek, a release, a pause or a decoder
    that fails, ends or gives nothing for `stuck_after` end the one waiting. GIFs and cameras
    are not scaled.

## Tests

- **MD-14 — Time in tests is a virtual clock; decoders are real** (as the Stage's DS-79). The
  media thread reads `lince_wire::time::now_ns`, so a test's virtual clock (installed on the
  threads it starts) decides what the latch sees: which frame is shown at which presented
  frame is exact under any load, and only "has the thread finished?" is waited for
  (`Player::settle`, a handshake: the thread answers when it next has nothing left to do).
  FFmpeg tests run the dev shell's real `ffmpeg` on files made in the test from frames that
  name themselves, stored without loss; fault tests (`tests/faults.rs`, its own process) put
  scripts in the decoders' place: missing, mute, crashing, wrapped.

## Measurements

### Slice 1 — what a source costs while it plays (28 November, 00:20–00:27)

`crates/av/scripts/measure.sh`: the `measure` example (`--profile fast`, built from the shared
tree at `1a9e3c2d` with `crates/av` and `crates/wire` clean), under the measuring lock, quiet by
`wait-quiet.sh` (other workstreams' compilers capped to one core at idle priority; the owner's
desktop in use: a browser at 20–40 % of a core, load average 8–12, package 75 °C, CPUs at
2.0–2.8 GHz). The Stage's side is `exchange::double::Screen` presenting at 60 Hz in real time,
each frame one period after its latch. Three runs; median [range]. Results:
`target/next-media/measure/20261128-001946/`.

| Source | Frames shown / passed over | Media thread, ms a frame (share of a core) | Decoder process, ms a frame (share) | Decoder resident | Frame memory (3) |
| --- | --- | --- | --- | --- | --- |
| GIF 480 × 270 at 25, every frame whole | 151 / 0 | 0.81 [0.80–0.86] (2.1 %) | — | — | 1.5 MiB |
| GIF 480 × 270 at 25, a 64 × 64 change | 151 / 0 | 0.095 [0.091–0.101] (0.24 %) | — | — | 1.5 MiB |
| GIF 1280 × 720 at 25, every frame whole | 111 / 0 [0–1] | 5.6 [5.2–6.5] (13.7 %) | — | — | 10.5 MiB |
| GIF 1920 × 1080 at 25, every frame whole | 42 / 0 | 11.7 [11.1–12.2] (29 %) | — | — | 23.7 MiB |
| GIF 1920 × 1080 at 25, a 64 × 64 change | 151 / 0 | 0.80 (2.0 %) | — | — | 23.7 MiB |
| H.264 640 × 360 at 24 | 145 / 0 | 0.21 [0.20–0.22] (0.52 %) | 1.83 [1.78–1.93] (4.5 %) | 52 MiB | 2.6 MiB |
| H.264 1280 × 720 at 30 | 181 / 0 | 0.94 [0.89–0.95] (2.9 %) | 6.29 [6.15–6.34] (19 %) | 94 MiB | 10.5 MiB |
| H.264 1920 × 1080 at 30 | 181 / 0 | 2.34 [2.09–2.40] (7.2 %) | 13.3 [13.1–14.4] (41 %) | 173 MiB [173–181] | 23.7 MiB |
| the same file decoded at 640 × 360 | 181 / 0 | 0.21 (0.64 %) | 7.99 [7.67–8.14] (24 %) | 81 MiB | 2.6 MiB |
| H.264 1920 × 1080 at 60 | 361 / 1 | 2.80 [2.56–2.80] (16.9 %) | 15.3 [14.0–15.5] (92 %) | 192 MiB [169–208] | 23.7 MiB |
| a hidden GIF, 3 s | — | 0 turns, 0 ms | — | — | — |
| a hidden video, 3 s | — | 0 turns | 0.2 ms in all, with the thread | — | — |

- No frame was shown later than a period after its time in any run but one (one frame of the
  720p GIF in run 2); the frames passed over are the ones a newer due frame replaced.
- The whole-frame GIFs are near the worst the product admits: banded pictures with noise,
  sized to stay within the 32 MiB file limit (which cuts the 720p one to 111 frames and the
  1080p one to 42). Their cost is the LZW decoding of the `gif` crate; a GIF that changes a
  small rectangle costs 0.1 ms a frame at 480 × 270.
- A 1080p GIF with a small change still costs 0.8 ms a frame: the whole canvas is copied
  into each frame memory (MD-4). Copying only what changed since that memory was last filled
  (each memory's age) would bring it to the 480 × 270 figure; next step.
- The external decoder is the cost of standard video: 41 % of a core for 1080p at 30, of
  which the conversion to RGB at full size is about half (the same file decoded at 640 × 360
  costs 24 %). The media thread itself is the pipe: 8.3 MiB a 1080p frame in about five turns.
  The levers, in order: decode at the displayed size (main's ruling 5), NV12 through the pipe
  with a colour matrix in the Stage's shader, the GPU's video decoder (MD-9).
- 1080p at 60 is at the edge: the decoder takes 92 % of a core with two threads.
- At rest nothing runs: a hidden source's thread takes no turn and its decoder stands on its
  full pipe.

### Slice 2 — what a playing source costs the Stage (28 November, 01:31–01:37)

`crates/av/scripts/measure.sh stage`: the `measure_stage` example (`--profile fast`, built from
the shared tree at `ad463e54` with `crates/wire` and `crates/stage/src/stage/media.rs` as
committed; other workstreams' uncommitted work in the tree is listed in the run's `tree.txt`).
The real Stage on the headless host of the GPU, one output of 1920 × 1080 at 60 Hz, one item
that shows the stream a texel a pixel; real sources (a GIF, H.264 through the dev shell's
`ffmpeg`). Under the measuring lock, quiet by `wait-quiet.sh`, every run under
`tools/hang-watch.sh` (no hang); the owner's desktop in use, load average 2–3.7, package
67–80 °C. Windows of 6 s; three runs; median [the three runs where they differ]. First on
lavapipe with validation and GPU-assisted validation: all nine scenarios, no error but naga's
10684. Results: `target/next-media/measure/20261128-013146-stage/`.

| Source | Video frames latched / Stage frames composed | Stage frames late (two in a row) | Compose, ms p50 / p99 | GPU, ms p50 | Stage thread, all work, ms a video frame (share of a core) | Stage wake-ups a video frame | Frame memory |
| --- | --- | --- | --- | --- | --- | --- | --- |
| GIF 480 × 270 at 25, a 64 × 64 change | 150 / 150 | 0 (0) | 0.23 / 0.39 | 0.12 | 0.39 (0.97 %) | 5.0 | 1.5 MiB |
| GIF 480 × 270 at 25, whole frames | 150 / 150 | 0 (0) | 0.24 / 0.41 | 0.14 | 0.41 (1.0 %) | 5.0 | 1.5 MiB |
| H.264 640 × 360 at 24 | 144 / 144 | 0 [0, 0, 1] (0) | 0.24 / 0.39 | 0.29 | 0.41 (0.97 %) | 5.0 | 2.6 MiB |
| H.264 640 × 360 at 60 | 358 [358, 357, 360] / the same | 2 [2, 3, 0] (0) | 0.22 / 0.38 | 0.23 | 0.37 (2.2 %) | 4.0 | 2.6 MiB |
| H.264 1280 × 720 at 30 | 180 / 180 | 0 (0) | 0.21 / 0.37 | 0.89 | 0.41 (1.2 %) | 5.0 | 10.5 MiB |
| H.264 1920 × 1080 at 30 | 180 [181, 180, 180] / the same | 0 [1, 0, 0] (0) | 0.20 / 0.38 | 1.86 | 0.43 (1.3 %) | 5.0 | 23.7 MiB |
| a hidden video, 6 s | 0 / 0 | — | — | — | 0.26 ms and one wake-up in the 6 s (the rest, 2 s after it was hidden) | — | 0 (released at the rest) |
| a paused video, 6 s | 0 / 0 | — | — | — | 0 ms, no wake-up | — | 2.6 MiB |
| a hidden GIF, 6 s | 0 / 0 | — | — | — | 0.05 ms and one wake-up in the 6 s | — | 0 |

- The Stage composes exactly one frame for each video frame and none between them, and never
  two late frames in a row. Its cost a video frame does not grow with the picture: 0.4 ms of
  CPU in all, half of it the partial frame that redraws the item, the rest five wake-ups (the
  producer's publish, the wake one refresh before the frame's vblank, the latch, the GPU's
  completion, the flip). At 24–30 frames a second that is 1–1.3 % of a core.
- The picture's size is paid on the GPU: the copy of the damaged rectangle is 0.12 ms for a
  64 × 64 change and 1.9 ms for a whole 1080p frame (8.3 MiB). Decoding at the displayed size
  cuts it with the decoder's cost (MD-30).
- The media threads' and the decoder's costs are those of slice 1 (0.1–1.9 ms and 1.8–13.5 ms a
  frame).
- At rest nothing runs: a paused source costs the Stage no CPU and no wake-up; a hidden one
  costs one wake-up, 2 s after it was hidden, which releases its texture and memory.
- What could still go: the wake one refresh before a frame's vblank and the latch that follows
  are two wake-ups where a frame clock that took "damage for vblank V" would need one (render's
  file); and the frame composed redraws the item's chunk around the picture, as any damage in
  an item does.

### Slice 2 — H1 before and after the hooks (28 November, 01:26–01:30)

Main's condition for the hooks in the Stage's frame path: with no stream attached a frame pays
branches only. `crates/av/scripts/h1-before-after.sh`: `stage-proof` at `--profile fast` built
from clean snapshots of `bf1f089c` (before) and `23e2e2f5` (after), kept with their `.tree`
files in `target/next-media/bins/`; `h1-synthetic --seconds 10 --one-output` paced at 60 Hz
and back to back, three runs each, interleaved, under the lock (quiet) and the hang watcher,
in a scope builds cannot starve; load average 5.5 falling to 2, package 97 °C at the start.
Median [the three runs]. Results: `target/next-media/measure/20261128-012603-h1/`.

| | Before | After |
| --- | --- | --- |
| 60 Hz: frames on time of 600 due | 0.9917 [0.9917, 0.9917, 0.9933] | 0.9917 [0.9917, 0.9917, 0.9833] |
| 60 Hz: late frames (all late on the GPU, none on the CPU; longest run 1 in every run) | 3 [3, 3, 2] | 3 [3, 3, 5] |
| 60 Hz: compose, wall, mean ms | 0.419 [0.419, 0.413, 0.434] | 0.428 [0.428, 0.411, 0.438] |
| 60 Hz: compose p50 / p95 ms | 0.410 / 0.629 | 0.421 / 0.632 |
| 60 Hz: Stage thread, all work, ms a frame | 0.554 [0.554, 0.546, 0.567] | 0.557 [0.557, 0.541, 0.575] |
| back to back: compose, wall, mean ms | 0.285 [0.305, 0.279, 0.285] | 0.284 [0.284, 0.288, 0.283] |
| back to back: compose p50 / p95 ms | 0.262 / 0.458 | 0.255 / 0.471 |
| back to back: Stage thread, all work, ms a frame | 0.399 [0.418, 0.388, 0.399] | 0.393 [0.383, 0.399, 0.393] |
| back to back: frames composed in 10 s | 2114 [1940, 2114, 2227] | 2147 [2147, 1997, 2272] |

The difference between the medians (2 % paced, −0.6 % back to back) is inside the spread of
either side's three runs (5–7 %).

**The paced pair again** (main's ruling: the third "after" run above had 5 late frames, more
than any "before" run). `h1-before-after.sh paced`, 01:40–01:43: five runs each, interleaved,
every frame's record kept, the package at 69–76 °C at each run's start, quiet, under the lock
and the hang watcher. `scripts/h1-late.py` lists each late frame. Results:
`target/next-media/measure/20261128-014005-h1/`.

| | Before | After |
| --- | --- | --- |
| Late frames of the 600 due, per run | 1, 2, 2, 2, 3 | 3, 1, 1, 1, 2 |
| Longest run of late frames | 1 in every run | 1 in every run |
| Compose, wall, mean ms, per run | 0.353, 0.345, 0.395, 0.409, 0.423 | 0.362, 0.392, 0.375, 0.423, 0.406 |

Every late frame in the measured window, on both sides, was late on the GPU and none on the
CPU: the GPU finished 0.07–2.8 ms after the frame's target while its clock stood at
100–350 MHz (the driver had asked for its floor between frames; such a frame takes 5.4–6.9 ms
of GPU where the others take 2.2 ms), and the frame was shown one refresh later. They fall
anywhere in the run (2.6 s to 11.8 s). Outside the window, the first two frames of every run
are late (bring-up), and one "after" run had a frame late on the CPU at 2.45 s, still in
bring-up (a 2.8 ms compose, the GPU done 27 ms after its target, the package throttled).

**And a third time** (main: "the machine is idle and cool now"), 10:19–10:23, the same script:
five runs each, interleaved, no other agent building (load average 3.0 falling to 1.6), the
package at 58–84 °C at each run's start. Results:
`target/next-media/measure/20261128-101935-h1/`.

| | Before | After |
| --- | --- | --- |
| Late frames of the 600 due, per run | 3, 3, 3, 3, 2 | 2, 4, 3, 0, 2 |
| Longest run of late frames | 1 in every run | 1 (0 in the run with none) |
| Compose, wall, mean ms, per run (median) | 0.396, 0.480, 0.456, 0.364, 0.372 (0.396) | 0.471, 0.499, 0.369, 0.370, 0.364 (0.370) |
| Compose p50 / p95 ms, medians | 0.382 / 0.595 | 0.356 / 0.568 |
| Stage thread, all work, ms a frame, median | 0.533 | 0.498 |

Again every late frame is late on the GPU (0.02–2.85 ms after its target, its clock at
0–350 MHz with 100 MHz asked) and none on the CPU.

**Over the three sets, 13 runs a side:** 32 late frames of 7,800 due before the hooks and 31
after; the compose time's medians are 0.419, 0.395, 0.396 ms before and 0.428, 0.392, 0.370 ms
after. Single runs range from 1 to 3 late frames before and from 0 to 5 after, as counts with
a mean of 2.4 do. The hooks add no late frame and no compose time with no stream attached.
What they do in such a frame, each on an empty list: `Surfaces::has_mail` and `has_copies`
(an empty iteration each), `media.record` in `record_uploads` and `media_completed` (an empty
loop each), `media_frame`, `on_media` and `media_wake` (one branch each, before anything
else); no system call, no allocation, no GPU command. The late frames are the GPU's own: a
frame drawn at its floor clock after an idle gap (render's DR-53).
