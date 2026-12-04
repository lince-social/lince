//! Measures what a source costs while it plays (slice 1): the media thread's CPU per frame, the
//! external decoder's CPU, the memory held, and the frames passed over, with the Stage's side
//! played by `exchange::double::Screen` at 60 frames a second in real time.
//!
//! ```text
//! cargo run -p lince-av --profile fast --features measure --example measure
//! ```
//!
//! Media is made here: GIFs by the `gif` encoder, videos by the dev shell's `ffmpeg` from its
//! test pattern, into the directory given as the first argument (default: the system's
//! temporary directory). Nothing is played through an audio device and no network is used.
//!
//! The screen copies each frame's damaged rectangle into plain memory on this thread, which the
//! Stage does on the GPU; that cost is this thread's and is not counted. A media thread's CPU is
//! read from `/proc/self/task/<tid>/schedstat`, a decoder's from `/proc/<pid>/schedstat`.

use lince_av::exchange::double::Screen;
use lince_av::{Event, Media, Options, Player, State};
use lince_wire::time::now_ns;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The display's period: 60 Hz.
const PERIOD_NS: u64 = 16_666_667;

/// Nanoseconds a task has run (`schedstat`'s first field).
fn run_ns(path: &Path) -> Option<u64> {
    std::fs::read_to_string(path)
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// The CPU time of this process's threads whose name starts with `prefix`.
fn thread_cpu_ns(prefix: &str) -> u64 {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return 0;
    };
    tasks
        .flatten()
        .filter(|t| {
            std::fs::read_to_string(t.path().join("comm")).is_ok_and(|c| c.starts_with(prefix))
        })
        .filter_map(|t| run_ns(&t.path().join("schedstat")))
        .sum()
}

/// This process's children named `name`: (pid, CPU ns, resident KiB).
fn children(name: &str) -> Vec<(u32, u64, u64)> {
    let me = std::process::id();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().parse::<u32>().ok())
        .filter_map(|pid| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            let (head, tail) = stat.rsplit_once(')')?;
            let comm = head.split_once('(')?.1;
            let ppid: u32 = tail.split_whitespace().nth(1)?.parse().ok()?;
            (comm == name && ppid == me).then_some(())?;
            let cpu = std::fs::read_dir(format!("/proc/{pid}/task")).map_or(0, |tasks| {
                tasks
                    .flatten()
                    .filter_map(|t| run_ns(&t.path().join("schedstat")))
                    .sum()
            });
            let rss = std::fs::read_to_string(format!("/proc/{pid}/status"))
                .ok()
                .and_then(|s| {
                    s.lines()
                        .find_map(|l| l.strip_prefix("VmRSS:"))
                        .and_then(|v| {
                            v.split_whitespace()
                                .next()
                                .and_then(|n| n.parse::<u64>().ok())
                        })
                })
                .unwrap_or(0);
            Some((pid, cpu, rss))
        })
        .collect()
}

/// A GIF of `frames` frames of `size`, `delay_cs` hundredths of a second each. `whole`: every
/// frame replaces the picture with bands that move (what a recorded clip does); otherwise the
/// first frame is whole and the others change a 64 × 64 square (what a small animation does).
fn make_gif(path: &Path, size: [u16; 2], frames: u16, delay_cs: u16, whole: bool) {
    let palette: Vec<u8> = (0..=255u8)
        .flat_map(|i| [i, i.wrapping_mul(3), 255 - i])
        .collect();
    let file = std::fs::File::create(path).expect("a GIF file");
    let mut encoder = gif::Encoder::new(std::io::BufWriter::new(file), size[0], size[1], &palette)
        .expect("a GIF header");
    let (w, h) = (usize::from(size[0]), usize::from(size[1]));
    for k in 0..frames {
        let mut frame = if whole || k == 0 {
            let pixels: Vec<u8> = (0..w * h)
                .map(|i| {
                    (((i / w) / 4 + usize::from(k) * 3) as u8)
                        .wrapping_add(((i % w) / 16) as u8)
                        .wrapping_add(if i % 8 == 0 {
                            (i.wrapping_mul(2_654_435_761) >> 13) as u8 & 3
                        } else {
                            0
                        })
                })
                .collect();
            gif::Frame::from_indexed_pixels(size[0], size[1], pixels, None)
        } else {
            let side = 64.min(size[0]).min(size[1]);
            let pixels = vec![(k * 7 % 256) as u8; usize::from(side) * usize::from(side)];
            let mut f = gif::Frame::from_indexed_pixels(side, side, pixels, None);
            (f.left, f.top) = (
                (k * 13) % (size[0] - side + 1),
                (k * 7) % (size[1] - side + 1),
            );
            f
        };
        frame.delay = delay_cs;
        encoder.write_frame(&frame).expect("a frame");
    }
}

/// A video of `seconds` s of FFmpeg's test pattern at `size` and `rate`, as H.264 with a tone.
fn make_video(path: &Path, size: [u32; 2], rate: u32, seconds: u32) {
    let ffmpeg = lince_av::process::tool("ffmpeg").expect("ffmpeg in the development shell");
    let status = Command::new(ffmpeg)
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
        ])
        .arg(format!("testsrc2=size={}x{}:rate={rate}", size[0], size[1]))
        .args([
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
        ])
        .arg(seconds.to_string())
        .args([
            "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-g", "60", "-c:a",
            "aac", "-b:a", "96k",
        ])
        .arg(path)
        .status()
        .expect("ffmpeg runs");
    assert!(status.success(), "the measured video was made");
}

struct Result {
    name: String,
    seconds: f64,
    latched: u64,
    late: u64,
    published: u64,
    /// The media thread's CPU over the run.
    thread_ns: u64,
    /// The decoder process's CPU over the run and its resident memory at the end.
    decoder_ns: u64,
    decoder_rss_kib: u64,
    frame_bytes: usize,
    /// Presented frames at which a new picture was shown later than a period after its time.
    behind: u64,
    turns: u64,
}

/// Plays `media` for `seconds` in real time against a screen presenting at 60 Hz.
fn play(name: &str, media: Media, options: Options, seconds: f64, thread: &str) -> Result {
    let events: Arc<Mutex<Vec<Event>>> = Arc::default();
    let sink = events.clone();
    let (mut player, source) = Player::open(
        media,
        options,
        Box::new(move |e| sink.lock().expect("events").push(e)),
    )
    .expect("a media thread");
    let mut screen = Screen::new(source).expect("a screen");
    screen.show(true, None);
    let opened = Instant::now();
    while screen.frame(now_ns()).is_none() {
        assert!(
            opened.elapsed() < Duration::from_secs(30),
            "{name}: no first frame: {:?}",
            events.lock().expect("events")
        );
        assert_ne!(
            player.state(),
            State::Failed,
            "{name}: {:?}",
            events.lock().expect("events")
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let start = Instant::now();
    let (thread0, turns0) = (thread_cpu_ns(thread), player.turns());
    let decoder0: u64 = children("ffmpeg").iter().map(|c| c.1).sum();
    let mut behind = 0;
    let mut next = now_ns() + PERIOD_NS;
    let mut decoder_rss_kib = 0;
    let mut decoder_last = decoder0;
    while start.elapsed().as_secs_f64() < seconds && player.state() != State::Ended {
        let now = now_ns();
        if now < next {
            std::thread::sleep(Duration::from_nanos(next - now));
        }
        let t_present = next + PERIOD_NS;
        if let Some(pts) = screen.frame(t_present)
            && player.clock().at(t_present) - pts > PERIOD_NS as i64 + 2_000_000
        {
            behind += 1;
        }
        next += PERIOD_NS;
        if let Some(c) = children("ffmpeg").first() {
            (decoder_last, decoder_rss_kib) = (c.1.max(decoder_last), c.2.max(decoder_rss_kib));
        }
    }
    let seconds = start.elapsed().as_secs_f64();
    let stats = screen.source.stats();
    let result = Result {
        name: name.to_owned(),
        seconds,
        latched: stats.latched,
        late: stats.late,
        published: stats.published,
        thread_ns: thread_cpu_ns(thread).saturating_sub(thread0),
        decoder_ns: decoder_last.saturating_sub(decoder0),
        decoder_rss_kib,
        frame_bytes: screen.layout().map_or(0, |l| l.bytes()),
        behind,
        turns: player.turns() - turns0,
    };
    player.pause();
    player.join();
    result
}

/// A hidden source: how many turns its thread takes and how much CPU it uses over `seconds`.
fn hidden(name: &str, media: Media, seconds: f64, thread: &str) -> (u64, u64) {
    let (mut player, source) =
        Player::open(media, Options::default(), Box::new(|_| {})).expect("a media thread");
    let mut screen = Screen::new(source).expect("a screen");
    screen.show(true, None);
    let opened = Instant::now();
    while screen.frame(now_ns()).is_none() {
        assert!(
            opened.elapsed() < Duration::from_secs(30),
            "{name}: no first frame"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    screen.show(false, None);
    assert!(player.settle(Duration::from_secs(10)));
    std::thread::sleep(Duration::from_millis(700));
    let (cpu0, turns0) = (thread_cpu_ns(thread), player.turns());
    let decoder0: u64 = children("ffmpeg").iter().map(|c| c.1).sum();
    std::thread::sleep(Duration::from_secs_f64(seconds));
    let decoder: u64 = children("ffmpeg").iter().map(|c| c.1).sum();
    let out = (
        player.turns() - turns0,
        thread_cpu_ns(thread).saturating_sub(cpu0) + decoder.saturating_sub(decoder0),
    );
    player.join();
    out
}

fn main() {
    let dir: PathBuf = std::env::args().nth(1).map_or_else(
        || std::env::temp_dir().join(format!("lince-av-measure-{}", std::process::id())),
        PathBuf::from,
    );
    std::fs::create_dir_all(&dir).expect("a directory for the media");
    let seconds: f64 = std::env::var("MEASURE_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(6.0);
    let mut results = Vec::new();

    for (name, size, whole) in [
        ("gif 480x270 whole frames", [480u16, 270u16], true),
        ("gif 480x270 small changes", [480, 270], false),
        ("gif 1280x720 whole frames", [1280, 720], true),
        ("gif 1920x1080 whole frames", [1920, 1080], true),
        ("gif 1920x1080 small changes", [1920, 1080], false),
    ] {
        let path = dir.join(format!("{}.gif", name.replace(' ', "-")));
        let mut frames = ((seconds * 25.0) as u16 + 25).min(600);
        make_gif(&path, size, frames, 4, whole);
        let len = std::fs::metadata(&path).map_or(0, |m| m.len());
        if len > 30 << 20 {
            frames = (u64::from(frames) * (30 << 20) / len) as u16;
            make_gif(&path, size, frames, 4, whole);
        }
        results.push(play(
            name,
            Media::Gif(path),
            Options::default(),
            seconds,
            "av-gif",
        ));
    }

    let sources = [
        ("640x360 at 24", [640u32, 360u32], 24u32),
        ("1280x720 at 30", [1280, 720], 30),
        ("1920x1080 at 30", [1920, 1080], 30),
        ("1920x1080 at 60", [1920, 1080], 60),
    ];
    for (name, size, rate) in sources {
        let path = dir.join(format!("{}.mp4", name.replace(' ', "-")));
        make_video(&path, size, rate, seconds as u32 + 2);
        results.push(play(
            &format!("video {name}"),
            Media::File(path.clone()),
            Options::default(),
            seconds,
            "av-video",
        ));
        if size == [1920, 1080] && rate == 30 {
            results.push(play(
                "video 1920x1080 at 30, decoded at 640x360",
                Media::File(path),
                Options {
                    max_size: [640, 360],
                    ..Options::default()
                },
                seconds,
                "av-video",
            ));
        }
    }

    println!(
        "{:<44} {:>6} {:>7} {:>5} {:>6} {:>10} {:>9} {:>11} {:>9} {:>9} {:>8}",
        "source",
        "shown",
        "passed",
        "late",
        "turns",
        "thread ms",
        "ms/frame",
        "decoder ms",
        "ms/frame",
        "rss MiB",
        "mem MiB"
    );
    for r in &results {
        let frames = r.published.max(1) as f64;
        println!(
            "{:<44} {:>6} {:>7} {:>5} {:>6} {:>10.1} {:>9.3} {:>11.1} {:>9.3} {:>9.1} {:>8.1}",
            r.name,
            r.latched,
            r.late,
            r.behind,
            r.turns,
            r.thread_ns as f64 / 1e6,
            r.thread_ns as f64 / 1e6 / frames,
            r.decoder_ns as f64 / 1e6,
            r.decoder_ns as f64 / 1e6 / frames,
            r.decoder_rss_kib as f64 / 1024.0,
            (r.frame_bytes * lince_av::exchange::MEMORIES) as f64 / (1 << 20) as f64,
        );
        println!(
            "    {:.2} s; media thread {:.2} % of a core, decoder {:.2} %",
            r.seconds,
            r.thread_ns as f64 / 1e7 / r.seconds,
            r.decoder_ns as f64 / 1e7 / r.seconds
        );
    }

    let gif = dir.join("gif-480x270-whole-frames.gif");
    let (turns, cpu) = hidden("hidden gif", Media::Gif(gif), 3.0, "av-gif");
    println!(
        "hidden gif, 3 s: {turns} turns, {:.3} ms of CPU",
        cpu as f64 / 1e6
    );
    let video = dir.join("1280x720-at-30.mp4");
    let (turns, cpu) = hidden("hidden video", Media::File(video), 3.0, "av-video");
    println!(
        "hidden video, 3 s: {turns} turns, {:.3} ms of CPU (thread and decoder)",
        cpu as f64 / 1e6
    );
    if std::env::args().nth(1).is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
}
