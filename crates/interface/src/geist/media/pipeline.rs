//! A session owns its pools. Routes pin format, processor, clock and static
//! revisions. A seek or a format change creates a new session.
use super::processor::{self, Adapter, Inputs, Instruction, Patch, Photo, Processor};
use nucleus::geist::stream::{
    Cadence, Capacity, Counts, Format, Interval, Lease, Overflow, Pixel, Pool, Receive, Sample,
    Window, WindowState,
    replies::{Correlation, Disposition, Emission, Output, Progress, Replies, Terminal},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::ops::Range;

pub const RATE: Cadence = Cadence { numerator: 60, denominator: 1 };
pub const AUDIO_RATE: u32 = 48_000;
pub const WINDOW: u32 = 800;
const AUDIO_BYTES: usize = WINDOW as usize * 4;
const MAX_SKEW_NS: u64 = 2_000_000;
const MAX_SPAN_NS: u64 = 17_000_000;
const SLOTS: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Spec {
    /// A portable role name. Registration and permission live only in the
    /// current World. An unavailable role never falls back to a fake source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub size: [u32; 2],
    pub frames: u32,
    pub instruction: Instruction,
    pub patch: Patch,
    pub processor: Adapter,
    pub hidden: bool,
    pub max_age_ms: u32,
}

impl Default for Spec {
    fn default() -> Self {
        Self {
            source: None,
            size: [320, 180],
            frames: 600,
            instruction: Instruction::Mirror,
            patch: Patch::Amber,
            processor: Adapter::Reference,
            hidden: false,
            max_age_ms: 50,
        }
    }
}

impl Spec {
    pub fn validate(&self) -> Result<(), String> {
        let [width, height] = self.size;
        if !(8..=1920).contains(&width) || !(8..=1080).contains(&height)
            || !(1..=36_000).contains(&self.frames) || !(1..=500).contains(&self.max_age_ms)
            || self.instruction.text().is_empty() || self.instruction.text().len() > 8192
            || self.instruction.text().contains('\0')
            || (self.source.is_none() && matches!(self.instruction, Instruction::Text(_)))
            || self.source.as_ref().is_some_and(|name| name.is_empty() || name.len() > 64
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)))
        {
            return Err("Media request exceeds the local profile".into());
        }
        let places = (self.frames - 1).max(1).ilog10() + 1;
        if self.source.is_none() && width < (places * 4 + 1) * (height / 90).clamp(1, 4) {
            return Err("Preview is too narrow to show the frame number".into());
        }
        Ok(())
    }

    pub fn reserved_rgba_bytes(&self) -> Result<usize, String> {
        self.validate()?;
        Ok(self.image().layout()? * SLOTS * 2)
    }

    pub fn age_ns(&self) -> u64 { u64::from(self.max_age_ms) * 1_000_000 }

    fn image(&self) -> Format {
        let [width, height] = self.size;
        Format::Image {
            width, height, stride: width * 4, pixels: Pixel::Rgba8, colour: "sRGB".into(), turns: 0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Activation {
    pub generation: u64,
    pub epoch: u64,
    pub calibration: u64,
    pub origin_ns: u64,
}

/// Every path, including imported media, uses the same join. External
/// acquisition must validate its own permission before calling submit.
pub struct Block {
    pub activation: Activation,
    pub index: u32,
    pub video: Interval,
    pub audio: Interval,
    pub samples: Range<u64>,
}

/// Fully acquired, private input. Decoding and the native camera reference
/// end here, before any processor can block on a service.
pub(super) struct Acquired {
    block: Block,
    image: Lease,
    sound: Lease,
    deadline: u64,
    coverage: Window,
}

pub struct ResultFrame {
    pub index: u32,
    pub decision: Emission,
    pub video: Lease,
    pub private_audio: Lease,
    pub caption: String,
    pub score: f64,
    pub rising: bool,
    pub completed_ns: u64,
    pub expires_ns: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub passes: u64,
    pub gaps: u64,
    pub refused: u64,
    pub pulses: u64,
    pub worst_skew_ns: u64,
    pub worst_latency_ns: u64,
    pub readback_bytes: u64,
    pub preview: Counts,
    pub video: Counts,
    pub audio: Counts,
}

pub struct Pipeline {
    spec: Spec,
    activation: Activation,
    photo: Photo,
    processor: Box<dyn Processor>,
    video_in: Pool,
    audio_in: Pool,
    video_out: Pool,
    audio_out: Pool,
    next: u32,
    high: Option<bool>,
    stats: Stats,
    output: Output,
    replies: Replies,
}

fn pool(id: &str, port: &str, format: Format, activation: Activation) -> Result<Pool, String> {
    let bytes = format.layout()?;
    let mut pool = Pool::new(
        format!("{id}/{port}"), format, activation.generation, activation.calibration,
        SLOTS, bytes * SLOTS,
    )?;
    pool.attach("ordered".into(), Capacity { items: 1, bytes: bytes as u64, overflow: Overflow::Gap })?;
    Ok(pool)
}

fn ordered(pool: &mut Pool) -> Result<Lease, String> {
    // A lost interval is already accounted for by Pipeline::missing.
    // Consume the boundary before taking the next complete block.
    let mut sample = pool.take("ordered");
    if matches!(sample, Err(Receive::Gap)) {
        sample = pool.take("ordered");
    }
    sample.map_err(|_| "Ordered media unavailable".into())
}

impl Pipeline {
    pub fn generated(spec: Spec, activation: Activation) -> Result<Self, String> {
        if spec.source.is_some() {
            return Err("A named media role needs a current host grant".into());
        }
        let photo = spec.patch.photo();
        let processor = processor::built_in(&spec);
        Self::open(spec, activation, photo, processor)
    }

    pub fn open(
        spec: Spec,
        activation: Activation,
        photo: Photo,
        processor: Box<dyn Processor>,
    ) -> Result<Self, String> {
        spec.validate()?;
        if activation.generation == 0 || activation.epoch == 0
            || photo.size()[0] > spec.size[0] || photo.size()[1] > spec.size[1]
        {
            return Err("Invalid media activation or static inputs".into());
        }
        let id = nucleus::new_uid("stream");
        let output = Output {
            stream: id.clone(), port: "score".into(), generation: activation.generation,
            epoch: activation.epoch, calibration: activation.calibration,
        };
        let audio = Format::Audio { rate: AUDIO_RATE, channels: 2, frames: WINDOW, sample: Sample::I16Le };
        let mut pipeline = Self {
            video_in: pool(&id, "input", spec.image(), activation)?,
            video_out: pool(&id, "processed", spec.image(), activation)?,
            audio_in: pool(&id, "stereo", audio.clone(), activation)?,
            audio_out: pool(&id, "private", audio, activation)?,
            activation, photo, processor, spec, next: 0, high: None, stats: Stats::default(),
            replies: Replies::new(output.clone(), 1)?, output,
        };
        pipeline.preview_enabled(!pipeline.spec.hidden)?;
        Ok(pipeline)
    }

    /// The native timeline starts when preparation has completed. An active
    /// timeline can never be moved to conceal a late result or input gap.
    pub(super) fn start_clock(&mut self, now:u64)->Result<(),String> {
        if self.next!=0 || !self.active() || now<self.activation.origin_ns {
            return Err("The media clock has already started or moved backwards".into());
        }
        self.activation.origin_ns=now;
        Ok(())
    }

    pub fn activation(&self) -> Activation { self.activation }
    pub fn active(&self) -> bool { self.video_in.demanded() }
    pub fn settings(&self) -> &Spec { &self.spec }
    pub fn size(&self) -> [u32; 2] { self.spec.size }
    pub fn photo_revision(&self) -> &str { self.photo.revision() }

    pub fn stats(&self) -> Stats {
        let mut stats = self.stats;
        stats.audio = self.audio_out.counts("ordered").unwrap_or(stats.audio);
        stats.video = self.video_out.counts("ordered").unwrap_or(stats.video);
        if let Some(preview) = self.video_out.counts("preview") {
            add_counts(&mut stats.preview, preview);
        }
        stats
    }

    pub fn reserved_bytes(&self) -> usize {
        SLOTS * 2 * (self.spec.size[0] as usize * self.spec.size[1] as usize * 4 + AUDIO_BYTES)
            + self.photo.rgba().len()
    }

    /// Pausing preview never detaches the score or the private audio route.
    pub fn preview_enabled(&mut self, visible: bool) -> Result<(), String> {
        if visible && self.video_out.counts("preview").is_none() {
            self.video_out.attach("preview".into(), Capacity {
                items: 2, bytes: self.spec.image().layout()? as u64 * 2, overflow: Overflow::Latest,
            })?;
        } else if !visible && let Some(old) = self.video_out.detach("preview") {
            add_counts(&mut self.stats.preview, old);
        }
        Ok(())
    }

    pub fn preview(&mut self) -> Result<Lease, Receive> {
        self.video_out.take("preview")
    }

    pub fn revoke(&mut self) {
        let _ = self.replies.close(Terminal::Cancelled);
        self.stats = self.stats();
        self.video_in.revoke();
        self.video_out.revoke();
        self.audio_in.revoke();
        self.audio_out.revoke();
        self.high = None;
    }

    pub fn interval(&self, index: u32) -> Option<Interval> {
        RATE.interval(self.activation.epoch, u64::from(index), self.activation.origin_ns)
    }

    pub fn generate(&mut self, index: u32, now: impl Fn() -> u64) -> Result<ResultFrame, String> {
        let time = self.interval(index).ok_or("Invalid clock")?;
        let width = self.spec.size[0];
        let block = Block {
            activation: self.activation,
            index,
            video: time,
            audio: time,
            samples: RATE.span(u64::from(index), AUDIO_RATE).ok_or("Invalid audio rate")?,
        };
        self.submit(
            block,
            |out| {
                processor::pattern(index, width, out);
                Ok(0)
            },
            |out| {
                processor::pulse(index, out);
                Ok(())
            },
            now,
        )
    }

    /// Refuse duplicate or replaced source windows without rewinding the
    /// rising-edge state. Any missing *new* window resets it to unknown.
    pub fn missing(&mut self, index: u32) {
        if index >= self.next && index < self.spec.frames && self.video_in.demanded() {
            self.stats.gaps += u64::from(index + 1 - self.next);
            self.next = index + 1;
            self.high = None;
        }
    }

    /// The callbacks write directly into reserved slots. The first reports
    /// extra decoder readback bytes. Nothing is queued if validation fails.
    pub fn submit(
        &mut self,
        block: Block,
        picture: impl FnOnce(&mut [u8]) -> Result<usize, String>,
        stereo: impl FnOnce(&mut [u8]) -> Result<(), String>,
        now: impl Fn() -> u64,
    ) -> Result<ResultFrame, String> {
        let sample = self.acquire(block,picture,stereo,&now)?;
        self.finish(sample,now)
    }

    pub(super) fn acquire(
        &mut self,
        block: Block,
        picture: impl FnOnce(&mut [u8]) -> Result<usize, String>,
        stereo: impl FnOnce(&mut [u8]) -> Result<(), String>,
        now: impl Fn() -> u64,
    ) -> Result<Acquired,String> {
        let a = block.activation;
        let index = block.index;
        if index < self.next || index >= self.spec.frames || !self.video_in.demanded()
            || a.generation != self.activation.generation || a.epoch != self.activation.epoch
            || a.calibration != self.activation.calibration || a.origin_ns != self.activation.origin_ns
        {
            self.stats.refused = self.stats.refused.saturating_add(1);
            return Err("Retired or reordered media window".into());
        }
        if index > self.next { self.missing(index - 1); }
        let result = self.fill(block, picture, stereo, now);
        if result.is_err() {
            self.stats.refused += 1;
            self.missing(index);
        }
        result
    }

    pub(super) fn finish(&mut self, sample:Acquired, now:impl Fn() -> u64) -> Result<ResultFrame,String> {
        let index = sample.block.index;
        let result = self.process(sample, now);
        match &result {
            Ok(_) => self.next = index + 1,
            Err(_) => {
                self.stats.refused += 1;
                self.missing(index);
            }
        }
        result
    }

    fn fill(
        &mut self,
        block: Block,
        picture: impl FnOnce(&mut [u8]) -> Result<usize, String>,
        stereo: impl FnOnce(&mut [u8]) -> Result<(), String>,
        now: impl Fn() -> u64,
    ) -> Result<Acquired, String> {
        let Block { index, video, audio, samples, activation } = block;
        let expected = self.interval(index).ok_or("Invalid session clock")?;
        let required = RATE.span(u64::from(index), AUDIO_RATE).ok_or("Invalid audio rate")?;
        let age = self.spec.age_ns();
        let deadline = video.end_ns.checked_add(age)
            .and_then(|end| end.checked_sub(video.uncertainty_ns)).ok_or("Invalid video deadline")?
            .min(audio.end_ns.checked_add(age)
                .and_then(|end| end.checked_sub(audio.uncertainty_ns)).ok_or("Invalid audio deadline")?);
        let mut coverage = Window::new(required, deadline).ok_or("Invalid audio window")?;
        let ready = now();
        if !video.current(activation.epoch, ready, age, MAX_SPAN_NS, false)
            || !audio.current(activation.epoch, ready, age, MAX_SPAN_NS, false)
            || !video.aligned(audio, MAX_SKEW_NS) || audio != expected
            || coverage.arrive(samples.clone(), ready) != WindowState::Ready
            || self.video_out.held("ordered") != Some(0) || self.audio_out.held("ordered") != Some(0)
        {
            return Err("Missing, late, misaligned or busy media".into());
        }
        self.stats.worst_skew_ns = self.stats.worst_skew_ns.max(
            video.end_ns.abs_diff(audio.end_ns) + video.uncertainty_ns + audio.uncertainty_ns,
        );
        let mut readback = 0;
        self.video_in.publish(video, |pixels| {
            readback = picture(pixels)?;
            Ok(())
        })?;
        let image = ordered(&mut self.video_in)?;
        self.stats.readback_bytes = self.stats.readback_bytes.saturating_add(readback as u64);
        self.audio_in.publish(audio, stereo)?;
        let sound = ordered(&mut self.audio_in)?;
        Ok(Acquired {
            block:Block { index, video, audio, samples, activation },
            image, sound, deadline, coverage,
        })
    }

    fn process(&mut self, sample:Acquired, now:impl Fn() -> u64) -> Result<ResultFrame,String> {
        let Acquired { block, image, sound, deadline, mut coverage } = sample;
        let Block { index, video, audio, samples, activation } = block;
        let start = now();
        let input = Inputs {
            generation: activation.generation, index, interval: video, samples, size: self.spec.size,
            instruction: self.spec.instruction.text(), photo: &self.photo,
            rgba: image.resolve(image.description(), activation.epoch, start, deadline)
                .ok_or("No current video")?,
            stereo_i16_le: sound.resolve(sound.description(), activation.epoch, start, deadline)
                .ok_or("No current audio")?,
        };
        self.stats.passes += 1;
        let mut receipt = None;
        // Neither output becomes observable until both payloads and the
        // complete decision have succeeded under the original deadline.
        self.video_out.publish(video, |pixels| {
            self.audio_out.publish(audio, |pcm| {
                let reply = self.processor.process(input, pixels, pcm)
                    .map_err(|_| "Media processor refused input")?;
                let fields = self.spec.processor.decode(index, reply)?;
                let completed = now();
                if completed < start || coverage.state(completed) != WindowState::Ready {
                    return Err("Media decision expired".into());
                }
                receipt = Some((fields, completed));
                Ok(())
            })?;
            Ok(())
        })?;
        let ((caption, score), completed_ns) = receipt.ok_or("Missing media decision")?;
        let video = ordered(&mut self.video_out)?;
        let private_audio = ordered(&mut self.audio_out)?;
        let first = u64::from(index);
        let decision = Emission {
            output: self.output.clone(),
            sequence: private_audio.description().sequence,
            correlation: Correlation { decision: first + 1, first, after: first + 1, captured: audio },
            status: Progress::Final,
        };
        self.replies.begin(decision.correlation, start, deadline)?;
        if self.replies.receive(&decision, completed_ns)? != Disposition::Complete {
            return Err("Incomplete media decision".into());
        }
        if index + 1 == self.spec.frames {
            self.replies.close(Terminal::End)?;
        }
        let high = score >= 0.90;
        let rising = high && self.high == Some(false);
        self.high = Some(high);
        self.stats.pulses += u64::from(rising);
        self.stats.worst_latency_ns = self.stats.worst_latency_ns
            .max(completed_ns - video.description().interval.end_ns);
        Ok(ResultFrame { index, decision, video, private_audio, caption, score, rising, completed_ns, expires_ns: deadline })
    }
}

fn add_counts(sum: &mut Counts, next: Counts) {
    sum.published = sum.published.saturating_add(next.published);
    sum.skipped = sum.skipped.saturating_add(next.skipped);
    sum.gaps = sum.gaps.saturating_add(next.gaps);
    sum.peak_depth = sum.peak_depth.max(next.peak_depth);
    sum.peak_bytes = sum.peak_bytes.max(next.peak_bytes);
}
