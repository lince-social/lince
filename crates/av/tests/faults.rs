//! External decoders that are missing, stuck or crashing (main's rule: such a decoder ends the
//! stream in an error state a component can show, never a hang), and the environment hook.
//!
//! The decoders here are small scripts named with `process::set_tool`, which is one setting for
//! the whole process: this file is its own test program, and its tests take turns.

use lince_av::exchange::double::Screen;
use lince_av::{Error, Event, Media, Options, Player, State, process};
use lince_wire::time::now_ns;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One test at a time: the tools are the process's.
static TURN: Mutex<()> = Mutex::new(());

/// What `ffprobe` says of a 4 × 2 picture at 10 frames a second, one second long.
const PROBE: &str = "printf 'streams_stream_0_codec_type=\"video\"\\nstreams_stream_0_width=4\\nstreams_stream_0_height=2\\nstreams_stream_0_avg_frame_rate=\"10/1\"\\nformat_duration=\"1.000000\"\\n'";
/// One frame of that picture: 32 bytes.
const FRAME: &str = "printf '%032d' 0";

struct Tools {
    dir: PathBuf,
}

impl Tools {
    /// Scripts in a directory of their own, named as the decoder's programs.
    fn new(name: &str, ffprobe: &str, ffmpeg: &str) -> Tools {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("faults-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory");
        for (tool, body) in [("ffprobe", ffprobe), ("ffmpeg", ffmpeg)] {
            let path = dir.join(format!("{tool}-{name}"));
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("a script");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("executable");
            process::set_tool(tool, path);
        }
        Tools { dir }
    }

    fn input(&self) -> PathBuf {
        let path = self.dir.join("input.bin");
        std::fs::write(&path, b"whatever").expect("an input file");
        path
    }
}

impl Drop for Tools {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Programs still running one of whose arguments is exactly `argument` (a script's path).
fn running(argument: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return 0;
    };
    let wanted = argument.as_os_str().as_encoded_bytes();
    entries
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .bytes()
                .all(|b| b.is_ascii_digit())
        })
        .filter(|e| {
            std::fs::read(e.path().join("cmdline"))
                .is_ok_and(|c| c.split(|&b| b == 0).any(|arg| arg == wanted))
        })
        .count()
}

struct Played {
    player: Player,
    screen: Screen,
    events: Arc<Mutex<Vec<Event>>>,
}

fn play(input: PathBuf, options: Options) -> Played {
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let (player, source) = Player::open(
        Media::File(input),
        options,
        Box::new(move |e| sink.lock().expect("events").push(e)),
    )
    .expect("a media thread");
    let mut screen = Screen::new(source).expect("a screen");
    screen.show(true, None);
    Played {
        player,
        screen,
        events,
    }
}

impl Played {
    /// Presents frames until the source fails or ends; panics if it does neither.
    fn outcome(&mut self) -> Event {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            self.screen.frame(now_ns());
            let last = self
                .events
                .lock()
                .expect("events")
                .iter()
                .rev()
                .find(|e| matches!(e, Event::Failed(_) | Event::State(State::Ended)))
                .cloned();
            if let Some(event) = last {
                return event;
            }
            assert!(
                Instant::now() < deadline,
                "the source neither failed nor ended: {:?}",
                self.events.lock().expect("events")
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

#[test]
fn a_missing_decoder_is_an_error_with_the_products_words() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let tools = Tools::new("missing", PROBE, FRAME);
    process::set_tool("ffprobe", tools.dir.join("no-such-program"));
    let mut played = play(tools.input(), Options::default());
    let Event::Failed(error) = played.outcome() else {
        panic!("it must fail");
    };
    assert!(matches!(error, Error::NoDecoder(_)), "{error:?}");
    assert!(
        error
            .to_string()
            .starts_with("FFmpeg is required for standard video: "),
        "{error}"
    );
    assert_eq!(played.player.state(), State::Failed);
    played.player.join();
}

#[test]
fn a_decoder_that_answers_nothing_fails_the_source_and_is_ended() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let tools = Tools::new("stuck", PROBE, "exec sleep 600");
    let started = Instant::now();
    let mut played = play(
        tools.input(),
        Options {
            stuck_after: 300_000_000,
            ..Options::default()
        },
    );
    assert_eq!(played.outcome(), Event::Failed(Error::Stuck));
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "it gives up after its patience, not later: {:?}",
        started.elapsed()
    );
    assert_eq!(played.player.state(), State::Failed);
    played.player.play();
    assert!(played.player.settle(Duration::from_secs(20)));
    played.player.join();
    assert_eq!(
        running(&tools.dir.join("ffmpeg-stuck")),
        0,
        "the stuck decoder was ended"
    );
}

#[test]
fn a_decoder_behind_a_wrapper_script_is_ended_with_it() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let tools = Tools::new("wrapped", PROBE, "sleep 599 & wait");
    let script = tools.dir.join("ffmpeg-wrapped");
    let mut played = play(
        tools.input(),
        Options {
            stuck_after: 300_000_000,
            ..Options::default()
        },
    );
    assert_eq!(played.outcome(), Event::Failed(Error::Stuck));
    played.player.join();
    assert_eq!(running(&script), 0, "the wrapper was ended");
    let sleepers = || {
        std::fs::read_dir("/proc").map_or(0, |entries| {
            entries
                .flatten()
                .filter(|e| {
                    std::fs::read(e.path().join("cmdline")).is_ok_and(|c| c == b"sleep\x00599\x00")
                })
                .count()
        })
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while sleepers() > 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(sleepers(), 0, "and what it started");
}

#[test]
fn a_probe_that_answers_nothing_fails_the_source() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let tools = Tools::new("mute", "exec sleep 600", FRAME);
    let mut played = play(
        tools.input(),
        Options {
            stuck_after: 300_000_000,
            ..Options::default()
        },
    );
    assert_eq!(played.outcome(), Event::Failed(Error::Stuck));
    played.player.join();
    assert_eq!(running(&tools.dir.join("ffprobe-mute")), 0);
}

#[test]
fn a_decoder_that_crashes_fails_the_source_with_its_last_words() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let tools = Tools::new(
        "refuses",
        PROBE,
        "echo 'first line' >&2; echo 'moov atom not found' >&2; exit 1",
    );
    let mut played = play(tools.input(), Options::default());
    assert_eq!(
        played.outcome(),
        Event::Failed(Error::Decoder("moov atom not found".into()))
    );
    played.player.join();
    drop(tools);
    let tools = Tools::new(
        "crashes",
        PROBE,
        &format!("{FRAME}; {FRAME}; echo 'boom' >&2; exit 3"),
    );
    let mut played = play(tools.input(), Options::default());
    assert_eq!(
        played.outcome(),
        Event::Failed(Error::Decoder("boom".into()))
    );
    assert_eq!(played.screen.source.stats().published, 2);
    assert_eq!(played.player.state(), State::Failed);
    played.player.join();
}

#[test]
fn a_decoder_that_ends_early_and_well_is_the_end_of_the_media() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let tools = Tools::new("short", PROBE, &format!("{FRAME}; {FRAME}; {FRAME}"));
    let mut played = play(tools.input(), Options::default());
    assert_eq!(played.outcome(), Event::State(State::Ended));
    assert_eq!(played.screen.source.stats().published, 3);
    assert_eq!(played.player.duration(), Some(1_000_000_000));
    played.player.join();
}

#[test]
fn a_probe_that_fails_is_a_file_that_cannot_be_opened() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let tools = Tools::new(
        "unreadable",
        "echo 'input.bin: Invalid data found when processing input' >&2; exit 1",
        FRAME,
    );
    let mut played = play(tools.input(), Options::default());
    assert_eq!(
        played.outcome(),
        Event::Failed(Error::Open(
            "input.bin: Invalid data found when processing input".into()
        ))
    );
    played.player.join();
}

#[test]
fn every_decoder_gets_the_environment_the_program_decides() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    assert!(process::set_command_hook(|command| {
        command.env("LINCE_AV_TEST_ADDED", "1").env_remove("HOME");
    }));
    assert!(!process::set_command_hook(|_| {}), "set once");
    let probe = "W=4; [ \"$LINCE_AV_TEST_ADDED\" = 1 ] && W=$((W + 2)); [ -z \"$HOME\" ] && W=$((W + 8)); printf 'streams_stream_0_codec_type=\"video\"\\nstreams_stream_0_width=%s\\nstreams_stream_0_height=2\\nstreams_stream_0_avg_frame_rate=\"10/1\"\\n' \"$W\"";
    let tools = Tools::new("env", probe, "exit 0");
    assert!(
        std::env::var_os("HOME").is_some(),
        "this test needs a HOME to remove"
    );
    let played = play(
        tools.input(),
        Options {
            paused: true,
            ..Options::default()
        },
    );
    let deadline = Instant::now() + Duration::from_secs(60);
    let size = loop {
        let ready = played
            .events
            .lock()
            .expect("events")
            .iter()
            .find_map(|e| match e {
                Event::Ready(info) => Some(info.size),
                _ => None,
            });
        if let Some(size) = ready {
            break size;
        }
        assert!(Instant::now() < deadline, "the probe answers");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(size, [14, 2], "the variable was added and HOME removed");
    played.player.join();
}
