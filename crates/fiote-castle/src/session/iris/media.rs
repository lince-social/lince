use super::{ui::*, *};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{
    AnimationDecoder, DynamicImage, ImageFormat, codecs::gif::GifDecoder, imageops::FilterType,
};
use std::{
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
};

const LIMIT: usize = 2 * 1024 * 1024;
#[derive(Default)]
struct Capture {
    cancelled: bool,
    child: Option<Child>,
}
type Process = Arc<Mutex<Capture>>;
type Pixels = Arc<[u8]>;
type Frames = Vec<(Pixels, u64)>;

#[derive(Default)]
pub(super) struct Source {
    path: Option<PathBuf>,
    duration: f64,
    from: f64,
    to: f64,
    bytes: Option<Pixels>,
    camera: bool,
    still: bool,
    busy: bool,
    start: u64,
    process: Process,
}
impl Source {
    pub(super) fn stop(&mut self) {
        if let Ok(mut lock) = self.process.lock() {
            lock.cancelled = true;
            if let Some(child) = lock.child.as_mut() {
                let _ = child.kill();
            }
        }
        self.process = Process::default();
        self.busy = false;
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        self.stop()
    }
}

fn decode(bytes: &[u8], edge: u32, play: bool) -> Result<Frames, String> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    reader.limits(limits.clone());
    let scale = |image: DynamicImage| -> Pixels {
        image
            .resize_to_fill(edge, edge, FilterType::Triangle)
            .into_rgba8()
            .into_raw()
            .into()
    };
    if play && reader.format() == Some(ImageFormat::Gif) {
        use image::ImageDecoder;
        let mut gif = GifDecoder::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        gif.set_limits(limits).map_err(|e| e.to_string())?;
        let (x, y) = gif.dimensions();
        let max = (32_000_000 / (edge * edge * 4))
            .min(64_000_000 / (x * y).max(1))
            .clamp(1, 240);
        let mut frames = vec![];
        for frame in gif.into_frames().take(max as usize) {
            let frame = frame.map_err(|e| e.to_string())?;
            let (a, b) = frame.delay().numer_denom_ms();
            frames.push((
                scale(DynamicImage::ImageRgba8(frame.into_buffer())),
                u64::from((a / b.max(1)).clamp(40, 10000)) * 1000000,
            ));
        }
        if frames.is_empty() {
            return Err("No frames in this GIF.".into());
        }
        Ok(frames)
    } else {
        Ok(vec![(
            scale(reader.decode().map_err(|e| e.to_string())?),
            0,
        )])
    }
}
pub(super) fn show(w: &mut World, parent: NodeIdx, side: f32, bytes: Pixels, play: bool) {
    let size = (side * 2.).clamp(48., 320.) as u32;
    let (node, key) = portraits::canvas(w, parent, side, size as usize, side / 2.);
    let active = Rc::new(Cell::new(true));
    let alive = active.clone();
    w.on_cleanup(move |_| alive.set(false));
    fn frame(
        w: &mut World,
        active: Rc<Cell<bool>>,
        node: NodeIdx,
        key: ImageKey,
        size: u32,
        list: Rc<Frames>,
        i: usize,
    ) {
        if !active.get() {
            return;
        }
        let visible = i == 0 || portraits::visible(w, node);
        let (pixels, delay) = &list[i];
        if visible {
            w.set_image_pixels(key, [size; 2], pixels.clone())
        }
        if list.len() > 1 {
            let next = if visible { (i + 1) % list.len() } else { i };
            w.after(if visible { *delay } else { 500000000 }, move |w| {
                frame(w, active, node, key, size, list, next)
            });
        }
    }
    w.job(
        move || decode(&bytes, size, play),
        move |w, res| {
            if let Ok(list) = res {
                frame(w, active, node, key, size, Rc::new(list), 0)
            }
        },
    );
}

fn source(path: PathBuf) -> Result<Source, String> {
    let mut file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
    let mut head = [0; 32];
    let n = file.read(&mut head).map_err(|e| e.to_string())?;
    if let Ok(format) = image::guess_format(&head[..n]) {
        let mut bytes = head[..n].to_vec();
        file.take(32 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 32 * 1024 * 1024 {
            return Err("Picture exceeds 32 MB.".into());
        }
        let frames = decode(&bytes, 512, false)?;
        if format == ImageFormat::Gif && bytes.len() <= LIMIT {
            let mut s = Source::default();
            s.bytes = Some(bytes.into());
            return Ok(s);
        }
        if format != ImageFormat::Gif {
            let mut dest = vec![];
            use image::ImageEncoder;
            image::codecs::png::PngEncoder::new(&mut dest)
                .write_image(&frames[0].0, 512, 512, image::ExtendedColorType::Rgba8)
                .map_err(|e| e.to_string())?;
            let mut s = Source::default();
            s.bytes = Some(dest.into());
            return Ok(s);
        }
    }
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(&path)
        .output()
        .map_err(|_| "Video import requires FFmpeg.")?;
    let duration = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|d| d.is_finite() && *d > 0.)
        .ok_or("Unsupported image or video. Select another file.")?;
    let mut s = Source::default();
    s.duration = duration;
    s.path = Some(path);
    s.to = duration.min(4.);
    Ok(s)
}
fn convert(
    input: Option<&Path>,
    start: f64,
    duration: f64,
    still: bool,
    process: Process,
) -> Result<Pixels, String> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-v",
        "error",
        "-hide_banner",
        "-filter_threads",
        "1",
        "-threads",
        "2",
    ]);
    if let Some(path) = input {
        cmd.args([
            "-nostdin",
            "-protocol_whitelist",
            "file,pipe",
            "-ss",
            &start.to_string(),
            "-i",
        ])
        .arg(path);
    } else {
        #[cfg(target_os = "linux")]
        cmd.args(["-f", "v4l2", "-i", "/dev/video0"]);
        #[cfg(target_os = "macos")]
        cmd.args(["-f", "avfoundation", "-i", "0:none"]);
        #[cfg(target_os = "windows")]
        {
            let list = Command::new("ffmpeg")
                .args([
                    "-hide_banner",
                    "-list_devices",
                    "true",
                    "-f",
                    "dshow",
                    "-i",
                    "dummy",
                ])
                .output()
                .map_err(|_| "Capture requires FFmpeg.")?;
            let devices = String::from_utf8_lossy(&list.stderr);
            let device = devices
                .lines()
                .find(|line| line.contains("(video)"))
                .and_then(|line| line.split('"').nth(1))
                .ok_or("No video device detected.")?;
            cmd.args(["-f", "dshow", "-i", &format!("video={device}")]);
        }
    }
    cmd.args(["-an", "-sn", "-dn"]);
    if still {
        cmd.args([
            "-frames:v",
            "1",
            "-vf",
            "scale=512:512:force_original_aspect_ratio=increase,crop=512:512",
            "-c:v",
            "png",
            "-f",
            "image2pipe",
        ]);
    } else {
        cmd.args([
            "-t",
            &duration.to_string(),
            "-vf",
            "fps=10,scale=176:176:force_original_aspect_ratio=increase,crop=176:176",
            "-loop",
            "0",
            "-f",
            "gif",
        ]);
    }
    let mut lock = process.lock().map_err(|_| "Capture stopped.")?;
    if lock.cancelled {
        return Err("Cancelled".into());
    }
    let mut child = cmd
        .arg("pipe:1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Capture requires FFmpeg.")?;
    let pipe = child.stdout.take().unwrap();
    lock.child = Some(child);
    drop(lock);
    let mut bytes = vec![];
    let read = pipe.take((LIMIT + 1) as u64).read_to_end(&mut bytes);
    let mut child = process.lock().unwrap().child.take().unwrap();
    if read.is_err() || bytes.len() > LIMIT {
        let _ = child.kill();
    }
    let success = child.wait().is_ok_and(|s| s.success());
    if bytes.len() > LIMIT {
        return Err("Choose a shorter clip to keep the GIF under 2 MB.".into());
    }
    if !success || bytes.is_empty() {
        return Err(if input.is_some() {
            "Could not convert this clip. Try a different interval or file."
        } else {
            "No camera frames. Check the device and camera permission, then retry."
        }
        .into());
    }
    decode(&bytes, 64, false)?;
    Ok(bytes.into())
}
impl Studio {
    pub(super) fn file(self: &Rc<Self>, w: &mut World, key: &str) {
        let studio = self.clone();
        let serial = self.serial.get();
        self.message(w, "Reading picture…");
        request(
            w,
            self.item,
            Request::Media(key.to_owned()),
            move |w, response| {
                if !studio.active(w)
                    || studio.serial.get() != serial
                    || studio.state.borrow().route != Route::Menu
                {
                    return;
                }
                match response {
                    Ok(Response {
                        path: Some(path), ..
                    }) => {
                        w.job(
                            move || source(path),
                            move |w, r| {
                                if !studio.active(w)
                                    || studio.serial.get() != serial
                                    || studio.state.borrow().route != Route::Menu
                                {
                                    return;
                                }
                                match r {
                                    Ok(media) => {
                                        studio.state.borrow_mut().media = media;
                                        studio.navigate(w, Route::Review)
                                    }
                                    Err(err) => studio.message(w, err),
                                }
                            },
                        );
                    }
                    Err(err) => studio.message(w, err),
                    _ => studio.message(w, "File is unavailable."),
                }
            },
        );
    }
    fn progress(self: &Rc<Self>, w: &mut World, job: Process) {
        let e = self.state.borrow();
        if !self.active(w) || !e.media.busy || !Arc::ptr_eq(&job, &e.media.process) {
            return;
        }
        let elapsed = (w.now_ns.saturating_sub(e.media.start)) as f64 / 1e9;
        if elapsed > 30. {
            let mut lock = job.lock().unwrap();
            lock.cancelled = true;
            if let Some(child) = lock.child.as_mut() {
                let _ = child.kill();
            }
            return;
        }
        self.message(
            w,
            format!(
                "{}  ·  {elapsed:.1} s",
                if e.media.camera {
                    "Capturing"
                } else {
                    "Converting GIF"
                }
            ),
        );
        drop(e);
        let studio = self.clone();
        w.after(200000000, move |w| studio.progress(w, job));
    }
    fn capture(self: &Rc<Self>, w: &mut World, from: f64, to: f64, still: bool) {
        let mut e = self.state.borrow_mut();
        let camera = e.route == Route::Camera;
        let m = &mut e.media;
        if m.busy {
            return;
        }
        if !camera
            && (!from.is_finite()
                || !to.is_finite()
                || from < 0.
                || to > m.duration + 0.0001
                || to <= from
                || to - from > 6.)
        {
            return self.message(w, "Choose up to six seconds within the video.");
        }
        m.start = w.now_ns;
        m.busy = true;
        m.still = still;
        m.from = from;
        m.to = to;
        m.camera = camera;
        let path = m.path.clone();
        let task = m.process.clone();
        let check = task.clone();
        drop(e);
        self.repaint(w);
        self.progress(w, task.clone());
        let studio = self.clone();
        w.job(
            move || convert(path.as_deref(), from, to - from, still, task),
            move |w, r| {
                let mut e = studio.state.borrow_mut();
                let m = &mut e.media;
                if !m.busy || !Arc::ptr_eq(&check, &m.process) {
                    return;
                }
                m.busy = false;
                m.process = Process::default();
                match r {
                    Ok(bytes) => {
                        m.bytes = Some(bytes);
                        drop(e);
                        studio.navigate(w, Route::Review)
                    }
                    Err(err) => {
                        drop(e);
                        studio.message(w, err);
                        studio.repaint(w)
                    }
                }
            },
        );
    }
    pub(super) fn media_page(self: &Rc<Self>, w: &mut World, p: NodeIdx, route: Route) {
        let e = self.state.borrow();
        let m = &e.media;
        if m.busy {
            if m.camera && !m.still {
                self.button(w, p, "Stop recording", |s, _| {
                    let e = s.state.borrow();
                    if let Some(child) = e.media.process.lock().unwrap().child.as_mut()
                        && let Some(input) = &mut child.stdin
                    {
                        let _ = input.write_all(b"q\n");
                    }
                });
            }
            self.button(w, p, "Cancel", |s, w| {
                s.state.borrow_mut().media.stop();
                s.message(w, "");
                s.repaint(w)
            });
            return;
        }
        if route == Route::Camera {
            hint(
                w,
                p,
                "The camera opens when you capture. Silent recordings last up to six seconds.",
            );
            let row = look::wrap_row(w, p);
            self.action(w, row, "Take picture", |s, w| s.capture(w, 0., 1., true));
            self.button(w, row, "Record GIF", |s, w| s.capture(w, 0., 6., false));
            return;
        }
        if m.path.is_some() {
            hint(
                w,
                p,
                &format!("Video · {:.3} s   ·   Choose up to six seconds", m.duration),
            );
            let a = look::field(w, p, "Start (seconds)", &m.from.to_string(), 16);
            let b = look::field(w, p, "End (seconds)", &m.to.to_string(), 16);
            self.button(w, p, "Preview clip", move |s, w| {
                if let (Ok(x), Ok(y)) = (
                    look::field_text(w, a).parse(),
                    look::field_text(w, b).parse(),
                ) {
                    s.capture(w, x, y, false)
                } else {
                    s.message(w, "Enter the start and end in seconds.")
                }
            });
        }
        if let Some(bytes) = m.bytes.clone() {
            show(w, p, 230., bytes.clone(), true);
            let row = look::wrap_row(w, p);
            if m.camera {
                self.button(w, row, "Retake", |s, w| {
                    s.state.borrow_mut().media = Source::default();
                    s.navigate(w, Route::Camera)
                });
            }
            self.action(w, row, "Use picture", move |s, w| {
                let id = s.state.borrow().actor.clone();
                s.send(
                    w,
                    Request::Upload {
                        owner: id,
                        bytes: STANDARD.encode(&bytes),
                    },
                )
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn square_and_looping_media() {
        let img = image::RgbaImage::from_pixel(80, 42, image::Rgba([4, 20, 130, 255]));
        let mut gif = vec![];
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif);
            for _ in 0..3 {
                encoder
                    .encode_frame(image::Frame::from_parts(
                        img.clone(),
                        0,
                        0,
                        image::Delay::from_numer_denom_ms(125, 1),
                    ))
                    .unwrap()
            }
        }
        let animated = decode(&gif, 32, true).unwrap();
        assert_eq!(animated.len(), 3);
        assert_eq!(animated[0].0.len(), 32 * 32 * 4);
        assert_eq!(animated[0].1, 120000000);
        assert_eq!(decode(&gif, 32, false).unwrap().len(), 1);
        assert!(decode(&[3, 4, 5], 32, true).is_err());
    }
    #[test]
    fn video_interval_is_trimmed_before_review() {
        if Command::new("ffmpeg")
            .arg("-version")
            .stdout(Stdio::null())
            .status()
            .is_err()
        {
            return;
        }
        let path = std::env::temp_dir().join(format!("xeno-{:016x}.mp4", fastrand::u64(..)));
        let result = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-threads",
                "1",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=256x144:rate=10:duration=3",
                "-c:v",
                "mpeg4",
                "-threads",
                "1",
                "-an",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(result.success());
        let src = source(path.clone()).unwrap();
        let bytes = convert(src.path.as_deref(), 0.6, 1.2, false, src.process.clone());
        let still = convert(src.path.as_deref(), 1., 1., true, src.process.clone());
        let mut stopped = Source::default();
        let cancelled = stopped.process.clone();
        stopped.stop();
        let aborted = convert(src.path.as_deref(), 0., 1., false, cancelled);
        std::fs::remove_file(path).unwrap();
        assert!(aborted.is_err());
        assert_eq!(
            image::load_from_memory(&still.unwrap()).unwrap().width(),
            512
        );
        assert!((src.duration - 3.).abs() < 0.1);
        let seq = decode(&bytes.unwrap(), 64, true).unwrap();
        assert!((11..=13).contains(&seq.len()));
    }
}
