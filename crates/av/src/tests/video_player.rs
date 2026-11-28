//! A video file played through the external FFmpeg and its media thread. The files are made
//! here, by the dev shell's `ffmpeg`, from frames the test writes: frame `n` is one colour that
//! names `n`, stored without loss, so what the screen shows says exactly which frame it is.

use super::*;
use crate::Error;
use crate::exchange::MEMORIES;
use std::io::Write;
use std::process::{Command, Stdio};

/// The colour of frame `n`.
fn colour(n: u32) -> [u8; 3] {
    [(n * 37 % 256) as u8, (n * 91 % 256) as u8, (255 - n * 11 % 256) as u8]
}

/// Which frame a texel of that colour is.
fn frame_of(texel: [u8; 4], frames: u32) -> Option<u32> {
    (0..frames).find(|&n| colour(n) == [texel[0], texel[1], texel[2]])
}

/// A video of `frames` frames of `size` at `rate` frames a second, frame `n` filled with
/// `colour(n)`, stored without loss (FFV1 in Matroska); with a 440 Hz tone when `sound`.
fn make_video(scratch: &Scratch, name: &str, size: [u32; 2], rate: u32, frames: u32, sound: bool) -> PathBuf {
    let path = scratch.path(name);
    let ffmpeg = crate::process::tool("ffmpeg").expect("ffmpeg in the development shell");
    let mut command = Command::new(ffmpeg);
    command.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s"]).arg(format!("{}x{}", size[0], size[1])).arg("-r").arg(rate.to_string()).args(["-i", "pipe:0"]);
    if sound {
        command.args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-shortest", "-c:a", "flac"]);
    }
    command.args(["-c:v", "ffv1", "-pix_fmt", "bgr0"]).arg(&path).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::inherit());
    let mut child = command.spawn().expect("ffmpeg starts");
    {
        let mut input = child.stdin.take().expect("its input");
        for n in 0..frames {
            let frame: Vec<u8> = colour(n).iter().copied().cycle().take((size[0] * size[1] * 3) as usize).collect();
            input.write_all(&frame).expect("a frame written");
        }
    }
    assert!(child.wait().expect("ffmpeg ends").success(), "the test video was made");
    path
}

/// Decoder processes still running on the file named `name` in `scratch`: those one of whose
/// arguments is exactly that input.
fn decoders(scratch: &Scratch, name: &str) -> usize {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return 0;
    };
    let wanted = format!("file:{}", scratch.path(name).display());
    entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()))
        .filter(|e| std::fs::read(e.path().join("cmdline")).is_ok_and(|c| c.split(|&b| b == 0).any(|arg| arg == wanted.as_bytes())))
        .count()
}

/// The video opened and shown, its first frames decoded: the next presented frame shows frame 0.
fn playing(scratch: &Scratch, name: &str, frames: u32, options: Options) -> Rig {
    let path = make_video(scratch, name, [32, 18], 10, frames, false);
    let mut rig = Rig::open(Media::File(path), options);
    rig.screen.show(true, None);
    rig.ready();
    assert_eq!(rig.frame(), None, "the layout is seen and memory granted");
    rig
}

/// Waits for the decoder (another process) to have given `n` frames in all.
fn published(rig: &mut Rig, n: u64) {
    rig.until("the decoder's frames", |rig| rig.stats().published >= n || rig.player.state() == State::Failed);
    assert_ne!(rig.player.state(), State::Failed, "{:?}", rig.events());
    rig.settle();
}

#[test]
fn a_video_shows_each_frame_at_its_time_and_ends() {
    let scratch = Scratch::new("video-plays");
    let path = make_video(&scratch, "plays.mkv", [32, 18], 10, 20, false);
    let mut rig = Rig::open(Media::File(path), Options::default());
    rig.screen.show(true, None);
    let info = rig.ready();
    assert_eq!((info.size, info.rate, info.frames, info.sound), ([32, 18], Some([10, 1]), None, false));
    assert!(info.duration.is_some_and(|d| (d - 2_000 * MS).abs() <= 50 * MS), "{info:?}");
    assert_eq!(rig.frame(), None);
    assert_eq!(rig.player.position(), 0, "it stands at its start until its first frame is out");
    for k in 0..20u32 {
        // The decoder is another process: its frame is waited for, the time it is shown at is not.
        published(&mut rig, u64::from(k) + 1);
        if k == 0 {
            assert_eq!(rig.frame(), Some(0));
        } else {
            assert_eq!(rig.step(98), None, "frame {k} is not shown before its time");
            assert_eq!(rig.step(2), Some(i64::from(k) * 100 * MS));
        }
        assert_eq!(frame_of(rig.screen.texel(0, 0), 20), Some(k), "the picture is frame {k}");
        assert_eq!(frame_of(rig.screen.texel(31, 17), 20), Some(k));
        assert_eq!(rig.player.position(), i64::from(k) * 100 * MS);
    }
    assert_eq!(rig.stats(), Stats { published: 20, latched: 20, late: 0, stale: 0 });
    // The decoder's output ends; the source ends when its clock reaches its length.
    rig.until("the decoder to end", |rig| rig.player.duration().is_some_and(|d| d >= 2_000 * MS));
    let length = rig.player.duration().expect("its length");
    rig.step(99);
    assert_eq!(rig.player.state(), State::Playing);
    rig.step((length - 1_999 * MS) / MS + 1);
    assert_eq!((rig.player.state(), rig.player.position()), (State::Ended, length));
    // Its decoder has ended by itself (another process: it is given a moment).
    rig.until("the decoder to be gone", |_| decoders(&scratch, "plays.mkv") == 0);
}

#[test]
fn a_hidden_video_is_not_decoded_and_catches_up_when_shown() {
    let scratch = Scratch::new("video-hidden");
    let mut rig = playing(&scratch, "hidden.mkv", 40, Options::default());
    published(&mut rig, MEMORIES as u64);
    assert_eq!(rig.frame(), Some(0));
    // Hidden at 0 ms: the thread reads nothing more, so the decoder stands on its full pipe.
    rig.screen.show(false, None);
    rig.settle();
    let turns = rig.player.turns();
    rig.clock.advance(1_250 * MS as u64);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!((rig.player.turns(), rig.stats().published), (turns, MEMORIES as u64), "nothing is read while nothing shows it");
    assert_eq!(decoders(&scratch, "hidden.mkv"), 1, "the decoder waits, it is not restarted");
    // Shown at 1,250 ms: the frames in between are read and passed by; what is shown goes
    // forward only and arrives at frame 12, then keeps its times.
    rig.screen.show(true, None);
    rig.until("the frame of the position", |rig| {
        rig.frame();
        frame_of(rig.screen.texel(0, 0), 40) == Some(12)
    });
    let shown: Vec<i64> = rig.screen.shown.iter().map(|f| f.pts).collect();
    assert!(shown.windows(2).all(|w| w[0] < w[1]), "never backwards: {shown:?}");
    assert!(rig.stats().published < 13, "frames already over were not published: {:?}", rig.stats());
    // The frame after it is on its way from the decoder.
    let stats = rig.stats();
    published(&mut rig, stats.latched + stats.late + stats.stale + 1);
    assert_eq!(rig.step(48), None);
    assert_eq!(rig.step(2), Some(1_300 * MS));
    assert_eq!(frame_of(rig.screen.texel(5, 5), 40), Some(13));
}

#[test]
fn a_video_at_rest_has_no_decoder_and_restarts_at_its_position() {
    let scratch = Scratch::new("video-rest");
    // 200 frames: more than the decoder's pipe holds, so a running decoder is seen running.
    let mut rig = playing(&scratch, "rest.mkv", 200, Options::default());
    published(&mut rig, MEMORIES as u64);
    assert_eq!(rig.frame(), Some(0));
    assert_eq!(decoders(&scratch, "rest.mkv"), 1);
    // Put to rest: the process ends and every memory is released.
    rig.screen.show(false, None);
    rig.screen.rest();
    rig.settle();
    rig.screen.frame(rig.now());
    assert_eq!((decoders(&scratch, "rest.mkv"), rig.screen.released), (0, MEMORIES), "no process and no memory for a stream at rest");
    // 2.5 s later it is shown again: a new decoder starts at the position, and its first frame
    // is the frame of that position, whole.
    rig.clock.advance(2_500 * MS as u64);
    rig.screen.show(true, None);
    rig.until("the frame of the position", |rig| rig.frame().is_some());
    assert_eq!(rig.screen.shown.last().map(|f| (f.pts, f.damage)), Some((2_500 * MS, [0, 0, 32, 18])));
    assert_eq!(frame_of(rig.screen.texel(0, 0), 200), Some(25));
    assert_eq!(decoders(&scratch, "rest.mkv"), 1, "a new decoder, started at the position");
    published(&mut rig, 2);
    assert_eq!(rig.step(98), None);
    assert_eq!(rig.step(2), Some(2_600 * MS));
}

#[test]
fn a_seek_shows_the_frame_of_the_position_exactly() {
    let scratch = Scratch::new("video-seek");
    let mut rig = playing(&scratch, "seek.mkv", 40, Options { paused: true, ..Options::default() });
    // Paused at its start: the first frame, and no other is decoded into memory.
    published(&mut rig, 1);
    assert_eq!(rig.frame(), Some(0));
    assert_eq!((rig.stats().published, rig.player.state()), (1, State::Paused));
    // Each position shows the frame that is on screen at that time: frame k from k / 10 s until
    // the next, whether the seek goes forwards or backwards, to a boundary or between two.
    let mut total = 1;
    for (to, frame) in [(1_230, 12), (1_200, 12), (1_299, 12), (1_300, 13), (50, 0), (3_999, 39), (0, 0)] {
        rig.player.seek(to * MS);
        total += 1;
        published(&mut rig, total);
        assert_eq!(rig.next(), Some(frame * 100 * MS), "seek to {to} ms");
        assert_eq!(frame_of(rig.screen.texel(3, 3), 40), Some(frame as u32), "seek to {to} ms");
        assert_eq!(rig.player.position(), to * MS);
    }
    // Playing from 0: the frames that follow keep their times.
    rig.player.play();
    published(&mut rig, total + 2);
    assert_eq!(rig.step(98), None);
    assert_eq!(rig.step(2), Some(100 * MS));
    assert_eq!(frame_of(rig.screen.texel(3, 3), 40), Some(1));
}

#[test]
fn frames_are_decoded_no_larger_than_asked_and_sound_is_reported() {
    let scratch = Scratch::new("video-size");
    let path = make_video(&scratch, "size.mkv", [64, 36], 10, 5, true);
    // Asked for at most 16 × 16: the picture keeps its shape inside it.
    let mut rig = Rig::open(Media::File(path), Options { max_size: [16, 16], paused: true, ..Options::default() });
    rig.screen.show(true, None);
    let info = rig.ready();
    assert_eq!((info.size, info.sound), ([16, 9], true));
    rig.frame();
    published(&mut rig, 1);
    assert_eq!(rig.next(), Some(0));
    assert_eq!(rig.screen.layout().map(|l| l.size()), Some([16, 9]));
    assert_eq!(frame_of(rig.screen.texel(8, 4), 5), Some(0), "a solid frame stays its colour when scaled");
}

#[test]
fn a_file_that_is_no_video_fails_in_a_state_a_tool_can_show() {
    let scratch = Scratch::new("video-fails");
    let mut rig = Rig::open(Media::File(scratch.path("missing.mkv")), Options::default());
    assert!(matches!(rig.failed(), Error::Open(_)), "{:?}", rig.events());
    let mut rig = Rig::open(Media::File(scratch.write("text.mkv", b"plain text, no picture")), Options::default());
    assert!(matches!(rig.failed(), Error::Open(_) | Error::Empty), "{:?}", rig.events());
    // A name that looks like an option or another protocol is still only a file name.
    let mut rig = Rig::open(Media::File(scratch.path("-version")), Options::default());
    assert!(matches!(rig.failed(), Error::Open(_)), "{:?}", rig.events());
    let mut rig = Rig::open(Media::File(PathBuf::from("http://127.0.0.1:9/never.mkv")), Options::default());
    assert!(matches!(rig.failed(), Error::Open(_)), "{:?}", rig.events());
}

#[test]
fn closing_a_video_ends_its_decoder() {
    let scratch = Scratch::new("video-close");
    let mut rig = playing(&scratch, "close.mkv", 40, Options::default());
    published(&mut rig, MEMORIES as u64);
    assert_eq!(decoders(&scratch, "close.mkv"), 1);
    let Rig { player, screen, .. } = rig;
    player.join();
    assert_eq!(decoders(&scratch, "close.mkv"), 0);
    assert!(screen.source.producer_gone());
}

#[test]
fn a_video_with_sound_runs_by_what_its_voice_has_played() {
    let scratch = Scratch::new("video-sound");
    let path = make_video(&scratch, "sound.mkv", [32, 18], 10, 20, true);
    // The test is the device: it takes each buffer when it says, and says when it is heard.
    let (mixer, mut device) = crate::audio::Mixer::new();
    let mut rig = Rig::open(Media::File(path), Options { sound: Some(mixer.clone()), ..Options::default() });
    rig.screen.show(true, None);
    assert!(rig.ready().sound);
    assert_eq!(rig.frame(), None);
    // Its first picture and its first sound come from two decoders. Until both are there it
    // stands at its start; then its voice plays, and the clock waits for the device.
    published(&mut rig, 1);
    rig.until("the first sound in the voice", |rig| {
        rig.settle();
        mixer.wanted()
    });
    assert_eq!((rig.player.position(), rig.frame()), (0, Some(0)));
    // Each buffer the test takes is 100 ms of sound: it waits for the decoder to have given it.
    let decoded = |rig: &mut Rig, frames: u64| rig.until("the sound decoder", |rig| rig.player.sound_written() >= frames);
    decoded(&mut rig, 4_800);
    let mut heard = vec![0.0f32; 4_800 * 2];
    let now = rig.now();
    device.render(&mut heard, now);
    assert!(heard.iter().any(|s| s.abs() > 0.01), "the tone is in the mix");
    rig.settle();
    assert_eq!(rig.player.position(), 0, "the first sample is heard now");
    // The next buffer is taken 100 ms later, and the device says it will be heard 30 ms after
    // that: the source is where its sound is heard, 30 ms behind what was taken.
    decoded(&mut rig, 9_600);
    rig.clock.advance(100 * MS as u64);
    let now = rig.now();
    device.render(&mut heard, now + 30 * MS as u64);
    assert_eq!(rig.player.position(), 70 * MS);
    rig.clock.advance(30 * MS as u64);
    published(&mut rig, 2);
    assert_eq!((rig.player.position(), rig.frame()), (100 * MS, Some(100 * MS)), "the second picture with the sound of its time");
    assert_eq!(frame_of(rig.screen.texel(0, 0), 20), Some(1));
    // Muted, the sound is still taken and the clock still runs by it.
    rig.player.set_muted(true);
    rig.settle();
    decoded(&mut rig, 14_400);
    rig.clock.advance(70 * MS as u64);
    let now = rig.now();
    device.render(&mut heard, now);
    assert!(heard.iter().all(|s| *s == 0.0), "unheard");
    assert_eq!(rig.player.position(), 200 * MS);
    // Paused, nothing is taken and the source stands, whatever the device does.
    rig.player.pause();
    rig.settle();
    let stood = rig.player.position();
    assert!(!mixer.wanted(), "a paused source does not keep the device open");
    rig.clock.advance(500 * MS as u64);
    let now = rig.now();
    device.render(&mut heard, now);
    assert_eq!(rig.player.position(), stood);
    // A seek while paused: the sound of the old position is never heard, and the source runs
    // from the new one when its picture and its sound are there.
    rig.player.set_muted(false);
    rig.player.seek(1_000 * MS);
    rig.player.play();
    rig.settle();
    assert_eq!(rig.player.position(), 1_000 * MS);
    rig.until("the sound of the new position", |rig| {
        rig.settle();
        rig.frame();
        mixer.wanted()
    });
    let now = rig.now();
    device.render(&mut heard, now);
    rig.settle();
    assert_eq!(rig.player.position(), 1_000 * MS);
    rig.next();
    assert_eq!(frame_of(rig.screen.texel(0, 0), 20), Some(10), "the picture of the new position");
    rig.clock.advance(50 * MS as u64);
    assert_eq!(rig.player.position(), 1_050 * MS);
    assert!(rig.events().iter().all(|e| !matches!(e, Event::SoundFailed(_))), "{:?}", rig.events());
}

#[test]
fn sound_alone_plays_without_a_picture_and_a_new_consumer_gets_the_picture_of_the_position() {
    let scratch = Scratch::new("video-attach");
    // Sound alone: a tone, no picture.
    let tone = scratch.path("tone.flac");
    let ffmpeg = crate::process::tool("ffmpeg").expect("ffmpeg in the development shell");
    assert!(Command::new(ffmpeg).args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=1"]).arg(&tone).status().expect("ffmpeg runs").success());
    // Without a mixer there is nothing of it to play.
    let mut rig = Rig::open(Media::File(tone.clone()), Options::default());
    assert_eq!(rig.failed(), Error::Empty);
    let (mixer, mut device) = crate::audio::Mixer::new();
    let mut rig = Rig::open(Media::File(tone), Options { sound: Some(mixer.clone()), ..Options::default() });
    let info = rig.ready();
    assert_eq!((info.size, info.sound), ([0, 0], true));
    rig.until("the sound in the voice", |rig| {
        rig.settle();
        mixer.wanted()
    });
    let mut heard = vec![0.0f32; 480 * 2];
    let now = rig.now();
    device.render(&mut heard, now);
    rig.clock.advance(10 * MS as u64);
    assert_eq!((rig.player.position(), rig.player.state()), (10 * MS, State::Playing));
    // A video whose picture is shown by a new consumer: it starts whole, at the position.
    let mut rig = playing(&scratch, "attach.mkv", 20, Options { paused: true, position: 500 * MS, ..Options::default() });
    published(&mut rig, 1);
    assert_eq!(rig.next(), Some(500 * MS));
    rig.screen = Screen::new(rig.player.stream()).expect("a screen");
    rig.screen.show(true, None);
    rig.settle();
    assert_eq!(rig.frame(), None, "the new consumer sees the layout and grants memory");
    rig.until("the picture again", |rig| rig.frame().is_some());
    assert_eq!(frame_of(rig.screen.texel(0, 0), 20), Some(5));
}

/// One step of a playing video: the decoder's frame `k` is waited for (the screen takes what the
/// producer sends meanwhile, as the Stage does between its frames), then time moves on by a
/// frame and the screen presents. Returns the time of the frame latched.
fn play_frame(rig: &mut Rig, k: u64, real: Duration) -> Option<MediaNs> {
    rig.until("the decoder's frame", |rig| {
        rig.frame();
        rig.stats().published > k || rig.player.state() == State::Failed
    });
    assert_ne!(rig.player.state(), State::Failed, "{:?}", rig.events());
    std::thread::sleep(real);
    rig.step(100)
}

#[test]
fn a_change_of_size_while_playing_changes_over_between_two_frames_with_no_frame_late_or_repeated() {
    let scratch = Scratch::new("video-size");
    let path = make_video(&scratch, "size.mkv", [320, 180], 10, 40, false);
    let mut rig = Rig::open(Media::File(path), Options::default());
    rig.screen.show(true, None);
    assert_eq!(rig.ready().size, [320, 180]);
    assert_eq!(rig.frame(), None);
    published(&mut rig, 1);
    assert_eq!(rig.frame(), Some(0));
    let mut sizes = vec![rig.screen.layout().map(|l| l.size())];
    for k in 1..24u64 {
        if k == 5 {
            // The box it is shown in becomes 80 × 45: it needs frames of 96 × 54.
            rig.screen.show(true, Some([80, 45]));
            assert_eq!(rig.screen.sent(), Some([96, 54]));
        }
        // A few real milliseconds a frame: the second decoder is another process starting up.
        assert_eq!(play_frame(&mut rig, k, Duration::from_millis(60)), Some(k as i64 * 100 * MS), "frame {k} at its time");
        assert_eq!(frame_of(rig.screen.texel(0, 0), 40), Some(k as u32), "the picture is frame {k}");
        assert!(decoders(&scratch, "size.mkv") <= 2, "never more than one extra decoder");
        if sizes.last() != Some(&rig.screen.layout().map(|l| l.size())) {
            sizes.push(rig.screen.layout().map(|l| l.size()));
        }
    }
    // Every frame was shown once, at its time, across the change; the layout changed once.
    assert_eq!(sizes, vec![Some([320, 180]), Some([96, 54])]);
    let shown: Vec<MediaNs> = rig.screen.shown.iter().map(|s| s.pts).collect();
    assert_eq!(shown, (0..24).map(|k| k * 100 * MS).collect::<Vec<_>>());
    assert_eq!((rig.stats().late, rig.stats().stale), (0, 0));
    rig.until("the decoder of the old size to be gone", |_| decoders(&scratch, "size.mkv") == 1);
}

#[test]
fn a_change_of_size_given_up_leaves_one_decoder_and_a_standing_source_is_decoded_again_at_its_size() {
    let scratch = Scratch::new("video-size-again");
    let path = make_video(&scratch, "again.mkv", [320, 180], 10, 60, false);
    let mut rig = Rig::open(Media::File(path), Options::default());
    rig.screen.show(true, None);
    rig.ready();
    assert_eq!(rig.frame(), None);
    published(&mut rig, 1);
    assert_eq!(rig.frame(), Some(0));
    for k in 1..4u64 {
        assert_eq!(play_frame(&mut rig, k, Duration::ZERO), Some(k as i64 * 100 * MS));
    }
    // The size changes, changes again before the first change is done, and comes back to the
    // size in use: at most one extra decoder at any moment, none at the end, and the frames go
    // on as they were.
    for drawn in [Some([80, 45]), Some([160, 90]), None] {
        rig.screen.show(true, drawn);
        rig.settle();
        assert!(decoders(&scratch, "again.mkv") <= 2, "{drawn:?}");
    }
    rig.until("the extra decoder to be gone", |_| decoders(&scratch, "again.mkv") == 1);
    for k in 4..8u64 {
        assert_eq!(play_frame(&mut rig, k, Duration::ZERO), Some(k as i64 * 100 * MS));
    }
    assert_eq!((rig.screen.layout().map(|l| l.size()), rig.stats().late), (Some([320, 180]), 0));
    // Paused, no frames flow: a new size starts the decoder again where the source stands. The
    // picture shown stays until the frame of the new size is there, and is then that frame.
    rig.player.pause();
    rig.settle();
    let stood = rig.player.position();
    rig.screen.show(true, Some([80, 45]));
    rig.until("the picture at the new size", |rig| {
        rig.frame();
        rig.screen.layout().map(|l| l.size()) == Some([96, 54])
    });
    assert_eq!(rig.player.position(), stood);
    assert_eq!(frame_of(rig.screen.texel(0, 0), 60), Some((stood / (100 * MS)) as u32), "the same picture, smaller");
    rig.until("one decoder", |_| decoders(&scratch, "again.mkv") <= 1);
}
