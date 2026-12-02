# Handoff: `lince-av`

Media on the interface core (`05l` §2, §3, §11; `05-staged-plan.md` "Media on the core"):
moving pictures and sound for native content. One media thread per source decodes; frames reach
the Stage through an exchange and are shown in an image slot, the frame chosen by the source's
clock at each latch; sound goes out through one mixer whose device callback sets that clock; a
microphone and a camera are each acquired once and shared. Every choice is in `DECISIONS.md`
(MD-1 to MD-30).

**This crate is the core the media components are built on; the components are not here.** They are
`crates/media-components` (the video castle, embedded media, the media Sand, sound and the sound Area,
the recorder, speech, capture, the hand camera, the media parts of communication), a components crate
on `lince-content`, with its Program side in `crates/interface`. "Building a component on this", below,
says how a component reaches this crate.

## State (28 November, round 2)

**Everything of round 2 is compiled only, never run** (the owner's order of 28 November: code
only). `cargo check` and `cargo clippy` pass for `lince-av` (all targets, with and without
`device`), `lince-wire`, `lince-stage` (lib, `media_null`, `media_gpu`) and `lince-content`
(lib, tests). The tests are written beside the code and wait for their first run. Round 1's
parts (slices 1 and 2) were tested and measured; round 2 changed the exchange, the media thread
and the Stage's side under them, so round 1's suites must be run again too. No real audio
device, camera or microphone was opened.

| Part | Where | State |
| --- | --- | --- |
| The media clock | `crates/wire/src/media.rs` (`MediaClock`) | round 1, tested. Round 2: guarded stores (`word`, `play_if`, `pause_if`, `restore_if`) for the audio callback (MD-23): 1 test, not run |
| The frame exchange | `crates/wire/src/media.rs` (`stream`, `StreamWriter`, `StreamSource`) | round 1, tested (14). Round 2 (MD-30): the displayed size word (`set_shown(shown, size)`, `shown_size()`), `size_step`, `shown_box`, `next_shown_size`, `needed_side`, two layouts in the queue (`Latched::layout`, `before()`), rings of 16: 3 tests new or rewritten, not run |
| GIF | `src/gif.rs` | round 1, tested, measured (MD-8). Not scaled |
| Standard video, pictures | `src/ffmpeg.rs` (`FfmpegEngine`), `src/process.rs` | round 1, tested, measured (MD-9, MD-10). Round 2: decodes at the displayed size, with a change-over decoder while playing (MD-30): 2 tests, not run |
| Standard video, sound | `src/ffmpeg.rs` (`FfmpegSound`), `src/source.rs` | round 2 (MD-22): a second decoder into a voice of the mixer; the source runs on its sound's clock; sound alone plays without a picture. 2 tests (real `ffmpeg`, the test as the device), not run |
| The media thread | `src/source.rs`, `src/player.rs` | round 1, tested (MD-11–MD-14). Round 2: sound, standing positions, `Player::stream()` (a new consumer end), the displayed size |
| The mixer | `src/audio/mixer.rs` (`Mixer`, `Renderer`, `VoiceWriter`, `ClipHandle`) | round 2 (MD-20, MD-22–MD-24): 7 tests, not run |
| Audio devices | `src/audio/device.rs` (`Backend`, `Null`, `Pump`), `src/audio/system.rs` (`System`, feature `device`) | round 2 (MD-21): the null device (2 tests) and the output conversion (2 tests), not run. `System` (cpal) has never been opened |
| The audio service | `src/audio/service.rs` (`Audio`, `Listener`, `Take`) | round 2 (MD-25, MD-26): output opened on demand, one microphone acquisition shared, takes of at most 120 s. 5 tests on the manual null device, not run |
| Cameras | `src/camera.rs` (`Cameras`, `Camera`, `Frames`, `NullCameras`; `system::System`, feature `device`) | round 2 (MD-27, MD-28): 3 tests on the pumped null camera, not run. `System` (nokhwa) has never been opened |
| The Stage's side | `crates/stage/src/stage/media.rs` | round 1 (slice 2), tested and measured (MD-15–MD-19). Round 2 (MD-30): the displayed size, two textures during a change of layout: `media_null` has 2 tests new or rewritten, not run; `media_gpu` is unchanged and must pass again, on lavapipe first |
| Content's node | `crates/content/src/media.rs` (`World::media`, `MediaSource`) | round 2 (MD-29, under main's one-off): `tests/media.rs` (2), not run |
| NV12, one wake-up less a frame | — | not started (below) |

## What to run first, when running is allowed again

1. `crates/av/scripts/cargo.sh test -p lince-wire media` and `test -p lince-av` (needs the dev
   shell's `ffmpeg`): the exchange, the mixer, the service, cameras, both players. The sound
   and size tests wait in real time for decoder processes; give them a quiet machine.
2. `cargo.sh test -p lince-stage --test media_null` and `test -p lince-content --test media`.
3. **`media_gpu` on lavapipe with validation and GPU-assisted validation before any real-GPU
   run** (`tools/run-guarded.sh media bash crates/stage/scripts/lavapipe.sh test <binary>`),
   then under `tools/hang-watch.sh`. MD-30 adds no command to the device, but a stream now has
   two textures during a change of layout and the order of create, copy and drop changed; the
   read-back test the hand-off planned ("the old picture between a new layout and its first
   frame") is not written.
4. Measure: a 1080p file in a 640 × 360 item before and after MD-30 (`scripts/measure.sh
   stage`; the "before" figures are in `DECISIONS.md`), the audio callback's time
   (`Mixer::stats`: `render_ns`, `render_max_ns`) and a picture's offset from its sound.
5. Only then, with the owner's word: `--features device` on the real output, microphone and
   camera.

## Building a component on this

A component depends on `lince-content` alone, so it never names a type of this crate. The Program
(`crates/interface`) owns the players, the audio service and the cameras, and gives the component plain
handles. Nothing below is wired into `lince-interface` yet: the agent that ports the components adds the
dependency (`lince-av = { path = "../av", features = ["device"] }`), these objects and the
contract with its components crate (a host trait installed with `World::set_ext`, as the terminal's
`SessionIo`, is the direct way; events come back with `World::poster`).

**Once, at start (the Program).** Child programs must not inherit the Stage's GPU driver
settings; devices are opened by the audio thread only, never by a call of yours.

```rust
lince_av::process::set_command_hook(|command| lince_stage::gpu::driver_env::remove_from(command));
let poster = world.poster(); // lince_content::jobs::Poster: runs a closure on the Content thread
let audio = Audio::start(Box::new(lince_av::audio::system::System), Box::new({
    let poster = poster.clone();
    move |event: AudioEvent| poster.post(move |w| { /* OutputFailed(text): show it; InputOpened … */ })
}))?;
let cameras = Cameras::new(Box::new(lince_av::camera::system::System), Box::new(/* CameraEvent */));
```

Every callback of this crate (`Events`, `AudioEvents`, `TakeEvents`, `CameraEvents`, a clip's
`on_end`) runs on a media or audio thread and must not block: post to Content and return.

**A video with sound.** `Player::open` returns at once; `Event::Ready(info)` says what it is.
With `Options::sound` the source plays its sound through the mixer and its pictures follow what
is heard; without, it is silent. The picture is shown by a media node, which asks its
`MediaSource` for a consumer end each time it is built: the first is the one `open` returned,
later ones come from `Player::stream()`, so an item released by a zoom and built again shows the
picture again while the sound never stops.

```rust
let (player, first) = Player::open(
    Media::File(path), // or Media::Url(address), Media::Gif(path)
    Options { sound: Some(audio.mixer().clone()), position: 0, paused: false, ..Options::default() },
    Box::new({ let poster = poster.clone(); move |event| poster.post(move |w| { /* Ready(info), State(..), Failed(e): e.to_string() is the user's text, SoundFailed(text) */ }) }),
)?;
let player = Arc::new(Mutex::new(player));
let first = Mutex::new(Some(first));
// After Event::Ready(info), with info.size != [0, 0] (sound alone has no picture):
let source = MediaSource::new(info.size, {
    let player = player.clone();
    move || first.lock().ok()?.take().or_else(|| Some(player.lock().ok()?.stream()))
});
// In the component's builder, on the Content thread:
let picture = w.media(parent, LayoutStyle::default().w(Sizing::Fill(1.0)).h(Sizing::Fit), Visual::NONE, &source, ImageFit::Contain);
// Controls, from any thread (they are messages to the media thread):
player.lock()?.pause();        // play(), seek(ns), set_volume(0.0..=1.0), set_muted(bool)
let at = player.lock()?.position(); // read when a readout needs it; never pushed per frame
```

Dropping the `Player` closes the source, its decoders and its voice. A hidden picture stops
its picture decoder and keeps its sound; a paused source keeps no device open. The decoder
follows the size the picture is drawn at by itself (MD-30): give the media node the box the
picture should have and nothing else.

**A sound cue.** A clip is one channel of samples at its own rate (the sound library's `Clip`:
`sound/library.rs` and `sound/dsp.rs` are reused as they are, `.agents/port-reuse.txt`).

```rust
let cue = Clip { samples: Arc::from(samples), rate: 44_100 };
let playing = audio.mixer().play(cue.clone(), 0.7, Some(Box::new(move |whole| { /* off the callback: post */ })))?;
playing.stop(); // with the next buffer; playing.set_gain(..); playing.playing()
```

The output opens for the first sound and closes two seconds after the last. A component that
replaces its own sound (a preview, a spoken reply) keeps the `ClipHandle` and stops the one
before. `Mixer::play` returns `AudioError::Busy` when 64 sounds wait: show `to_string()`.
Cues that other component crates ask for (the Time Castle's blip and spoken titles, `lince-life`'s
LF-9; an Area's sound on crossing) need a key in `crates/component-hosts` (through main): the
Program installs a function there that calls `Mixer::play`, and the asking component looks it up
with `World::ext`, as hosted parts do.

**A recording.** A take is gathered by the audio thread from the one acquisition of the
microphone; other consumers (speech, a call) share it.

```rust
let take = audio.record(None /* the default microphone, or Some(name) from audio.devices(..) */, lince_av::audio::MAX_TAKE_SECONDS, Box::new({
    let poster = poster.clone();
    move |event| poster.post(move |w| match event {
        TakeEvent::Started { rate } => { /* "Recording microphone · maximum 120 seconds" */ }
        TakeEvent::Done { clip, full } => { /* library.save_recording(path, &clip); `full`: it reached 120 s */ }
        TakeEvent::Failed(why) => { /* "No microphone available", "Microphone stopped: …" */ }
    })
}));
take.seconds(); take.level(); // for a counter and a meter, read when drawn
take.finish(); // "Stop & save": Done follows.   take.cancel(): nothing follows
```

Speech and calls read the microphone themselves: `audio.listen(device, seconds, wake)` gives a
`Listener` (`state()`, `read(&mut [f32])`, `available()`, `lost()`, `level()`), one channel at
the device's rate (`ListenerState::Live { rate }`); resample to what the recogniser wants.

**A camera preview.** One acquisition serves every preview and every recogniser.

```rust
let camera = cameras.camera(0)?; // cameras.list() off the Content thread, for a chooser
let source = MediaSource::new(lince_av::camera::WANT_SIZE, { let camera = camera.clone(); move || camera.preview().ok() });
w.media(parent, layout, Visual::NONE, &source, ImageFit::Contain);
// The hand tracker, on its worker (`lince-hand-input` takes RGB):
let frames = camera.frames([640, 480], Some(worker_wake))?;
if let Some(frame) = frames.take() { /* frame.rgb, frame.size, frame.at */ frames.give_back(frame); }
```

The camera is on only while a recogniser listens or a preview is shown; `camera.state()` and
`CameraEvent` say when it is `Live { size }` or `Failed(text)`; `camera.retry()` tries a
failed one again. A preview built before the camera's size is known uses `WANT_SIZE` for its
shape; build it again when `Opened { size }` differs.

**A call's tile** is the same as a camera preview with your own producer: make
`lince_wire::media::stream(clock, wake)`, give the `StreamSource` through a `MediaSource`, and
on the thread that has the decoded frames `configure(Layout)`, `take()` a memory, fill it and
`publish(mem, pts, damage)` (`src/camera.rs`'s `run` is the model: 40 lines).

**Tests of a component** need none of this: Content's stage double keeps the streams a node hands
over (`StageDouble::streams`), and a test's `MediaSource` can make a `stream` pair itself
(`crates/content/tests/media.rs`).

## API

- `Player::open(Media, Options, Events) -> io::Result<(Player, StreamSource)>`;
  `Player::{play, pause, seek, set_volume, set_muted, stream, position, duration, state, clock,
  join}`; `Event::{Ready(Info), State(State), Failed(Error), SoundFailed(String)}`;
  `Options { position, paused, max_size, stuck_after, sound, volume, muted }`.
- `audio::{Audio, AudioEvent, Mixer, VoiceWriter, ClipHandle, Clip, Listener, ListenerState,
  Take, TakeEvent, RATE, CHANNELS, MAX_TAKE_SECONDS}`; `audio::mixer::{Renderer, AudioError,
  MixStats}`; `audio::device::{Backend, Stream, Null, Pump, tone}`; `audio::system::System`.
  `Audio::{start, mixer, set_output, devices, listen, record}`.
- `camera::{Cameras, Camera, Frames, Frame, CameraInfo, CameraEvent, CameraState,
  CameraBackend, CameraDevice, NullCameras, CameraPump}`; `camera::system::System`.
- `process::{set_command_hook, set_tool}`; `exchange::*` (`lince_wire::media`, re-exported) and
  `exchange::double::Screen` (`show(shown, drawn)`, `frame(t)`, `texel`, `layout`, `sent`).
- Content: `lince_content::media::MediaSource`, `World::media(parent, layout, visual, &source,
  fit)` (`crates/content/HANDOFF.md`, "Made by Media under main's one-off").

## Build and test

- Only through the guard: `crates/av/scripts/cargo.sh check -p lince-av --tests --examples`
  (the dev shell, `target/next-media`, two jobs); `--features device` compiles the system's
  devices too. Tests (`cargo.sh test -p lince-av`) need the dev shell's `ffmpeg` and `/bin/sh`;
  **not run in round 2**.
- Clippy is part of the check: `cargo.sh clippy -p lince-av -p lince-wire --all-targets`
  (again with `--features lince-av/device`), `clippy -p lince-stage --lib --test media_null
  --test media_gpu`, `clippy -p lince-content --lib --test media`.
- A change to `crates/wire` or a shared type: `ENGINE=1 cargo.sh check -p lince-interface` (the
  shared `target/next-backend`). On 28 November that check failed only in other workstreams'
  unfinished files of `crates/interface`; everything it depends on compiled.
- Measuring (`scripts/measure.sh`, `scripts/h1-before-after.sh`) is as in round 1; its figures
  are in `DECISIONS.md`, "Measurements". Tests never play through the real output and never
  open a real camera or microphone: tones and frames are generated, files are made locally,
  and there is no network.

## Known gaps and open questions

- **Nothing of round 2 has run.** The riskiest parts, in order: the media thread's start with
  sound (two decoders and the device must meet), the change-over between two decoders, the
  guarded clock stores under a real callback, and the Stage's two textures on a real GPU.
- The output's rate conversion is linear interpolation: used only when the device refuses
  48 kHz stereo (a sound server takes it); a better resampler if such a device matters.
- A resumed source's clock steps forward by the output's delay (a few tens of ms): the sound
  taken before the pause was not all heard. Pictures follow; nothing is repeated.
- A source's sound is one decoder for its whole length, not scaled by what is audible: a
  muted or hidden source still decodes its sound (the clock runs by it).
- A stream shown by a view in 3D is decoded at its full size ("not known"); the projected size
  at the camera's rest is the follow-up (render's DR-88).
- What shows a slot ignores occlusion and an item's own clip (MD-16).
- `Media::Url` is built and not tested; the GPU's video decoder is left off (the owner's
  decision, 27 November).
- A camera's frames are copied whole to each viewer and scaled by the nearest pixel for a
  recogniser; neither follows the displayed size.
- Content's summary of an item (zoomed out) shows no thumbnail of a stream.

## Next steps, in order

1. Run and fix what the first run finds ("What to run first", above).
2. *NV12 with a colour matrix in the Stage's shader* (approved in principle by main, 27
   November: "send me the exact lines first, with the colour handling stated (BT.601 or BT.709,
   limited or full range, taken from the stream's own tags, never assumed). Run it on lavapipe
   with validation before the GPU"). `ffmpeg … -pix_fmt nv12` writes 12 bits a pixel where RGBx
   is 32: the pipe, the media thread's copy and the upload shrink 2.7 times and FFmpeg's
   conversion to RGB goes. `PixelFormat::Nv12` with the matrix and range in the layout word
   (from `ffprobe`'s `color_space` and `color_range`; a stream that says nothing stays RGB);
   an R8 and an RG8 texture, sampled by the `Image` path when the surface record's flag says
   so. A new GPU path: not without main's word.
3. *One wake-up less a video frame* (render's file): `crates/stage/HANDOFF.md`, render's next
   steps, item 3.
4. Smaller: a GIF copies its whole canvas into each frame memory (0.8 ms a frame at 1080p for a
   64 × 64 change): copy what changed since that memory was last filled; cache what shows a
   slot if a scene holds many streams.

Main's rules for FFmpeg processes stay: started without forking this process (no `pre_exec`),
never from the Stage thread, their environment through a hook the Program sets; a stuck,
crashed or missing `ffmpeg` ends the stream in an error state a tool can show; every size is
checked against the product's limits before any allocation or copy.
