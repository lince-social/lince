use super::super::runs::{Outcome, RunCtx};
use crate::bus::{Progress, Reply};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use cell::{
    fiote_communication::speech::{input, wake},
    speech::{Request, Service},
};
use lince_av::audio::{Audio, Listener, ListenerState};
use lince_fiote_castle::session::voice::{Command, Feedback, Operation};
use lince_wire::Wake;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

pub(super) fn ensure_active(ctx: &RunCtx) -> Result<(), String> {
    if ctx.stopped() {
        return Err("Voice operation stopped".into());
    }
    Ok(())
}

#[derive(Default)]
struct Inner {
    examples: Mutex<HashMap<String, Vec<Vec<f32>>>>,
    listener: Mutex<Option<(String, std::sync::Weak<std::sync::atomic::AtomicBool>)>>,
    input: tokio::sync::Mutex<()>,
    pub(super) output: tokio::sync::Mutex<()>,
    pub(super) speaking: std::sync::atomic::AtomicBool,
}
#[derive(Default, Clone)]
pub(in crate::adapter) struct Voice(Arc<Inner>);
impl Voice {
    pub(super) fn device(&self) -> Result<Arc<Audio>, String> {
        crate::media::devices::audio()
    }
    pub(super) fn speaker_error(&self) -> Option<String> {
        crate::media::devices::output_error()
    }
    pub(super) fn output(&self) -> &tokio::sync::Mutex<()> {
        &self.0.output
    }
    pub(super) fn speaking(&self) -> &std::sync::atomic::AtomicBool {
        &self.0.speaking
    }
    pub(super) async fn run(
        &self,
        cell: cell::CellRuntime,
        cmd: Command,
        ctx: RunCtx,
        entries: super::Entries,
    ) -> Outcome {
        let host = cell
            .speech
            .clone()
            .ok_or("Speech is unavailable in this Cell")?;
        let owner = &cmd.owner;
        if owner.is_empty() || owner.len() > 96 || cmd.view.is_empty() || cmd.view.len() > 512 {
            return Err("Invalid assistant view".into());
        }
        ensure_active(&ctx)?;
        let result = match cmd.op {
            Operation::Devices => {
                let (tx, rx) = tokio::sync::oneshot::channel();
                self.device()?.devices(move |d| {
                    let _ = tx.send(d);
                });
                let d = rx.await.map_err(|_| "Audio service closed")?;
                Feedback::Devices {
                    inputs: d.inputs,
                    outputs: d.outputs,
                }
            }
            Operation::Forget => {
                self.0
                    .examples
                    .lock()
                    .map_err(|_| "Wake storage is unavailable")?
                    .remove(owner);
                Feedback::Note("Wake examples discarded".into())
            }
            Operation::Import { path } => {
                if !path.starts_with("file:") {
                    return Err("Choose a wake reference with the file picker".into());
                }
                let bytes = cell
                    .engine
                    .fetch_bytes(None, &path, 524288)
                    .await
                    .map_err(|e| e.to_string())?;
                let profile = wake::Profile::from_bytes(&bytes)?;
                host.handle(Request::ConfigureWake {
                    profile: Some(profile),
                })
                .await?;
                Feedback::Note("Wake reference imported".into())
            }
            Operation::SaveExamples => {
                let recordings = self
                    .0
                    .examples
                    .lock()
                    .map_err(|_| "Wake storage is unavailable")?
                    .get(owner)
                    .cloned()
                    .unwrap_or_default();
                let profile =
                    tokio::task::spawn_blocking(move || wake::Profile::enroll(&recordings))
                        .await
                        .map_err(|e| e.to_string())??;
                host.handle(Request::ConfigureWake {
                    profile: Some(profile),
                })
                .await?;
                self.0
                    .examples
                    .lock()
                    .map_err(|_| "Wake storage is unavailable")?
                    .remove(owner);
                Feedback::Note("Wake reference saved".into())
            }
            Operation::Read {
                text,
                voice,
                volume,
            } => super::speaking::read(self, host, &ctx, text, cmd.speaker, voice, volume).await?,
            Operation::EndConversation => {
                let listener = self
                    .0
                    .listener
                    .lock()
                    .map_err(|_| "Listening session unavailable")?;
                let restart = listener
                    .as_ref()
                    .filter(|(active, _)| active == owner)
                    .and_then(|(_, flag)| flag.upgrade())
                    .ok_or("There is no listening conversation in this view")?;
                restart.store(true, std::sync::atomic::Ordering::Release);
                Feedback::Note("Ending the voice conversation".into())
            }
            Operation::Listen {
                mode,
                target,
                routing,
            } => {
                let _exclusive = self
                    .0
                    .input
                    .try_lock()
                    .map_err(|_| "Another assistant input is active")?;
                let restart = Arc::new(std::sync::atomic::AtomicBool::new(false));
                self.0
                    .listener
                    .lock()
                    .map_err(|_| "Listening session unavailable")?
                    .replace((owner.clone(), Arc::downgrade(&restart)));
                super::listening::listen(
                    self,
                    host,
                    &ctx,
                    cmd.microphone,
                    mode,
                    target,
                    routing,
                    entries,
                    &cmd.view,
                    &restart,
                )
                .await?
            }
            Operation::Example | Operation::Check => {
                let _exclusive = self
                    .0
                    .input
                    .try_lock()
                    .map_err(|_| "Stop listening or finish the microphone check first")?;
                let _quiet = self
                    .0
                    .output
                    .try_lock()
                    .map_err(|_| "Stop speaking before checking the microphone")?;
                let example = matches!(cmd.op, Operation::Example);
                let seconds = if example { 4 } else { 3 };
                note(&ctx, "Preparing microphone (up to five seconds)");
                let mut input = Input::open(self.device()?.as_ref(), cmd.microphone)?;
                let mut samples = input.ready().await?;
                note(
                    &ctx,
                    if example {
                        "Say your wake phrase now"
                    } else {
                        "Speak normally for the microphone check"
                    },
                );
                samples.clear();
                let mut quality = input::Quality::default();
                let deadline =
                    tokio::time::Instant::now() + Duration::from_secs(seconds as u64 + 3);
                while samples.len() < seconds * 16000 {
                    ensure_active(&ctx)?;
                    let part = tokio::time::timeout_at(deadline, input.next())
                        .await
                        .map_err(
                            |_| "The microphone delivered audio too slowly. Try another input.",
                        )??;
                    quality.push(16000, &part)?;
                    samples.extend(part);
                }
                drop(input);
                ensure_active(&ctx)?;
                samples.truncate(seconds * 16000);
                if example {
                    let mut book = self
                        .0
                        .examples
                        .lock()
                        .map_err(|_| "Wake storage is unavailable")?;
                    let count = book.entry(owner.clone()).or_default();
                    if count.len() >= 8 {
                        return Err("Save or cancel the eight recorded wake examples".into());
                    }
                    ensure_active(&ctx)?;
                    count.push(samples);
                    Feedback::Note(format!(
                        "{} wake examples recorded. Save after three.",
                        count.len()
                    ))
                } else {
                    let peak = samples.iter().copied().map(f32::abs).fold(0., f32::max);
                    if peak < 0.001 {
                        return Err("No usable microphone sound. Choose another input or check its routing.".into());
                    }
                    let rms = (samples.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>()
                        / samples.len() as f64)
                        .sqrt();
                    Feedback::Note(format!(
                        "Microphone check complete · peak {:.0}% · RMS {:.1}%",
                        peak * 100.,
                        rms * 100.
                    ))
                }
            }
        };
        Ok(Some(Reply::new(result)))
    }
}
pub(super) fn note(ctx: &RunCtx, text: &str) {
    ctx.progress(Progress {
        note: Some(text.into()),
        ..Default::default()
    });
}

pub(in crate::adapter) struct Input {
    listener: Listener,
    #[cfg(target_os = "linux")]
    fd: async_io::Async<std::os::fd::OwnedFd>,
    #[cfg(not(target_os = "linux"))]
    ready: Arc<tokio::sync::Notify>,
    block: Vec<f32>,
    rate: u32,
    ticks: u32,
    sum: f64,
    quality: input::Quality,
    _lease: crate::media::devices::MicrophoneLease,
}
impl Input {
    pub fn open(audio: &Audio, device: Option<String>) -> Result<Self, String> {
        Self::open_for(audio, device, "Fiote")
    }
    pub fn open_for(audio: &Audio, device: Option<String>, owner: &str) -> Result<Self, String> {
        let lease = crate::media::devices::claim_microphone(owner)?;
        #[cfg(target_os = "linux")]
        let (wake, fd) = {
            let wake = Wake::eventfd_always().map_err(|e| e.to_string())?;
            let fd = wake
                .fd()
                .ok_or("Microphone wake unavailable")?
                .try_clone_to_owned()
                .map_err(|e| e.to_string())?;
            let fd = async_io::Async::new(fd).map_err(|e| e.to_string())?;
            (wake, fd)
        };
        #[cfg(not(target_os = "linux"))]
        let (wake, ready) = {
            let ready = Arc::new(tokio::sync::Notify::new());
            let signal = ready.clone();
            (Wake::callback(move || signal.notify_one()), ready)
        };
        let listener = audio.listen(device, 2., Some(wake.clone()));
        listener.notify_at(480);
        Ok(Self {
            _lease: lease,
            listener,
            #[cfg(target_os = "linux")]
            fd,
            #[cfg(not(target_os = "linux"))]
            ready,
            block: vec![0.; 8192],
            rate: 0,
            ticks: 0,
            sum: 0.,
            quality: Default::default(),
        })
    }
    async fn raw(&mut self) -> Result<usize, String> {
        loop {
            match self.listener.state() {
                ListenerState::Failed(e) => return Err(e),
                ListenerState::Live { rate } => {
                    if !(8_000..=192_000).contains(&rate) || (self.rate != 0 && self.rate != rate) {
                        return Err("Microphone sample rate changed or is unsupported".into());
                    }
                    self.rate = rate;
                    if self.listener.lost() > 0 {
                        return Err(
                            "Microphone samples were lost. Retry when input is available.".into(),
                        );
                    }
                    let got = self.listener.read(&mut self.block);
                    if got > 0 {
                        return Ok(got);
                    }
                }
                ListenerState::Opening => (),
            }
            #[cfg(not(target_os = "linux"))]
            self.ready.notified().await;
            #[cfg(target_os = "linux")]
            self.fd
                .read_with(|fd| rustix::io::read(fd, &mut [0u8; 8]).map_err(std::io::Error::from))
                .await
                .map_err(|e| e.to_string())?;
        }
    }
    pub async fn ready(&mut self) -> Result<Vec<f32>, String> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut startup = input::Startup::default();
        loop {
            let n = tokio::time::timeout_at(deadline, self.raw())
                .await
                .map_err(|_| "Microphone did not deliver clean input in five seconds")??;
            if let Some(samples) = startup.push(self.rate, &self.block[..n])? {
                return Ok(resample(
                    self.rate,
                    &mut self.ticks,
                    &mut self.sum,
                    &samples,
                ));
            }
        }
    }
    pub async fn next(&mut self) -> Result<Vec<f32>, String> {
        let n = tokio::time::timeout(Duration::from_secs(3), self.raw())
            .await
            .map_err(|_| "The microphone stopped delivering audio")??;
        let block = &self.block[..n];
        if block.iter().any(|v| !v.is_finite() || v.abs() > 1.) {
            return Err("Invalid microphone input".into());
        }
        self.quality.push(self.rate, block)?;
        Ok(resample(self.rate, &mut self.ticks, &mut self.sum, block))
    }
}
fn resample(rate: u32, ticks: &mut u32, sum: &mut f64, samples: &[f32]) -> Vec<f32> {
    let mut out = Vec::with_capacity(samples.len() * 16_000 / rate as usize + 1);
    for &s in samples {
        let mut remaining = 16_000;
        while remaining > 0 {
            let d = remaining.min(rate - *ticks);
            *sum += f64::from(s) * f64::from(d);
            *ticks += d;
            remaining -= d;
            if *ticks == rate {
                out.push((*sum / f64::from(rate)).clamp(-1., 1.) as f32);
                *sum = 0.;
                *ticks = 0;
            }
        }
    }
    out
}
pub(in crate::adapter) fn encode(samples: &[f32]) -> Result<String, String> {
    if samples.is_empty() || samples.len() > 1_920_000 || samples.iter().all(|s| s.abs() < 0.00001)
    {
        return Err("No usable speech was captured".into());
    }
    input::Quality::default().push(16000, samples)?;
    let mut bytes = std::io::Cursor::new(Vec::new());
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(&mut bytes, spec).map_err(|e| e.to_string())?;
    for &s in samples {
        writer
            .write_sample((s.clamp(-1., 1.) * 32767.) as i16)
            .map_err(|e| e.to_string())?;
    }
    writer.finalize().map_err(|e| e.to_string())?;
    Ok(BASE64.encode(bytes.into_inner()))
}
