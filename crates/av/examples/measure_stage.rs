//! Measures what a playing source costs the Stage (slice 2): the Stage thread's CPU and
//! wake-ups per video frame, the compose time of the frames that show it, the frames late, the
//! GPU's time, and that a hidden or paused source costs nothing.
//!
//! The real Stage runs on the headless host of the Vulkan device (the GPU, or lavapipe when the
//! environment selects it): one output of 1920 × 1080 at 60 Hz, one item that shows the stream
//! one texel a pixel. The source is real: a GIF, or a video through the dev shell's `ffmpeg`.
//!
//! ```text
//! cargo run -p lince-av --profile fast --features measure --example measure_stage
//! ```
//!
//! CPU times come from `/proc/self/task/<tid>/schedstat` (the threads named `stage`, `av-gif`,
//! `av-video`), a decoder's from its process; the Stage's wake-ups are its voluntary context
//! switches. Nothing is played through an audio device and no network is used.

use lince_av::{Event, Media, Options, Player, State};
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::{DeviceStage, spawn_headless};
use lince_stage::scene::types::{Kind, Prim, premul_rgba8};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::StageConfig;
use lince_stage::stage::media::StreamProbe;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_wire::gpu::{ArenaRange, NONE, chunk_flags, slots};
use lince_wire::{ChunkPatch, ItemUpdate, PropPatch, Rect, ShellRequest, Txn};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SLOT: u32 = slots::SURFACE;
const OUTPUT: [u32; 2] = [1920, 1080];

/// Tasks of this process whose name starts with `prefix`: their directories under `/proc`.
fn tasks(prefix: &str) -> Vec<PathBuf> {
    std::fs::read_dir("/proc/self/task").map_or_else(
        |_| Vec::new(),
        |t| {
            t.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    std::fs::read_to_string(p.join("comm")).is_ok_and(|c| c.starts_with(prefix))
                })
                .collect()
        },
    )
}

/// Nanoseconds the tasks named `prefix` have run.
fn cpu_ns(prefix: &str) -> u64 {
    tasks(prefix)
        .iter()
        .filter_map(|p| {
            std::fs::read_to_string(p.join("schedstat"))
                .ok()?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()
        })
        .sum()
}

/// Voluntary context switches of the tasks named `prefix`: the times they slept and were woken.
fn sleeps(prefix: &str) -> u64 {
    tasks(prefix)
        .iter()
        .filter_map(|p| {
            std::fs::read_to_string(p.join("status"))
                .ok()?
                .lines()
                .find_map(|l| {
                    l.strip_prefix("voluntary_ctxt_switches:")?
                        .trim()
                        .parse::<u64>()
                        .ok()
                })
        })
        .sum()
}

/// The CPU time of this process's children named `ffmpeg`, all their threads.
fn decoder_ns() -> u64 {
    let me = std::process::id();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().parse::<u32>().ok())
        .filter_map(|pid| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            let (head, tail) = stat.rsplit_once(')')?;
            (head.split_once('(')?.1 == "ffmpeg"
                && tail.split_whitespace().nth(1)?.parse::<u32>().ok()? == me)
                .then_some(())?;
            let tasks = std::fs::read_dir(format!("/proc/{pid}/task")).ok()?;
            Some(
                tasks
                    .flatten()
                    .filter_map(|t| {
                        std::fs::read_to_string(t.path().join("schedstat"))
                            .ok()?
                            .split_whitespace()
                            .next()?
                            .parse::<u64>()
                            .ok()
                    })
                    .sum::<u64>(),
            )
        })
        .sum()
}

fn make_gif(path: &Path, size: [u16; 2], frames: u16, whole: bool) {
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
                    (((i / w) / 4 + usize::from(k) * 3) as u8).wrapping_add(((i % w) / 16) as u8)
                })
                .collect();
            gif::Frame::from_indexed_pixels(size[0], size[1], pixels, None)
        } else {
            let mut f =
                gif::Frame::from_indexed_pixels(64, 64, vec![(k * 7 % 256) as u8; 64 * 64], None);
            (f.left, f.top) = ((k * 13) % (size[0] - 63), (k * 7) % (size[1] - 63));
            f
        };
        frame.delay = 4;
        encoder.write_frame(&frame).expect("a frame");
    }
}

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
        .arg("-t")
        .arg(seconds.to_string())
        .args([
            "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-g", "60",
        ])
        .arg(path)
        .status()
        .expect("ffmpeg runs");
    assert!(status.success(), "the measured video was made");
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Playing,
    /// The canvas is panned until the item is off the output.
    Hidden,
    Paused,
}

fn probe(stage: &mut DeviceStage) -> Option<StreamProbe> {
    let (tx, rx) = std::sync::mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::StreamProbe {
        slot: SLOT,
        reply: tx,
    }));
    rx.recv_timeout(Duration::from_secs(30)).ok().flatten()
}

fn quantile(v: &mut [u32], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_unstable();
    f64::from(v[((v.len() - 1) as f64 * p).round() as usize])
}

/// Plays `media` in an item of `size` for `seconds` and prints what it cost. `None`: no device.
fn run(
    name: &str,
    media: Media,
    size: [u32; 2],
    seconds: f64,
    mode: Mode,
    thread: &str,
) -> Option<()> {
    let (stage_ends, mut ends, _dynamics_ends) = lince_wire::channels().expect("the rings");
    let outputs = vec![HeadlessOutput {
        name: "M".into(),
        width: OUTPUT[0],
        height: OUTPUT[1],
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let half = [size[0] as f32 * 0.5, size[1] as f32 * 0.5, 0.0];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, move |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [0.0, 0.0], 1.0);
        stage
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                half,
                premul_rgba8(20, 20, 30, 255),
                Authority::Authored,
            )
            .expect("an item")
    });
    let (mut stage, grants, item) = match started {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{name}: no Stage on a device: {e}");
            return None;
        }
    };
    let events: Arc<Mutex<Vec<Event>>> = Arc::default();
    let sink = events.clone();
    let (mut player, source) = Player::open(
        media,
        Options {
            max_size: size,
            ..Options::default()
        },
        Box::new(move |e| sink.lock().expect("events").push(e)),
    )
    .expect("a media thread");
    let node = slots::INNER;
    let (w, h) = (size[0] as f32, size[1] as f32);
    let prims = [Prim::surface(
        Kind::Image,
        [0.0, 0.0, w, h],
        SLOT,
        0xFFFF_FFFF,
        0,
        node,
        0,
    )];
    let mut block = grants.block;
    block.write(0, &prims).expect("the chunk");
    let upd = ItemUpdate {
        item,
        chunks: vec![ChunkPatch::Insert {
            at: 0,
            range: ArenaRange {
                block: grants.block_index,
                first: 0,
                count: 1,
            },
            bounds: Rect::from_xywh(0.0, 0.0, w, h),
            flags: chunk_flags::HAS_IMAGE,
            glyph_uses: None,
        }],
        props: vec![PropPatch::Add {
            slot: node,
            parent: NONE,
            xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            flags: 0,
            opacity: 1.0,
        }],
        size_serial: 1,
        ..Default::default()
    };
    ends.txn_tx.send(Box::new(Txn {
        items: vec![upd],
        shell: vec![ShellRequest::Stream { slot: SLOT, source }],
        turn: 1,
        ..Default::default()
    }));
    ends.txn_tx.flush();
    let opened = Instant::now();
    while probe(&mut stage).is_none_or(|p| p.latched == 0) {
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
        std::thread::sleep(Duration::from_millis(2));
    }
    match mode {
        Mode::Playing => {}
        Mode::Hidden => {
            stage.send(StageCtl::Camera {
                view: 0,
                centre: [50_000.0, 0.0],
                zoom: 1.0,
            });
            while probe(&mut stage).is_none_or(|p| p.shown_on != 0) {
                std::thread::sleep(Duration::from_millis(2));
            }
            std::thread::sleep(Duration::from_millis(700));
        }
        Mode::Paused => {
            player.pause();
            std::thread::sleep(Duration::from_millis(300));
        }
    }
    let latched0 = probe(&mut stage).map_or(0, |p| p.latched);
    if mode != Mode::Playing {
        std::thread::sleep(Duration::from_millis(100));
    }
    let frames0 = stage.status.frames[0].load(Ordering::Relaxed);
    let (stage0, sleeps0, thread0, decoder0) = (
        cpu_ns("stage"),
        sleeps("stage"),
        cpu_ns(thread),
        decoder_ns(),
    );
    let start = Instant::now();
    std::thread::sleep(Duration::from_secs_f64(seconds));
    let elapsed = start.elapsed().as_secs_f64();
    let (stage_cpu, stage_sleeps, thread_cpu, decoder_cpu) = (
        cpu_ns("stage") - stage0,
        sleeps("stage") - sleeps0,
        cpu_ns(thread).saturating_sub(thread0),
        decoder_ns().saturating_sub(decoder0),
    );
    let frames = stage.status.frames[0].load(Ordering::Relaxed) - frames0;
    let end = probe(&mut stage);
    let latched = end.map_or(0, |p| p.latched) - latched0;
    let bytes = stage.status.stream_bytes.load(Ordering::Relaxed);
    player.pause();
    player.join();
    let report = stage.stop().expect("the Stage's report");
    let recs = &report.frames[0];
    let window = &recs[recs.len().saturating_sub(frames as usize)..];
    let mut compose: Vec<u32> = window.iter().map(|r| r.cpu_ns).collect();
    let mut gpu: Vec<u32> = window
        .iter()
        .map(|r| r.gpu_total_ns)
        .filter(|&g| g > 0)
        .collect();
    let late = window.iter().filter(|r| r.late).count();
    let consecutive = window.windows(2).filter(|w| w[0].late && w[1].late).count();
    let per = |ns: u64| {
        if latched == 0 {
            0.0
        } else {
            ns as f64 / 1e6 / latched as f64
        }
    };
    println!(
        "{name:<34} {latched:>5} {frames:>6} {late:>4} {consecutive:>4} {:>8.3} {:>8.3} {:>8.3} {:>8.3} {:>7.2} {:>8.3} {:>8.3} {:>7.2} {:>7.1}",
        quantile(&mut compose, 0.5) / 1e6,
        quantile(&mut compose, 0.99) / 1e6,
        quantile(&mut gpu, 0.5) / 1e6,
        per(stage_cpu),
        if latched == 0 {
            0.0
        } else {
            stage_sleeps as f64 / latched as f64
        },
        per(thread_cpu),
        per(decoder_cpu),
        stage_cpu as f64 / 1e7 / elapsed,
        bytes as f64 / (1 << 20) as f64,
    );
    if latched == 0 {
        println!(
            "    over {elapsed:.1} s: the Stage {:.3} ms of CPU and {stage_sleeps} wake-ups, the media thread {:.3} ms, the decoder {:.3} ms",
            stage_cpu as f64 / 1e6,
            thread_cpu as f64 / 1e6,
            decoder_cpu as f64 / 1e6
        );
    }
    assert_eq!(
        report.counters.frames_skipped, 0,
        "{name}: no frame was given up"
    );
    Some(())
}

fn main() {
    let dir: PathBuf = std::env::args().nth(1).map_or_else(
        || std::env::temp_dir().join(format!("lince-av-measure-stage-{}", std::process::id())),
        PathBuf::from,
    );
    std::fs::create_dir_all(&dir).expect("a directory for the media");
    let seconds: f64 = std::env::var("MEASURE_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(6.0);
    let frames = ((seconds * 25.0) as u16 + 60).min(600);
    let small = dir.join("small.gif");
    make_gif(&small, [480, 270], frames, false);
    let whole = dir.join("whole.gif");
    make_gif(&whole, [480, 270], frames, true);
    let v360 = dir.join("360.mp4");
    make_video(&v360, [640, 360], 24, seconds as u32 + 4);
    let v720 = dir.join("720.mp4");
    make_video(&v720, [1280, 720], 30, seconds as u32 + 4);
    let v1080 = dir.join("1080.mp4");
    make_video(&v1080, [1920, 1080], 30, seconds as u32 + 4);
    let v60 = dir.join("360-60.mp4");
    make_video(&v60, [640, 360], 60, seconds as u32 + 4);

    println!(
        "{:<34} {:>5} {:>6} {:>4} {:>4} {:>8} {:>8} {:>8} {:>8} {:>7} {:>8} {:>8} {:>7} {:>7}",
        "source",
        "video",
        "frames",
        "late",
        "2late",
        "comp p50",
        "comp p99",
        "gpu p50",
        "stage/f",
        "wakes/f",
        "media/f",
        "ffmpeg/f",
        "stage %",
        "mem MiB"
    );
    let runs: [(&str, Media, [u32; 2], Mode, &str); 9] = [
        (
            "gif 480x270, a 64x64 change",
            Media::Gif(small.clone()),
            [480, 270],
            Mode::Playing,
            "av-gif",
        ),
        (
            "gif 480x270, whole frames",
            Media::Gif(whole),
            [480, 270],
            Mode::Playing,
            "av-gif",
        ),
        (
            "video 640x360 at 24",
            Media::File(v360.clone()),
            [640, 360],
            Mode::Playing,
            "av-video",
        ),
        (
            "video 640x360 at 60",
            Media::File(v60),
            [640, 360],
            Mode::Playing,
            "av-video",
        ),
        (
            "video 1280x720 at 30",
            Media::File(v720),
            [1280, 720],
            Mode::Playing,
            "av-video",
        ),
        (
            "video 1920x1080 at 30",
            Media::File(v1080),
            [1920, 1080],
            Mode::Playing,
            "av-video",
        ),
        (
            "video 640x360 at 24, hidden",
            Media::File(v360.clone()),
            [640, 360],
            Mode::Hidden,
            "av-video",
        ),
        (
            "video 640x360 at 24, paused",
            Media::File(v360),
            [640, 360],
            Mode::Paused,
            "av-video",
        ),
        (
            "gif 480x270, hidden",
            Media::Gif(small),
            [480, 270],
            Mode::Hidden,
            "av-gif",
        ),
    ];
    for (name, media, size, mode, thread) in runs {
        if run(name, media, size, seconds, mode, thread).is_none() {
            break;
        }
    }
    if std::env::args().nth(1).is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
}
