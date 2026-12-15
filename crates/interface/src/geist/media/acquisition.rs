//! Native input and output adapters. The caller owns the grants. None of
//! these handles can be constructed from the Square's action arguments.
use super::{AUDIO_RATE, Block, Pipeline, RATE, ResultFrame, WINDOW};
use lince_av::{
    audio::{Listener, ListenerState, VoiceWriter},
    feed::{Feeds, SourceId, Viewer},
};
use lince_laboratory::geist::control::scene::motion::{Utterance, UtteranceGate};
use nucleus::geist::stream::{ClockMap, Format, Interval, Lease, Reference, Sample};
use std::ops::Range;

#[derive(serde::Serialize, schemars::JsonSchema)]
pub(super) struct Pulse {
    index: u32,
    #[serde(with="nucleus::geist::graph::counter")]
    #[schemars(with="String")]
    sequence: u64,
    #[serde(with="nucleus::geist::graph::counter")]
    #[schemars(with="String")]
    end_ns: u64,
    score: f64,
    #[serde(rename="final")]
    complete: bool,
}

/// A generated pulse supplies one final decision. The same gate accepts a
/// recognizer's final scores, with the owner rechecking motion permission.
pub struct PulseUtterance(UtteranceGate);

impl PulseUtterance {
    pub fn new(epoch: u64) -> Result<Self, String> {
        Ok(Self(UtteranceGate::new(epoch, 0.90, 500_000_000)?))
    }

    pub fn accept(&mut self, frame: &ResultFrame, now_ns: u64, granted: bool) -> bool {
        let d = frame.private_audio.description();
        if frame.decision.status != nucleus::geist::stream::replies::Progress::Final
            || frame.decision.output.epoch != d.interval.epoch
            || frame.decision.output.generation != d.generation
            || frame.decision.output.calibration != d.calibration
            || frame.decision.correlation.captured != d.interval
            || frame.decision.sequence != d.sequence
        {
            return false;
        }
        frame.rising && self.0.accept(now_ns, Utterance {
            source_epoch: d.interval.epoch,
            id: d.sequence,
            ended_ns: d.interval.end_ns,
            score: frame.score,
            is_final: true,
        }, granted && now_ns < frame.expires_ns && frame.private_audio.bytes().is_some())
    }

    pub fn transcript(&mut self, result: Utterance, now_ns: u64, granted: bool) -> bool {
        self.0.accept(now_ns, result, granted)
    }

    /// The complete event contract. Only public scalar decisions can pass.
    pub fn event(&mut self, frame: &ResultFrame, now_ns: u64, granted: bool) -> Option<serde_json::Value> {
        self.accept(frame, now_ns, granted).then(|| {
            // The recognizer signs the audio interval. Even a calibrated
            // image may have a different sequence and capture time.
            let d = frame.private_audio.description();
            serde_json::json!(Pulse {
                index:frame.index, sequence:d.sequence,
                end_ns:d.interval.end_ns, score:frame.score, complete:true
            })
        })
    }
}

/// The already-authorized service listener supplies mono at 48 kHz.
/// Conversion to interleaved stereo is explicit. A loss invalidates the
/// clock anchor, so the caller must start a fresh acquisition.
pub struct Microphone {
    listener: Listener,
    next_sample: u64,
    lost: bool,
}

impl Microphone {
    pub fn new(listener: Listener, first_sample: u64) -> Self {
        listener.notify_at(WINDOW as usize);
        Self { listener, next_sample: first_sample, lost: false }
    }

    pub(super) fn buffered(&mut self) -> Result<usize,String> {
        if self.lost || self.listener.lost()!=0 { return Err("Microphone gap".into()); }
        match self.listener.state() {
            ListenerState::Opening => Ok(0),
            ListenerState::Live{rate:AUDIO_RATE} => Ok(self.listener.available()),
            ListenerState::Live{..} => Err("Use a 48 kHz microphone".into()),
            ListenerState::Failed(reason) => Err(reason),
        }
    }

    pub fn read(&mut self, samples: Range<u64>, pcm: &mut [u8]) -> Result<(), String> {
        if self.lost || samples.start != self.next_sample || samples.end.checked_sub(samples.start) != Some(u64::from(WINDOW))
            || pcm.len() != WINDOW as usize * 4 || self.listener.state() != (ListenerState::Live { rate: AUDIO_RATE })
            || self.listener.lost() != 0 || self.listener.available() < WINDOW as usize
        {
            return Err("Microphone block unavailable".into());
        }
        let mut mono = [0.0f32; WINDOW as usize];
        if self.listener.read(&mut mono) != mono.len() || self.listener.lost() != 0
            || mono.iter().any(|v| !v.is_finite())
        {
            self.lost = true;
            return Err("Audio gap requires a fresh clock anchor".into());
        }
        for (s, out) in mono.into_iter().zip(pcm.chunks_exact_mut(4)) {
            let pair = ((s.clamp(-1., 1.) * 32767.).round() as i16).to_le_bytes();
            out[..2].copy_from_slice(&pair);
            out[2..].copy_from_slice(&pair);
        }
        self.next_sample = samples.end;
        Ok(())
    }
}

/// A pre-authorized output voice. Never open a device or monitor input
/// implicitly. Reject a changed output, a missing window or a full ring.
pub struct AudioRoute {
    pub(super) voice: VoiceWriter,
    epoch: u64,
    stream: Option<String>,
    next_sample: u32,
}

impl AudioRoute {
    pub fn new(voice: VoiceWriter, epoch: u64, first_frame: u32) -> Self {
        Self { voice, epoch, stream: None, next_sample: first_frame }
    }

    pub(super) fn start_at(&mut self,index:u32) {
        if self.stream.is_none() { self.next_sample=index; }
    }

    pub fn write(&mut self, frame: &ResultFrame, now_ns: u64) -> Result<(), String> {
        let d = frame.private_audio.description();
        if self.next_sample != frame.index || self.stream.as_ref().is_some_and(|v| v != &d.stream)
            || self.voice.output_ready() != Ok(true) || self.voice.room() < WINDOW as usize
            || d.format != stereo_layout()
        {
            return Err("Audio route needs a free ordered block on the permitted output".into());
        }
        let bytes = frame.private_audio.resolve(d, self.epoch, now_ns, frame.expires_ns)
            .ok_or("Private audio expired")?;
        let mut samples = [0f32; WINDOW as usize * 2];
        for (dst, src) in samples.iter_mut().zip(bytes.chunks_exact(2)) {
            *dst = f32::from(i16::from_le_bytes([src[0], src[1]])) / 32768.;
        }
        if self.voice.write(&samples) != WINDOW as usize {
            return Err("Audio output changed or was disconnected".into());
        }
        self.stream.get_or_insert_with(|| d.stream.clone());
        self.next_sample = self.next_sample.saturating_add(1);
        Ok(())
    }
}

fn stereo_layout() -> Format {
    Format::Audio { rate: AUDIO_RATE, frames: WINDOW, channels: 2, sample: Sample::I16Le }
}

/// One viewer, dedicated to this activation, already granted pixel access by
/// the feed owner. Closing it releases acquisition when this was the last
/// viewer. The calibration and time conversion are fixed for the session.
pub struct FeedRoute {
    source: SourceId,
    viewer: Viewer,
    pixels:Option<lince_av::feed::PixelGrant>,
    clock: Option<ClockMap>,
    generation: u32,
    revision: u32,
    last: Option<u64>,
    source_error: u64,
    pipeline: Pipeline,
}

impl FeedRoute {
    pub fn new(
        feeds: &Feeds,
        source: SourceId,
        viewer: Viewer,
        clock: ClockMap,
        pipeline: Pipeline,
    ) -> Result<Self, String> {
        let desc = feeds.descriptor(source).ok_or("Unknown camera")?;
        let generation = feeds.generation(source).ok_or("Unknown camera generation")?;
        let source_error = *desc.clock.uncertainty_ns.value().ok_or("Camera clock uncertainty unknown")?;
        if clock.source_epoch == 0 || clock.destination_epoch != pipeline.activation().epoch
            || u64::from(desc.revision) != pipeline.activation().calibration
            || desc.image.delivered.unwrap_or(desc.image.advertised) != pipeline.size()
        {
            return Err("Check camera size, clock and calibration".into());
        }
        Ok(Self {
            source, viewer, pixels:None, clock:Some(clock), generation, revision: desc.revision,
            last: None, source_error, pipeline,
        })
    }

    /// Video-only display of the current host receive window. The owner
    /// pumps on the same monotonic clock. This route only takes generated
    /// silence and makes no claim about a remote sensor's exposure clock.
    pub(super) fn received(feeds:&Feeds,source:SourceId,viewer:Viewer,pipeline:Pipeline)
        ->Result<Self,String> {
        let desc=feeds.descriptor(source).ok_or("The camera owner closed")?;
        if desc.image.delivered!=Some(pipeline.size()) || !feeds.acquiring(source)
            || u64::from(desc.revision)!=pipeline.activation().calibration {
            return Err("Use the current live camera resolution and revision".into());
        }
        Ok(Self {source,viewer,pixels:None,clock:None,generation:feeds.generation(source).ok_or("No camera")?,
            revision:desc.revision,last:None,source_error:0,pipeline})
    }

    /// The driving clock stamps the end of the audio block. The camera
    /// point must map to it within the declared worst-case skew.
    pub fn capture(
        &mut self,
        feeds: &mut Feeds,
        index: u32,
        audio: &Lease,
        now: impl Fn() -> u64,
    ) -> Result<ResultFrame, String> {
        let sample=self.acquire(feeds,index,audio,&now)?;
        self.pipeline.finish(sample,now)
    }

    pub(super) fn acquire(&mut self, feeds:&mut Feeds, index:u32, audio:&Lease,
        now:impl Fn() -> u64) -> Result<super::pipeline::Acquired,String> {
        if self.pixels.is_none() {
            self.pixels=feeds.pixel_grant(self.source,self.viewer);
        }
        if !self.current() {
            self.pipeline.revoke();
            return Err("Camera permission expired".into());
        }
        let when = now();
        let reference = match feeds.frame_ref(self.source, self.viewer, when, 50_000_000) {
            Ok(r) => r,
            Err(lince_av::feed::RefRefused::NoFrame) => {
                self.pipeline.missing(index);
                return Err("Camera window unavailable".into());
            }
            Err(_) => {
                self.pipeline.revoke();
                return Err("Camera unavailable or permission withdrawn".into());
            }
        };
        let result = (|| {
            let m = &reference.meta;
            if m.size != self.pipeline.size() || m.generation != self.generation || m.revision != self.revision
                || self.last.is_some_and(|last| m.sequence <= last)
            {
                return Err("Camera frame replaced or out of order".into());
            }
            let video=if let Some(clock)=self.clock {
                let t=m.capture_ns.ok_or("No camera capture time")?;
                let point=Interval {epoch:clock.source_epoch,start_ns:t,end_ns:t,uncertainty_ns:self.source_error};
                clock.convert(point).ok_or("Camera clock unavailable")?
            } else {
                let window=self.pipeline.interval(index).ok_or("No host window")?;
                if !(window.start_ns..window.end_ns).contains(&m.receive_ns)
                    || when.saturating_sub(m.receive_ns)>=self.pipeline.settings().age_ns() {
                    return Err("No fresh picture received during this host window".into());
                }
                window
            };
            let activation = self.pipeline.activation();
            let d = audio.description();
            if d.generation != activation.generation || d.format != stereo_layout() {
                return Err("Incompatible authorized audio".into());
            }
            let block = Block {
                activation, index, video, audio: d.interval,
                samples: RATE.span(u64::from(index), AUDIO_RATE).ok_or("Invalid audio window")?,
            };
            let surface = feeds.peek(&reference, now()).map_err(|_| "Camera grant expired")?;
            let silent=self.clock.is_none();
            let output = self.pipeline.acquire(block,
                |rgba| surface.write_luma_rgba(rgba).map_err(|_| "Camera conversion failed".into()),
                |pcm| {
                    let source = audio.resolve(d, activation.epoch, now(), reference.expires_ns)
                        .ok_or("Sound window unavailable")?;
                    if silent && source.iter().any(|&v|v!=0) {
                        return Err("Host-window video permits silence only".into());
                    }
                    pcm.copy_from_slice(source);
                    Ok(())
                }, &now,
            )?;
            self.last = Some(m.sequence);
            Ok(output)
        })();
        feeds.release_ref(&reference);
        if result.is_err() { self.pipeline.missing(index); }
        result
    }

    pub fn close(mut self, feeds: &mut Feeds) -> Result<(), String> {
        self.retire(feeds)
    }

    pub(super) fn current(&self)->bool {
        self.pixels.as_ref().is_some_and(|grant|grant.current())
    }

    pub(super) fn pin(&mut self,grant:lince_av::feed::PixelGrant) {
        self.pixels=Some(grant);
    }

    pub(super) fn pipeline(&mut self) -> &mut Pipeline { &mut self.pipeline }

    pub(super) fn retire(&mut self, feeds: &mut Feeds) -> Result<(), String> {
        self.pipeline.revoke();
        feeds.revoke(self.source, self.viewer).map_err(|_| "Camera was removed".into())
    }

    pub fn stats(&self) -> super::Stats { self.pipeline.stats() }
}

/// Non-serializable host permit to transfer exactly one immutable view to a
/// negotiated destination. No receiver can use a different reference,
/// session or target. Only the trusted host supplies the disclosure check.
pub struct Disclosure<'a> {
    lease: &'a Lease,
    destination: String,
    epoch: u64,
    until_ns: u64,
}

impl<'a> Disclosure<'a> {
    pub fn issue(
        lease: &'a Lease,
        destination: String,
        until_ns: u64,
        max_bytes: usize,
        permitted: impl FnOnce(&Reference, &str) -> bool,
    ) -> Result<Self, String> {
        let reference = lease.description();
        if destination.is_empty() || destination.len() > 256 || destination.contains(char::is_control)
            || until_ns <= reference.interval.end_ns || reference.format.layout()? > max_bytes
            || !permitted(reference, &destination)
        {
            return Err("Media disclosure denied".into());
        }
        Ok(Self { lease, destination, epoch: reference.interval.epoch, until_ns })
    }

    pub fn send(
        self,
        destination: &str,
        request: &Reference,
        now_ns: u64,
        transfer: impl FnOnce(&[u8]) -> Result<(), String>,
    ) -> Result<usize, String> {
        if destination != self.destination { return Err("Wrong media destination".into()); }
        let data = self.lease.resolve(request, self.epoch, now_ns, self.until_ns)
            .ok_or("Unavailable media transfer")?;
        transfer(data).map_err(|_| "Media transfer failed")?;
        Ok(data.len())
    }
}
