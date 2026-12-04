//! Standard video through an external FFmpeg (`05l` §2: "Other video files and URLs are played
//! through an external FFmpeg, which must be installed", with a position from 0 to 86,400 s).
//!
//! ```text
//! open      ffprobe once: the picture's displayed size (rotation and pixel shape applied), its
//!           rate, the duration, whether there is sound. The largest size decoded is that size
//!           fitted into the largest frame asked for, never larger than the product's
//!           1920 × 1080; the size decoded is what the box it is shown in needs (MD-30).
//! seek(at)  a new ffmpeg whose first frame is the one shown at `at` (-ss before -i: exact),
//!           writing raw RGBx frames of that size at the picture's rate to a pipe. Its frame n
//!           is shown from (k + n) / rate, k being the frame shown at `at`.
//! resize    the box it is shown in changed. No frames flowing (paused, hidden, not started):
//!           the next seek decodes at the new size. Frames flowing: a second ffmpeg starts at
//!           the new size a few frames ahead; its first frame is read aside, and between two
//!           frames, when the pictures reach it, it takes over. Never more than one extra.
//! frame     the pipe read straight into the frame memory, without blocking: a frame that fits
//!           the pipe in one read, a larger one in pipefuls; frames that are already over are
//!           read and passed by.
//! release   the process ends (nothing shows the stream); the next frame starts a new one at
//!           the source's position.
//! ```
//!
//! While nothing reads the pipe, `ffmpeg` blocks on it and uses no CPU. The pictures and the
//! sound of one file are two processes, so the pictures can stop while the sound goes on.
//! DECISIONS.md MD-9.

use crate::error::Error;
use crate::exchange::{Layout, MediaNs, PixelFormat, needed_side};
use crate::player::Info;
use crate::process::{Child, tool};
use crate::source::{Aside, Engine, Resize, Step};
use lince_wire::time::Ns;
use std::ffi::OsString;
use std::io::Read;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The largest frame the product shows.
pub const MAX_SIZE: [u32; 2] = [1920, 1080];
/// The highest picture rate decoded: the displays' focus is 60 Hz, and more frames than the
/// display shows are decoded for nothing.
pub const MAX_RATE: u32 = 60;
/// The longest a position may be (the product's 86,400 s).
pub const MAX_POSITION: MediaNs = 86_400_000_000_000;
/// Behind by more than this, a new process started at the position is faster than reading
/// every frame in between.
const RESTART_GAP_NS: MediaNs = 2_000_000_000;

/// What to play.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Input {
    File(PathBuf),
    Url(Box<str>),
}

impl Input {
    /// The input as `ffmpeg` and `ffprobe` take it. A file is named through the `file:`
    /// protocol, so nothing in its name is read as another protocol or as an option.
    fn arg(&self) -> OsString {
        match self {
            Input::File(path) => {
                let mut arg = OsString::from("file:");
                arg.push(path);
                arg
            }
            Input::Url(url) => OsString::from(&**url),
        }
    }

    /// Options before the input: a file may reach only files; an address gives up after 10 s
    /// without data.
    fn guard(&self) -> &'static [&'static str] {
        match self {
            Input::File(_) => &["-protocol_whitelist", "file,crypto,data"],
            Input::Url(_) => &["-rw_timeout", "10000000"],
        }
    }
}

/// What `ffprobe` says about an input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Probe {
    /// The picture as displayed (rotation and pixel shape applied); `None`: no picture.
    pub size: Option<[u32; 2]>,
    /// The picture's rate as a fraction, at most [`MAX_RATE`].
    pub rate: [u32; 2],
    pub duration: Option<MediaNs>,
    pub sound: bool,
}

fn fraction(text: &str, separator: char) -> Option<[u32; 2]> {
    let (a, b) = text.split_once(separator)?;
    let (a, b) = (a.trim().parse::<u32>().ok()?, b.trim().parse::<u32>().ok()?);
    (a > 0 && b > 0).then_some([a, b])
}

fn seconds(text: &str) -> Option<MediaNs> {
    let s = text.trim().parse::<f64>().ok()?;
    (s.is_finite() && s > 0.0 && s < 1e7).then(|| (s * 1e9).round() as MediaNs)
}

/// Reads `ffprobe -of flat=s=_` output: the first picture stream and whether any stream is sound.
pub(crate) fn parse_probe(text: &str) -> Probe {
    #[derive(Default)]
    struct Stream {
        kind: String,
        size: [u32; 2],
        shape: Option<[u32; 2]>,
        avg: Option<[u32; 2]>,
        real: Option<[u32; 2]>,
        duration: Option<MediaNs>,
        rotation: i32,
    }
    let mut streams: Vec<(u32, Stream)> = Vec::new();
    let mut whole = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        if key == "format_duration" {
            whole = seconds(value);
            continue;
        }
        let Some(rest) = key.strip_prefix("streams_stream_") else {
            continue;
        };
        let Some((index, field)) = rest.split_once('_') else {
            continue;
        };
        let Ok(index) = index.parse::<u32>() else {
            continue;
        };
        let at = match streams.iter().position(|(i, _)| *i == index) {
            Some(at) => at,
            None => {
                streams.push((index, Stream::default()));
                streams.len() - 1
            }
        };
        let s = &mut streams[at].1;
        match field {
            "codec_type" => s.kind = value.to_owned(),
            "width" => s.size[0] = value.parse().unwrap_or(0),
            "height" => s.size[1] = value.parse().unwrap_or(0),
            "sample_aspect_ratio" => s.shape = fraction(value, ':'),
            "avg_frame_rate" => s.avg = fraction(value, '/'),
            "r_frame_rate" => s.real = fraction(value, '/'),
            "duration" => s.duration = seconds(value),
            f if f.ends_with("_rotation") => {
                s.rotation = value.parse::<f64>().map_or(0, |r| r.round() as i32)
            }
            _ => {}
        }
    }
    streams.sort_by_key(|(i, _)| *i);
    let sound = streams.iter().any(|(_, s)| s.kind == "audio");
    let picture = streams
        .iter()
        .map(|(_, s)| s)
        .find(|s| s.kind == "video" && s.size[0] > 0 && s.size[1] > 0);
    let size = picture.map(|s| {
        let [mut w, mut h] = s.size.map(u64::from);
        if let Some([a, b]) = s.shape {
            w = (w * u64::from(a) / u64::from(b)).max(1);
        }
        if s.rotation.rem_euclid(180) == 90 {
            std::mem::swap(&mut w, &mut h);
        }
        [
            w.min(u64::from(u32::MAX)) as u32,
            h.min(u64::from(u32::MAX)) as u32,
        ]
    });
    let mut rate = picture.and_then(|s| s.avg.or(s.real)).unwrap_or([25, 1]);
    if u64::from(rate[0]) > u64::from(MAX_RATE) * u64::from(rate[1]) {
        rate = [MAX_RATE, 1];
    }
    let duration = whole.or_else(|| streams.iter().filter_map(|(_, s)| s.duration).max());
    Probe {
        size,
        rate,
        duration,
        sound,
    }
}

/// `size` fitted into `limit` with its shape kept, never enlarged, each side at least 1.
pub(crate) fn fit(size: [u32; 2], limit: [u32; 2]) -> [u32; 2] {
    let [w, h] = size.map(|v| u64::from(v.max(1)));
    let [lw, lh] = limit.map(|v| u64::from(v.max(1)));
    if w <= lw && h <= lh {
        return [w as u32, h as u32];
    }
    if w * lh >= h * lw {
        [lw as u32, ((h * lw + w / 2) / w).clamp(1, lh) as u32]
    } else {
        [((w * lh + h / 2) / h).clamp(1, lw) as u32, lh as u32]
    }
}

/// Asks `ffprobe` about `input`, giving it `patience` to answer.
pub(crate) fn probe(input: &Input, patience: Duration) -> Result<Probe, Error> {
    let mut args: Vec<OsString> = ["-v", "error"].iter().map(OsString::from).collect();
    args.extend(input.guard().iter().map(OsString::from));
    args.extend(["-show_entries", "stream=index,codec_type,width,height,sample_aspect_ratio,avg_frame_rate,r_frame_rate,duration:stream_side_data=rotation:format=duration", "-of", "flat=s=_"].iter().map(OsString::from));
    args.push(input.arg());
    let child = Child::start(&tool("ffprobe")?, args)?;
    let text = child.read_all(256 << 10, Instant::now() + patience)?;
    Ok(parse_probe(&String::from_utf8_lossy(&text)))
}

/// A decoder at another size, started ahead of the pictures: it takes over between two frames.
struct Next {
    process: Child,
    layout: Layout,
    /// The index of the frame being read into `frame`.
    index: u64,
    frame: Vec<u8>,
    filled: usize,
    /// Since when it has been asked for that frame.
    since: Ns,
}

/// A file or an address played through `ffmpeg`: its pictures.
pub(crate) struct FfmpegEngine {
    input: Input,
    probe: Probe,
    /// The largest frames: the picture fitted into the caller's limit and the product's.
    full: [u32; 2],
    /// The layout of the frames the running decoder gives; the next decoder starts with it.
    layout: Layout,
    process: Option<Child>,
    /// The index of the running decoder's first frame, and the frames read whole since.
    first: u64,
    produced: u64,
    /// Bytes of the frame being read.
    filled: usize,
    next: Option<Next>,
    /// The first frame of a decoder that took over, read while it waited: handed out first.
    handover: Option<Vec<u8>>,
    /// How long a decoder asked for a frame may give nothing.
    patience: Ns,
}

impl std::fmt::Debug for FfmpegEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FfmpegEngine")
            .field("input", &self.input)
            .field("layout", &self.layout)
            .field("first", &self.first)
            .field("produced", &self.produced)
            .field("changing", &self.next.is_some())
            .finish_non_exhaustive()
    }
}

impl FfmpegEngine {
    /// The pictures of `input`, which `probe` describes; `None` when it has none. No decoder
    /// runs until a frame is wanted. `limit`: the largest frame to decode (the product's limit
    /// applies besides). `patience`: how long a decoder at another size may take to start.
    pub fn open(
        input: Input,
        probe: Probe,
        limit: [u32; 2],
        patience: Ns,
    ) -> Result<Option<FfmpegEngine>, Error> {
        let Some(size) = probe.size else {
            return Ok(None);
        };
        let full = fit(size, [limit[0].min(MAX_SIZE[0]), limit[1].min(MAX_SIZE[1])]);
        let layout = Layout::new(full[0], full[1], PixelFormat::Rgbx8)
            .ok_or(Error::TooLarge { limit: MAX_SIZE })?;
        Ok(Some(FfmpegEngine {
            input,
            probe,
            full,
            layout,
            process: None,
            first: 0,
            produced: 0,
            filled: 0,
            next: None,
            handover: None,
            patience,
        }))
    }

    /// When frame `n` of the running process begins.
    fn frame_time(&self, n: u64) -> MediaNs {
        self.time_of(self.first + n)
    }

    /// When frame `index` of the media begins.
    fn time_of(&self, index: u64) -> MediaNs {
        let [num, den] = self.probe.rate;
        (u128::from(index) * u128::from(den) * 1_000_000_000 / u128::from(num)) as MediaNs
    }

    /// The frames a box of `shown` device px needs: the picture at the step its longer side
    /// needs, never more than its largest; all of it when the box is not known.
    fn layout_for(&self, shown: Option<[u32; 2]>) -> Option<Layout> {
        let [w, h] = match shown {
            Some(shown) => {
                let side = needed_side(self.full, shown);
                fit(self.full, [side, side])
            }
            None => self.full,
        };
        Layout::new(w, h, PixelFormat::Rgbx8)
    }

    /// Starts a decoder whose first frame is frame `index` of the media, at `layout`.
    fn spawn(&self, index: u64, layout: Layout) -> Result<Child, Error> {
        let [w, h] = layout.size();
        let [num, den] = self.probe.rate;
        let from = (self.time_of(index)
            - (u128::from(den) * 500_000_000 / u128::from(num)) as MediaNs)
            .max(0);
        let heavy = u64::from(w) * u64::from(h) * u64::from(num) > 1280 * 720 * 31 * u64::from(den);
        let mut args: Vec<OsString> = [
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-max_alloc",
            "268435456",
            "-threads",
            if heavy { "2" } else { "1" },
        ]
        .iter()
        .map(OsString::from)
        .collect();
        args.extend(self.input.guard().iter().map(OsString::from));
        args.extend([
            "-ss".into(),
            format!(
                "{}.{:06}",
                from / 1_000_000_000,
                (from % 1_000_000_000) / 1_000
            )
            .into(),
            "-i".into(),
            self.input.arg(),
        ]);
        args.extend(
            ["-map", "0:v:0", "-an", "-sn", "-dn", "-vf"]
                .iter()
                .map(OsString::from),
        );
        args.push(format!("fps={num}/{den},scale={w}:{h}:flags=bilinear,setsar=1").into());
        args.extend(
            [
                "-pix_fmt",
                "rgb0",
                "-thread_queue_size",
                "1",
                "-avioflags",
                "direct",
                "-f",
                "rawvideo",
                "pipe:1",
            ]
            .iter()
            .map(OsString::from),
        );
        let child = Child::start(&tool("ffmpeg")?, args)?;
        let _ = rustix::pipe::fcntl_setpipe_size(
            &child.out,
            layout
                .bytes()
                .next_multiple_of(4096)
                .clamp(64 << 10, 1 << 20),
        );
        Ok(child)
    }

    /// Starts a decoder whose first frame is the one shown at `at`, at the layout in use. A
    /// change-over under way is given up.
    fn start_at(&mut self, at: MediaNs) -> Result<(), Error> {
        (self.process, self.next, self.handover) = (None, None, None);
        let at = at.clamp(0, MAX_POSITION);
        let [num, den] = self.probe.rate;
        let k = (at as u128 * u128::from(num) / (u128::from(den) * 1_000_000_000)) as u64;
        self.process = Some(self.spawn(k, self.layout)?);
        (self.first, self.produced, self.filled) = (k, 0, 0);
        Ok(())
    }

    /// The decoder's output ended.
    fn ended(&mut self) -> Result<Step, Error> {
        self.next = None;
        let Some(mut process) = self.process.take() else {
            return Ok(Step::End {
                at: self.frame_time(self.produced),
            });
        };
        if !process.finish() {
            return Err(Error::Decoder(
                process
                    .last_error()
                    .unwrap_or_else(|| "it ended with an error".into()),
            ));
        }
        if self.produced == 0 && self.first == 0 {
            return Err(Error::Empty);
        }
        let last = self.frame_time(self.produced);
        Ok(Step::End {
            at: self.probe.duration.map_or(last, |d| d.max(last)),
        })
    }

    /// Between two frames: a decoder at another size whose frame is in takes over when that
    /// frame is the one the running decoder gives next. `true`: it did, and the frames are of
    /// its layout from the next one on.
    fn change_over(&mut self) -> bool {
        let upcoming = self.first + self.produced;
        if !self
            .next
            .as_ref()
            .is_some_and(|n| n.filled == n.frame.len() && n.index == upcoming)
        {
            return false;
        }
        let Some(next) = self.next.take() else {
            return false;
        };
        self.process = Some(next.process);
        (self.layout, self.first, self.produced, self.filled) = (next.layout, next.index, 0, 0);
        self.handover = Some(next.frame);
        true
    }
}

impl Engine for FfmpegEngine {
    fn info(&self) -> Info {
        Info {
            size: self.full,
            duration: self.probe.duration,
            frames: None,
            rate: Some(self.probe.rate),
            sound: self.probe.sound,
        }
    }

    fn layout(&self) -> Layout {
        self.layout
    }

    fn sized(&self) -> bool {
        true
    }

    fn seek(&mut self, at: MediaNs) -> Result<(), Error> {
        self.start_at(at)
    }

    fn catch_up(&mut self, pos: MediaNs) -> Result<bool, Error> {
        if self.process.is_some() && self.frame_time(self.produced) + RESTART_GAP_NS > pos {
            return Ok(false);
        }
        self.start_at(pos)?;
        Ok(true)
    }

    fn resize(&mut self, shown: Option<[u32; 2]>, live: bool, now: Ns) -> Resize {
        let Some(want) = self.layout_for(shown) else {
            return Resize::Nothing;
        };
        if want == self.layout {
            self.next = None;
            return Resize::Nothing;
        }
        if !live || self.process.is_none() {
            (self.process, self.next, self.handover) = (None, None, None);
            self.layout = want;
            return Resize::Jump;
        }
        if self.next.as_ref().is_some_and(|n| n.layout == want) {
            return Resize::Nothing;
        }
        self.next = None;
        let [num, den] = self.probe.rate;
        let lead = (u64::from(num) * 3).div_ceil(u64::from(den) * 10).max(2);
        let index = self.first + self.produced + lead;
        if let Ok(process) = self.spawn(index, want) {
            self.next = Some(Next {
                process,
                layout: want,
                index,
                frame: vec![0; want.bytes()],
                filled: 0,
                since: now,
            });
        }
        Resize::Nothing
    }

    fn aside(&mut self, now: Ns) -> Aside {
        loop {
            let upcoming = self.first + self.produced;
            let Some(next) = self.next.as_mut() else {
                return Aside::Nothing;
            };
            if next.filled == next.frame.len() {
                if next.index >= upcoming {
                    return Aside::Nothing;
                }
                (next.index, next.filled, next.since) = (next.index + 1, 0, now);
            }
            match next.process.out.read(&mut next.frame[next.filled..]) {
                Ok(0) => {}
                Ok(n) => {
                    next.filled += n;
                    continue;
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    next.process.drain_errors();
                    if now.saturating_sub(next.since) < self.patience {
                        return if next.filled > 0 {
                            Aside::Soon
                        } else {
                            Aside::Wait
                        };
                    }
                }
                Err(_) => {}
            }
            self.next = None;
            return Aside::Nothing;
        }
    }

    fn frame(&mut self, mem: &mut [u8], pos: MediaNs, owed: bool) -> Result<Step, Error> {
        if self.filled == 0 && self.change_over() {
            return Ok(Step::Layout);
        }
        let need = self.layout.bytes();
        let Some(target) = mem.get_mut(..need) else {
            return Err(Error::Decode(
                "the frame memory is smaller than a frame".into(),
            ));
        };
        if let Some(first) = self.handover.take() {
            target.copy_from_slice(&first[..need]);
            self.produced = 1;
            if self.frame_time(1) > pos || owed {
                return Ok(Step::Frame {
                    pts: self.frame_time(0),
                    damage: None,
                });
            }
        }
        loop {
            let Some(process) = self.process.as_mut() else {
                return Ok(Step::End {
                    at: self.frame_time(self.produced),
                });
            };
            while self.filled < need {
                match process.out.read(&mut target[self.filled..]) {
                    Ok(0) => return self.ended(),
                    Ok(n) => self.filled += n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        process.drain_errors();
                        return Ok(if self.filled > 0 {
                            Step::Soon
                        } else {
                            Step::Wait
                        });
                    }
                    Err(e) => return Err(Error::Decoder(e.to_string())),
                }
            }
            self.filled = 0;
            let n = self.produced;
            self.produced += 1;
            if self.frame_time(n + 1) > pos || owed {
                return Ok(Step::Frame {
                    pts: self.frame_time(n),
                    damage: None,
                });
            }
            if self.change_over() {
                return Ok(Step::Layout);
            }
        }
    }

    fn fds(&self) -> [Option<BorrowedFd<'_>>; 2] {
        [
            self.process.as_ref().map(|p| p.out.as_fd()),
            self.next.as_ref().map(|n| n.process.out.as_fd()),
        ]
    }

    fn release(&mut self) {
        (self.process, self.next, self.handover) = (None, None, None);
    }
}

/// What the sound decoder did when asked for more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pumped {
    /// Its pipe is empty: more comes when its descriptor is readable. `wrote`: some sound was
    /// written first.
    Wait { wrote: bool },
    /// The voice has no room.
    Full,
    /// The sound is over: `at` is where on the source's timeline.
    End { at: MediaNs },
}

/// Bytes of a frame of sound in the pipe: two `f32`.
const FRAME_BYTES: usize = 8;

/// A file's or an address's sound through a second `ffmpeg` (so the pictures can stop while the
/// sound goes on): interleaved stereo `f32` at the mixer's rate, read from its pipe without
/// blocking, straight into the voice.
pub(crate) struct FfmpegSound {
    input: Input,
    process: Option<Child>,
    /// Bytes read and not yet written: at most one buffer, and the end of a frame cut by a read.
    bytes: Vec<u8>,
    filled: usize,
    samples: Vec<f32>,
    /// Where the running process started, and the frames it has given.
    start: MediaNs,
    frames: u64,
}

impl std::fmt::Debug for FfmpegSound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FfmpegSound")
            .field("input", &self.input)
            .field("start", &self.start)
            .field("frames", &self.frames)
            .finish_non_exhaustive()
    }
}

impl FfmpegSound {
    pub fn new(input: Input) -> FfmpegSound {
        FfmpegSound {
            input,
            process: None,
            bytes: vec![0; 64 << 10],
            filled: 0,
            samples: vec![0.0; (64 << 10) / 4],
            start: 0,
            frames: 0,
        }
    }

    /// Starts a decoder whose first sample is the one heard at `at`.
    pub fn start_at(&mut self, at: MediaNs) -> Result<(), Error> {
        self.process = None;
        let at = at.clamp(0, MAX_POSITION);
        let mut args: Vec<OsString> = [
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-threads",
            "1",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        args.extend(self.input.guard().iter().map(OsString::from));
        args.extend([
            "-ss".into(),
            format!("{}.{:06}", at / 1_000_000_000, (at % 1_000_000_000) / 1_000).into(),
            "-i".into(),
            self.input.arg(),
        ]);
        args.extend(
            [
                "-map",
                "0:a:0",
                "-vn",
                "-sn",
                "-dn",
                "-acodec",
                "pcm_f32le",
                "-ar",
            ]
            .iter()
            .map(OsString::from),
        );
        args.push(crate::audio::RATE.to_string().into());
        args.extend(["-ac".into(), crate::audio::CHANNELS.to_string().into()]);
        args.extend(["-f", "f32le", "pipe:1"].iter().map(OsString::from));
        self.process = Some(Child::start(&tool("ffmpeg")?, args)?);
        (self.start, self.frames, self.filled) = (at, 0, 0);
        Ok(())
    }

    /// Where the sound given so far ends on the source's timeline.
    fn given(&self) -> MediaNs {
        self.start
            + (u128::from(self.frames) * 1_000_000_000 / u128::from(crate::audio::RATE)) as MediaNs
    }

    /// Moves what the decoder has written into `voice`, as much as there is and as it has room
    /// for.
    pub fn pump(&mut self, voice: &mut crate::audio::VoiceWriter) -> Result<Pumped, Error> {
        let mut wrote = false;
        loop {
            let room = voice.room();
            if room == 0 {
                return Ok(Pumped::Full);
            }
            let Some(process) = self.process.as_mut() else {
                return Ok(Pumped::End { at: self.given() });
            };
            let limit = (room * FRAME_BYTES).min(self.bytes.len());
            match process.out.read(&mut self.bytes[self.filled..limit]) {
                Ok(0) => {
                    let Some(mut process) = self.process.take() else {
                        continue;
                    };
                    if !process.finish() {
                        return Err(Error::Decoder(
                            process
                                .last_error()
                                .unwrap_or_else(|| "the sound decoder ended with an error".into()),
                        ));
                    }
                    voice.end();
                    return Ok(Pumped::End { at: self.given() });
                }
                Ok(n) => {
                    self.filled += n;
                    let whole = self.filled / FRAME_BYTES * FRAME_BYTES;
                    let count = whole / 4;
                    for (to, from) in self
                        .samples
                        .iter_mut()
                        .zip(self.bytes[..whole].as_chunks::<4>().0)
                    {
                        *to = f32::from_le_bytes(*from);
                    }
                    self.frames += voice.write(&self.samples[..count]) as u64;
                    self.bytes.copy_within(whole..self.filled, 0);
                    self.filled -= whole;
                    wrote = true;
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    process.drain_errors();
                    return Ok(Pumped::Wait { wrote });
                }
                Err(e) => return Err(Error::Decoder(e.to_string())),
            }
        }
    }

    /// Readable when [`FfmpegSound::pump`] can go on after [`Pumped::Wait`].
    pub fn fd(&self) -> Option<BorrowedFd<'_>> {
        self.process.as_ref().map(|p| p.out.as_fd())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_probe_gives_the_displayed_picture_its_rate_and_the_duration() {
        let p = parse_probe(
            "streams_stream_0_index=0\nstreams_stream_0_codec_type=\"video\"\nstreams_stream_0_width=320\nstreams_stream_0_height=180\nstreams_stream_0_sample_aspect_ratio=\"1:1\"\nstreams_stream_0_r_frame_rate=\"24/1\"\nstreams_stream_0_avg_frame_rate=\"24/1\"\nstreams_stream_0_duration=\"2.000000\"\nstreams_stream_1_index=1\nstreams_stream_1_codec_type=\"audio\"\nstreams_stream_1_r_frame_rate=\"0/0\"\nstreams_stream_1_avg_frame_rate=\"0/0\"\nstreams_stream_1_duration=\"2.000000\"\nformat_duration=\"2.000000\"\n",
        );
        assert_eq!(
            p,
            Probe {
                size: Some([320, 180]),
                rate: [24, 1],
                duration: Some(2_000_000_000),
                sound: true
            }
        );
        let p = parse_probe(
            "streams_stream_0_codec_type=\"video\"\nstreams_stream_0_width=320\nstreams_stream_0_height=180\nstreams_stream_0_avg_frame_rate=\"30000/1001\"\nstreams_stream_0_duration=\"N/A\"\nformat_duration=\"1.001000\"\n",
        );
        assert_eq!(
            p,
            Probe {
                size: Some([320, 180]),
                rate: [30000, 1001],
                duration: Some(1_001_000_000),
                sound: false
            }
        );
        let p = parse_probe(
            "streams_stream_0_codec_type=\"video\"\nstreams_stream_0_width=720\nstreams_stream_0_height=576\nstreams_stream_0_sample_aspect_ratio=\"2:1\"\nstreams_stream_0_avg_frame_rate=\"25/1\"\nstreams_stream_0_side_data_list_side_data_0_rotation=-90\n",
        );
        assert_eq!((p.size, p.duration), (Some([576, 1440]), None));
        assert_eq!(parse_probe("streams_stream_0_codec_type=\"video\"\nstreams_stream_0_width=64\nstreams_stream_0_height=64\nstreams_stream_0_avg_frame_rate=\"240/1\"\n").rate, [60, 1]);
        assert_eq!(parse_probe("streams_stream_0_codec_type=\"video\"\nstreams_stream_0_width=64\nstreams_stream_0_height=64\nstreams_stream_0_avg_frame_rate=\"0/0\"\n").rate, [25, 1]);
        let p = parse_probe("streams_stream_0_codec_type=\"audio\"\nformat_duration=\"3.5\"\n");
        assert_eq!(
            (p.size, p.sound, p.duration),
            (None, true, Some(3_500_000_000))
        );
        assert_eq!(
            parse_probe("hello\n=\nstreams_stream_x_width=3\n").size,
            None
        );
    }

    #[test]
    fn a_picture_is_fitted_into_the_limit_and_never_enlarged() {
        assert_eq!(fit([320, 180], [1920, 1080]), [320, 180]);
        assert_eq!(fit([3840, 2160], [1920, 1080]), [1920, 1080]);
        assert_eq!(fit([4000, 1000], [1920, 1080]), [1920, 480]);
        assert_eq!(fit([1000, 4000], [1920, 1080]), [270, 1080]);
        assert_eq!(fit([1080, 1920], [640, 360]), [203, 360]);
        assert_eq!(fit([100_000, 1], [1920, 1080]), [1920, 1]);
        assert_eq!(fit([0, 0], [0, 0]), [1, 1]);
    }
}
