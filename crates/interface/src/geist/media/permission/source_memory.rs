//! Prepare the files in the caller. Only the fresh child opens them through
//! the real owner grant and accounts for decoder, pipeline and allocator RSS.
//! The virtual sample clock exercises all windows without timing the CPU.
use super::{Request, Source, Spec};
use crate::geist::media::{AUDIO_RATE, Activation, WINDOW};
use image::{Delay, Frame, Rgba, RgbaImage, codecs::gif::GifEncoder};
use lince_wire::time::test_clock::{self, VirtualClock};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    env,
    fs::{self, File},
    io::BufWriter,
    os::unix::fs::DirBuilderExt,
    path::Path,
    process::Command,
    sync::{Arc, atomic::AtomicBool},
};

const GIF_FRAMES: u32 = 4;
const HOLD_MS: u32 = 100;
const WINDOWS: u32 = 24;
const WARM: usize = 4;
const OPENS: usize = 10;
const CHILD: &str =
    "geist::media::permission::source_memory::decode_and_drain_private_recording_child";

#[derive(Clone, Copy)]
struct Size {
    video: [u32; 2],
    photo: [u32; 2],
}

const SMALL: Size = Size {
    video: [64, 36],
    photo: [32, 32],
};
const FULL: Size = Size {
    video: [1920, 1080],
    photo: [1024, 1024],
};

impl Size {
    fn spec(self) -> Spec {
        Spec {
            source: Some("private-recording".into()),
            size: self.video,
            frames: WINDOWS,
            ..Spec::default()
        }
    }

    fn pixel(self, frame: u32, x: u32, y: u32) -> Rgba<u8> {
        let left = x < self.video[0] / 4;
        let upper = y < self.video[1] / 3;
        Rgba([
            25 + 43 * frame as u8,
            if left { 90 } else { 11 },
            if upper { 210 } else { 31 },
            255,
        ])
    }

    fn patch(self, x: u32, y: u32) -> Rgba<u8> {
        Rgba([
            245,
            if x < self.photo[0] / 2 { 11 } else { 121 },
            if y < self.photo[1] / 2 { 174 } else { 43 },
            255,
        ])
    }
}

fn sound(index: u32, sample: u32) -> [i16; 2] {
    let left = if matches!(index, 5 | 17) {
        32_000
    } else {
        1_000 + index as i16 * 30
    };
    [left, -1 - sample as i16]
}

fn digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn encoded(path: &Path) -> Value {
    let bytes = fs::read(path).unwrap();
    json!({"bytes":bytes.len(), "blake3":digest(&bytes)})
}

fn generate(dir: &Path, size: Size) -> Value {
    let gif = dir.join("clip.gif");
    let png = dir.join("photo.png");
    let wav = dir.join("tone.wav");
    let [width, height] = size.video;
    let [pw, ph] = size.photo;
    let mut expected = Vec::new();
    {
        let mut encoder = GifEncoder::new(BufWriter::new(File::create_new(&gif).unwrap()));
        for frame in 0..GIF_FRAMES {
            let input = RgbaImage::from_fn(width, height, |x, y| size.pixel(frame, x, y));
            encoder
                .encode_frame(Frame::from_parts(
                    input,
                    0,
                    0,
                    Delay::from_numer_denom_ms(HOLD_MS, 1),
                ))
                .unwrap();
            // The oracle is independent of file decoding and the processor.
            let output = RgbaImage::from_fn(width, height, |x, y| {
                if x < pw && y < ph {
                    size.patch(x, y)
                } else {
                    size.pixel(frame, width - x - 1, y)
                }
            });
            let hash = digest(output.as_raw());
            assert!(!expected.contains(&hash));
            expected.push(hash);
        }
    }
    RgbaImage::from_fn(pw, ph, |x, y| size.patch(x, y))
        .save(&png)
        .unwrap();
    let mut writer = hound::WavWriter::create(
        &wav,
        hound::WavSpec {
            channels: 2,
            sample_rate: AUDIO_RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for index in 0..WINDOWS {
        for sample in 0..WINDOW {
            for value in sound(index, sample) {
                writer.write_sample(value).unwrap();
            }
        }
    }
    writer.finalize().unwrap();

    // Freeze the real source layouts. Count every distinct GIF canvas once,
    // even though it contributes to six 60 Hz output windows on every open.
    let video = lince_av::gif::Gif::open(File::open(&gif).unwrap()).unwrap();
    let timeline = video.timeline();
    assert_eq!(timeline.size, size.video);
    assert_eq!(timeline.frames(), GIF_FRAMES as usize);
    for frame in 0..GIF_FRAMES {
        assert_eq!(
            timeline.end(frame as usize),
            i64::from((frame + 1) * HOLD_MS) * 1_000_000
        );
    }
    assert_eq!(image::image_dimensions(&png).unwrap(), (pw, ph));
    let audio = hound::WavReader::open(&wav).unwrap();
    assert_eq!(audio.duration(), WINDOW * WINDOWS);
    assert_eq!(audio.spec().channels, 2);
    assert_eq!(audio.spec().sample_rate, 48_000);
    assert_eq!(audio.spec().bits_per_sample, 16);
    let gif_bytes = width * height * 4 * GIF_FRAMES;
    let photo_bytes = pw * ph * 4;
    let pcm_bytes = audio.duration() * 2 * 2;
    json!({
        "gif_size":size.video, "gif_frames":timeline.frames(), "gif_frame_ms":HOLD_MS,
        "gif_decoded_bytes":gif_bytes, "photo_size":size.photo, "photo_decoded_bytes":photo_bytes,
        "audio_rate":AUDIO_RATE, "audio_frames":audio.duration(), "audio_channels":2,
        "audio_sample_bytes":2, "audio_decoded_bytes":pcm_bytes,
        "decoded_bytes":gif_bytes + photo_bytes + pcm_bytes,
        "encoded":{"gif":encoded(&gif),"png":encoded(&png),"wav":encoded(&wav)},
        "expected_video_blake3":expected,
    })
}

struct RestoreClock(Option<Arc<VirtualClock>>);

impl Drop for RestoreClock {
    fn drop(&mut self) {
        test_clock::install(self.0.take());
    }
}

#[derive(Serialize, Deserialize)]
struct Cycle {
    generation: u64,
    windows: u32,
    pulses: u64,
    pcm_frames: u32,
    verified_video_bytes: usize,
    video_blake3: Vec<String>,
    photo_blake3: String,
    reserved_bytes: usize,
    released: bool,
    open_kib: u64,
    closed_kib: u64,
    peak_kib: u64,
}

// A later VmHWM can be smaller than an earlier observed VmRSS. Keep
// both at every sample, including transient peaks between decoder calls.
fn observe(peak: &mut u64, rss: u64, hwm: u64) -> u64 {
    *peak = (*peak).max(rss).max(hwm);
    rss
}

fn resident(peak: &mut u64) -> u64 {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let kib = |key: &str| {
        let line = status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .unwrap();
        let mut fields = line.split_whitespace();
        let size = fields.next().unwrap().parse::<u64>().unwrap();
        assert_eq!(fields.next(), Some("kB"));
        assert!(size > 0);
        size
    };
    observe(peak, kib("VmRSS:"), kib("VmHWM:"))
}

async fn cycle(dir: &Path, size: Size, generation: u64, mut peak: Option<&mut u64>) -> Cycle {
    let spec = size.spec();
    let request = Request {
        spec: spec.clone(),
        until: lince_wire::now_ns() + 60_000_000_000,
        scores: false,
        playback: false,
        source: Source::Recorded {
            video: Some(dir.join("clip.gif")),
            sound: Some(dir.join("tone.wav")),
            worker: None,
        },
        photo: Some(dir.join("photo.png")),
        stop: Arc::new(AtomicBool::new(false)),
    };
    let grant = request.prepare().await.unwrap();
    assert!(grant.admits(&spec) && !grant.scores() && grant.sound.is_none());
    let clock = VirtualClock::new();
    let _restore = RestoreClock(test_clock::current());
    test_clock::install(Some(clock.clone()));
    let activation = Activation {
        generation,
        epoch: generation,
        calibration: 1,
        origin_ns: clock.now(),
    };
    let mut session = grant.open(&spec, activation).unwrap();
    let pipe = session.pipeline();
    assert_eq!(pipe.size(), size.video);
    let photo_blake3 = pipe.photo_revision().to_owned();
    let reserved_bytes = pipe.reserved_bytes();
    let mut sample = || peak.as_deref_mut().map_or(0, resident);
    let mut open_kib = sample();
    let mut video_blake3 = Vec::new();
    let mut pcm_frames = 0;
    let mut verified_video_bytes = 0;
    let mut pulses = 0;
    let mut released = false;
    for index in 0..WINDOWS {
        let interval = session.pipeline().interval(index).unwrap();
        clock.set(interval.end_ns);
        let result = session.next(index).unwrap();
        assert_eq!(result.index, index);
        assert_eq!(result.video.description().interval, interval);
        assert_eq!(result.private_audio.description().interval, interval);
        assert_eq!(result.video.description().generation, generation);
        assert_eq!(result.caption, index.to_string());
        assert_eq!(result.rising, matches!(index, 5 | 17));
        let peak = f64::from(sound(index, 0)[0]) / 32767.;
        assert!((result.score - peak).abs() < 1e-12);
        pulses += u64::from(result.rising);
        let preview = session.pipeline().preview().unwrap();
        assert!(preview.shares_storage(&result.video));
        let pixels = preview.bytes().unwrap();
        let [w, h] = size.video;
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        let hash = digest(pixels);
        let frame = (index / 6) as usize;
        if index % 6 == 0 {
            assert!(!video_blake3.contains(&hash));
            video_blake3.push(hash);
        } else {
            assert_eq!(hash, video_blake3[frame]);
        }
        verified_video_bytes += pixels.len();
        let pcm = result.private_audio.bytes().unwrap();
        assert_eq!(pcm.len(), WINDOW as usize * 4);
        for (i, pair) in pcm.chunks_exact(4).enumerate() {
            let [left, right] = sound(index, i as u32);
            assert_eq!(pair[..2], (left / 2).to_le_bytes());
            assert_eq!(pair[2..], (right / 2).to_le_bytes());
            pcm_frames += 1;
        }
        open_kib = open_kib.max(sample());
        if index + 1 == WINDOWS {
            let pipeline = session.pipeline();
            let stats = pipeline.stats();
            assert_eq!(stats.passes, u64::from(WINDOWS));
            assert_eq!(stats.gaps + stats.refused + stats.preview.skipped, 0);
            assert_eq!(stats.pulses, pulses);
            pipeline.revoke();
            assert!(!pipeline.active());
            assert!(preview.bytes().is_none() && result.video.bytes().is_none());
            assert!(result.private_audio.bytes().is_none());
            released = true;
        }
    }
    drop(session);
    let closed_kib = sample();
    let peak_kib = peak.map_or(0, |p| *p);
    Cycle {
        generation,
        windows: WINDOWS,
        pulses,
        pcm_frames,
        verified_video_bytes,
        video_blake3,
        photo_blake3,
        reserved_bytes,
        released,
        open_kib,
        closed_kib,
        peak_kib,
    }
}

fn check_cycle(cycle: &Cycle, source: &Value, size: Size) {
    assert_eq!(cycle.windows, 24);
    assert_eq!(cycle.pulses, 2);
    assert_eq!(cycle.pcm_frames, 19_200);
    assert_eq!(
        cycle.verified_video_bytes,
        (size.video[0] * size.video[1] * 4 * WINDOWS) as usize
    );
    assert_eq!(json!(cycle.video_blake3), source["expected_video_blake3"]);
    assert_eq!(source["encoded"]["png"]["blake3"], cycle.photo_blake3);
    assert_eq!(
        cycle.reserved_bytes,
        size.spec().reserved_rgba_bytes().unwrap()
            + size.photo[0] as usize * size.photo[1] as usize * 4
            + 6 * 3200
    );
    assert!(cycle.released);
}

#[tokio::test]
async fn recorded_media_checks_distinct_frames_patch_and_pcm() {
    let dir = tempfile::tempdir().unwrap();
    let source = generate(dir.path(), SMALL);
    assert_eq!(
        source["decoded_bytes"],
        4 * 64 * 36 * 4 + 32 * 32 * 4 + 19_200 * 4
    );
    for generation in 1..=2 {
        check_cycle(
            &cycle(dir.path(), SMALL, generation, None).await,
            &source,
            SMALL,
        );
    }
    assert!(plateau(100, 125));
    assert!(!plateau(100, 126));
}

#[test]
fn recorded_media_peak_preserves_open_samples_and_transient_high_water() {
    let mut peak = 0;
    assert_eq!(observe(&mut peak, 70_348, 70_296), 70_348);
    assert_eq!(observe(&mut peak, 40_340, 70_296), 40_340);
    assert_eq!(peak, 70_348);
    assert_eq!(observe(&mut peak, 71_088, 105_480), 71_088);
    assert_eq!(observe(&mut peak, 40_340, 71_088), 40_340);
    assert_eq!(peak, 105_480);
}

#[derive(Serialize, Deserialize)]
struct Readings {
    baseline_kib: u64,
    startup_peak_kib: u64,
    final_kib: u64,
    peak_kib: u64,
    cycles: Vec<Cycle>,
}

fn exclusive_output() -> std::path::PathBuf {
    assert!(
        !cfg!(debug_assertions),
        "Measure with the optimized Interface test program"
    );
    assert_eq!(env::var("LINCE_GEIST_EXCLUSIVE").as_deref(), Ok("1"));
    env::var_os("LINCE_GEIST_MEASUREMENT")
        .expect("Select a new evidence path")
        .into()
}

#[tokio::test]
#[ignore = "private child of the exclusive recorded media test"]
async fn decode_and_drain_private_recording_child() {
    let output = exclusive_output();
    let dir = env::current_dir().unwrap();
    assert_eq!(output, dir.join("readings.json"));
    assert_eq!(
        env::var_os("HOME").unwrap(),
        dir.join("HOME").into_os_string()
    );
    assert!(env::var_os("DISPLAY").is_none() && env::var_os("WAYLAND_DISPLAY").is_none());
    let mut cycles = Vec::with_capacity(OPENS);
    // Do not decode or preload any of the sources before sampling baseline.
    // Preserve the kernel high-water mark, including any startup overhang.
    let mut peak_kib = 0;
    let baseline_kib = resident(&mut peak_kib);
    let startup_peak_kib = peak_kib;
    for generation in 1..=OPENS {
        cycles.push(cycle(&dir, FULL, generation as u64, Some(&mut peak_kib)).await);
    }
    let final_kib = resident(&mut peak_kib);
    serde_json::to_writer(
        File::create_new(output).unwrap(),
        &Readings {
            baseline_kib,
            startup_peak_kib,
            final_kib,
            peak_kib,
            cycles,
        },
    )
    .unwrap();
}

fn plateau(warm: u64, later: u64) -> bool {
    warm > 0 && later > 0 && later * 4 <= warm * 5
}

#[test]
#[ignore = "requires the optimized test program and an isolated machine"]
fn isolated_recorded_media_memory() {
    let output = exclusive_output();
    let scratch = tempfile::tempdir().unwrap();
    let dir = scratch.path().canonicalize().unwrap();
    let source = generate(&dir, FULL);
    assert_eq!(source["decoded_bytes"], 37_448_704);
    let readings_path = dir.join("readings.json");
    let mut child = Command::new(env::current_exe().unwrap());
    child
        .current_dir(&dir)
        .env_clear()
        .args(["--test-threads=1", "--ignored", "--exact", CHILD])
        .env("LINCE_GEIST_EXCLUSIVE", "1")
        .env("LINCE_GEIST_MEASUREMENT", &readings_path);
    for name in [
        "HOME",
        "TMPDIR",
        "XDG_CONFIG_HOME",
        "XDG_STATE_HOME",
        "XDG_DATA_HOME",
        "XDG_RUNTIME_DIR",
        "XDG_CACHE_HOME",
    ] {
        let path = dir.join(name);
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        child.env(name, path);
    }
    for name in [
        "LD_LIBRARY_PATH",
        "NIX_LD",
        "NIX_LD_LIBRARY_PATH",
        "RUST_MIN_STACK",
    ] {
        if let Some(value) = env::var_os(name) {
            child.env(name, value);
        }
    }
    let run = child.output().unwrap();
    assert!(
        run.status.success(),
        "Recording process failed\n{}\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let samples: Readings = serde_json::from_reader(File::open(readings_path).unwrap()).unwrap();
    assert_eq!(samples.cycles.len(), OPENS);
    let mut previous = samples.startup_peak_kib;
    assert!(previous >= samples.baseline_kib);
    for (i, row) in samples.cycles.iter().enumerate() {
        check_cycle(row, &source, FULL);
        assert_eq!(row.generation, i as u64 + 1);
        assert!(row.open_kib > 0 && row.closed_kib > 0 && row.peak_kib > 0);
        assert!(row.peak_kib >= previous.max(row.open_kib).max(row.closed_kib));
        previous = row.peak_kib;
    }
    assert!(samples.peak_kib >= previous.max(samples.final_kib));
    let growth_bytes = (samples.peak_kib - samples.baseline_kib) * 1024;
    let limit_bytes = source["decoded_bytes"].as_u64().unwrap() * 4;
    let source_pass = growth_bytes <= limit_bytes;
    let application_pass = samples.peak_kib <= 8192 * 1024;
    let maxima = |rows: &[Cycle]| {
        (
            rows.iter().map(|r| r.open_kib).max().unwrap(),
            rows.iter().map(|r| r.closed_kib).max().unwrap(),
        )
    };
    let (warm_open, warm_closed) = maxima(&samples.cycles[..WARM]);
    let (late_open, late_closed) = maxima(&samples.cycles[WARM..]);
    let plateau_pass = plateau(warm_open, late_open) && plateau(warm_closed, late_closed);
    let budget_pass = source_pass && application_pass && plateau_pass;
    let report = json!({
        "version":1, "case":"recorded-media-memory", "exclusive":true,
        "scope":"Headless GIF, PNG and stereo PCM file input through private ordered delivery and preview leases",
        "clock":"Virtual 60 Hz sample clock. No CPU timing or physical display measurement.",
        "accounting":"Linux VmRSS before file acquisition through release after ten opens. Peak is the running maximum of every VmRSS and VmHWM sample. No worker process or GPU.",
        "worker_processes":0, "gpu_bytes":0,
        "source":source, "warm_opens":WARM,
        "baseline_kib":samples.baseline_kib, "startup_peak_kib":samples.startup_peak_kib,
        "peak_kib":samples.peak_kib, "final_kib":samples.final_kib,
        "growth_bytes":growth_bytes, "limit_bytes":limit_bytes,
        "cycles":samples.cycles, "source_pass":source_pass, "application_pass":application_pass,
        "plateau_pass":plateau_pass, "budget_pass":budget_pass,
    });
    serde_json::to_writer_pretty(File::create_new(output).unwrap(), &report).unwrap();
    assert!(
        budget_pass,
        "Review recorded media memory limits in the saved report"
    );
}
