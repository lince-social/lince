use super::{Call, Grant, Pipeline, ResultFrame, Revision, Session, Spec, Stats, event, target, MAX_WORKERS};
use lince_content::{jobs::Poster, media::MediaSource};
use lince_wire::{
    Wake,
    media::{self, Layout, MediaClock, PixelFormat, StreamWriter},
    now_ns,
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

struct Permit(Arc<AtomicUsize>);
impl Drop for Permit {
    fn drop(&mut self) { self.0.fetch_sub(1, Ordering::AcqRel); }
}

#[derive(Default, Clone, Copy)]
struct Report {
    state: &'static str,
    sound: Option<super::playback::Counts>,
    setup_ns: u64,
    stats: Stats,
    reserved_bytes: usize,
    processed: Option<u32>,
    latched: Option<u32>,
    score: Option<f64>,
    score_until_ns: u64,
    staged_bytes: u64,
    selected: u64,
    stage_drops: u64,
    worst_latch_delay: u64,
    busy_ns: u64,
    result_p95_ns: Option<u64>,
    latch_p95_ns: Option<u64>,
    total_p95_ns: Option<u64>,
    observed_within_50_ms: u64,
    presented: u64,
    presented_within_50_ms: u64,
    presentation_gaps: u64,
    presentation_p95_ns: Option<u64>,
    completion_p95_ns: Option<u64>,
    last_display: Option<(usize, u64, u32, u64)>,
}

struct Times {
    result: Vec<u64>,
    latch: Vec<u64>,
    total: Vec<u64>,
    presentation: Vec<u64>,
    completion: Vec<u64>,
    uploads: VecDeque<(u64, u32, u64, u64)>,
}

impl Times {
    fn new(frames: u32) -> Self {
        let reserved = || Vec::with_capacity(frames as usize);
        Self {
            result: reserved(), latch: reserved(), total: reserved(),
            presentation: reserved(), completion: reserved(), uploads: VecDeque::with_capacity(64),
        }
    }

    fn publish(&mut self, sample: (u64, u32, u64, u64), report: &mut Report) {
        if self.uploads.len() == 64 {
            self.uploads.pop_front();
            report.presentation_gaps += 1;
        }
        self.uploads.push_back(sample);
    }

    fn presented(&mut self, writer: &mut StreamWriter, report: &mut Report) {
        while let Some(event) = writer.presentation() {
            let displayed = event.picture.sequence;
            while self.uploads.front().is_some_and(|stamp| stamp.0 < displayed) {
                self.uploads.pop_front();
                report.presentation_gaps += 1;
            }
            if self.uploads.front().is_none_or(|stamp| stamp.0 != displayed) {
                continue;
            }
            let Some((_, index, captured, completed)) = self.uploads.pop_front() else { continue };
            if completed > event.at_ns || captured > completed {
                report.presentation_gaps += 1;
                continue;
            }
            report.last_display = Some((event.output, event.serial, index, event.at_ns));
            report.presented += 1;
            report.presented_within_50_ms += u64::from(event.at_ns - captured <= 50_000_000);
            self.presentation.push(event.at_ns - captured);
            self.completion.push(event.at_ns - completed);
        }
    }

    fn detach(&mut self, report: &mut Report) {
        report.presentation_gaps += self.uploads.len() as u64;
        self.uploads.clear();
    }

    fn finish(mut self, report: &mut Report) {
        fn p95(series: &mut [u64]) -> Option<u64> {
            let index = (series.len() * 95).div_ceil(100).checked_sub(1)?;
            Some(*series.select_nth_unstable(index).1)
        }
        self.detach(report);
        report.result_p95_ns = p95(&mut self.result);
        report.latch_p95_ns = p95(&mut self.latch);
        report.total_p95_ns = p95(&mut self.total);
        report.presentation_p95_ns = p95(&mut self.presentation);
        report.completion_p95_ns = p95(&mut self.completion);
    }
}

struct Shared {
    wake: Arc<Wake>,
    closed: AtomicBool,
    finished: AtomicBool,
    visible: AtomicBool,
    report: Mutex<Report>,
    expired_events: AtomicU64,
    pending_events: Arc<AtomicUsize>,
    expires: u64,
    public_scores: bool,
    failed: AtomicBool,
}

pub(super) struct Active {
    pub(super) binding: Revision,
    pub(super) source: MediaSource,
    shared: Arc<Shared>,
    generation: u64,
    spec: Spec,
    withdrawal:Option<Arc<AtomicBool>>,
    mute: Option<lince_av::audio::mixer::OutputStop>,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.mute();
        if let Some(flag)=&self.withdrawal { flag.store(true,Ordering::Release); }
        self.shared.closed.store(true, Ordering::Release);
        self.shared.wake.notify();
    }
}

impl Active {
    pub(super) fn mute(&self) {
        if let Some(voice)=&self.mute {voice.stop();}
    }

    pub(super) fn audible(&self)->bool {
        self.mute.as_ref().is_some_and(|voice|voice.live()) && !self.finished()
    }

    pub(super) fn contains(&self, token:&Arc<AtomicBool>)->bool {
        self.withdrawal.as_ref().is_some_and(|flag|Arc::ptr_eq(flag,token))
    }

    pub(super) fn score_generation(&self) -> Option<String> {
        (self.shared.public_scores && now_ns()<self.shared.expires &&
            !self.shared.closed.load(Ordering::Acquire) && !self.shared.failed.load(Ordering::Acquire))
            .then(||self.generation.to_string())
    }

    pub(super) fn finished(&self) -> bool { self.shared.finished.load(Ordering::Acquire) }
    pub(super) fn visible(&self) -> bool {
        self.shared.visible.load(Ordering::Acquire) && !self.finished() && now_ns() < self.shared.expires
    }

    pub(super) fn set_visible(&self, visible: bool) {
        self.shared.visible.store(visible, Ordering::Release);
        self.shared.wake.notify();
    }

    pub(super) fn read(&self) -> Result<Value, String> {
        let r = *self.shared.report.try_lock().map_err(|_| "Media counters unavailable")?;
        let s = r.stats;
        let scores=self.score_generation().is_some() && now_ns()<r.score_until_ns;
        Ok(json!({
            "state":r.state, "generation":self.generation.to_string(), "visible":self.visible(),
            "settings":self.spec, "source":self.spec.source.as_deref().unwrap_or("generated-v1"),
            "audio":if self.audible() {"authorized output"} else {"private"},
            "playback":r.sound,"retained":false,"setup_ns":r.setup_ns.to_string(),
            "processed":r.processed, "score":scores.then_some(r.score).flatten(),
            "score_until_ns":scores.then(||r.score_until_ns.to_string()), "latched":r.latched,
            "caption":r.latched.filter(|_| self.spec.source.is_none()).map(|n| n.to_string()),
            "selected":r.selected.to_string(),
            "stage_drops":r.stage_drops.to_string(), "staged_bytes":r.staged_bytes.to_string(),
            "wait_for_upload_ns":r.busy_ns.to_string(),
            "max_completion_to_latch_observed_ns":r.worst_latch_delay.to_string(),
            "max_capture_to_completion_ns":s.worst_latency_ns.to_string(),
            "p95_capture_to_completion_ns":r.result_p95_ns.map(|v| v.to_string()),
            "p95_completion_to_latch_observed_ns":r.latch_p95_ns.map(|v| v.to_string()),
            "p95_capture_to_latch_observed_ns":r.total_p95_ns.map(|v| v.to_string()),
            "latches_observed_within_50_ms":r.observed_within_50_ms.to_string(),
            "physical_presentation":"unmeasured",
            "host_presentations":r.presented.to_string(),
            "presented_within_50_ms":r.presented_within_50_ms.to_string(),
            "uploads_without_presentation":r.presentation_gaps.to_string(),
            "p95_capture_to_host_presentation_ns":r.presentation_p95_ns.map(|v| v.to_string()),
            "p95_completion_to_host_presentation_ns":r.completion_p95_ns.map(|v| v.to_string()),
            "last_host_presentation":r.last_display.map(|(output, serial, index, at)| json!({
                "output":output,"serial":serial.to_string(),"index":index,"at_ns":at.to_string(),
            })),
            "max_skew_ns":s.worst_skew_ns.to_string(), "reserved_bytes":r.reserved_bytes.to_string(),
            "passes":s.passes.to_string(), "gaps":s.gaps.to_string(), "refused":s.refused.to_string(),
            "pulses":scores.then(|| s.pulses.to_string()),
            "expired_events":self.shared.expired_events.load(Ordering::Acquire).to_string(),
            "preview":s.preview, "video":s.video, "private_audio":s.audio,
        }))
    }
}

pub(super) fn start(
    poster: Poster,
    subject: String,
    generation: u64,
    binding: Revision,
    spec: Spec,
    workers: Arc<AtomicUsize>,
    grant: Option<Grant>,
) -> Result<Active, String> {
    workers.fetch_update(Ordering::AcqRel, Ordering::Acquire, |count|
        (count < MAX_WORKERS).then_some(count + 1)).map_err(|_| "Media workers are busy")?;
    let permit = Permit(workers);
    let shared = Arc::new(Shared {
        wake: Wake::parked(),
        closed: AtomicBool::new(false),
        finished: AtomicBool::new(false),
        visible: AtomicBool::new(!spec.hidden),
        report: Mutex::new(Report { state: "starting", ..Report::default() }),
        expired_events: AtomicU64::new(0),
        pending_events: Arc::new(AtomicUsize::new(0)),
        expires: grant.as_ref().map_or(u64::MAX, Grant::expires),
        public_scores: grant.as_ref().is_none_or(Grant::scores),
        failed: AtomicBool::new(false),
    });
    let (tx, rx) = mpsc::sync_channel(2);
    let attach = shared.clone();
    let source = MediaSource::new(spec.size, move || {
        if attach.closed.load(Ordering::Acquire) || attach.finished.load(Ordering::Acquire) { return None; }
        let (writer, source) = media::indexed_stream(Arc::new(MediaClock::new()), attach.wake.clone());
        tx.try_send(writer).ok()?;
        attach.wake.notify();
        Some(source)
    });
    let active = Active { binding, generation, source, shared: shared.clone(), spec: spec.clone(),
        mute:grant.as_ref().and_then(|g|g.sound.as_ref()?.restrict_output(g.expires())),
        withdrawal:grant.as_ref().and_then(Grant::withdrawal) };
    thread::Builder::new().name("geist-media".into()).spawn(move || {
        let _permit = permit;
        if run(&shared, spec, generation, rx, poster.clone(), subject.clone(), grant).is_err()
            && let Ok(mut r) = shared.report.lock()
        {
            shared.failed.store(true,Ordering::Release);
            r.state = "failed";
            r.score = None;
        }
        shared.finished.store(true, Ordering::Release);
        if !shared.closed.load(Ordering::Acquire) {
            poster.post(move |w| {
                let call = Call {
                    owner: "desktop".into(), member: "media".into(), version: 1,
                    subject, part: vec![], args: Value::Null,
                };
                if let Ok(square) = target(w, &call)
                    && square.active.borrow().as_ref().is_some_and(|s| Arc::ptr_eq(&s.shared, &shared))
                {
                    square.refresh(w);
                }
            });
        }
    }).map_err(|_| "Could not start the media worker")?;
    Ok(active)
}

/// Only the completed scalar decision crosses Content's mailbox. It can
/// neither read nor re-disclose the underlying audio or video.
fn post_pulse(
    poster: &Poster, shared: &Arc<Shared>, subject: &str, frame: &ResultFrame, payload: Value,
) -> Result<(), String> {
    shared.pending_events.fetch_update(Ordering::AcqRel, Ordering::Acquire, |count|
        (count < 16).then_some(count + 1)).map_err(|_| "Ordered pulse delivery is busy")?;
    let pending = Permit(shared.pending_events.clone());
    let call = Call {
        owner: "desktop".into(), member: "event".into(), version: 1,
        subject: subject.to_owned(), part: vec!["media".into()], args: Value::Null,
    };
    let end = frame.decision.correlation.captured.end_ns;
    let until = frame.expires_ns.min(shared.expires).min(end.saturating_add(500_000_000));
    let current = shared.clone();
    poster.post(move |w| {
        let _pending = pending;
        if current.closed.load(Ordering::Acquire) { return; }
        if now_ns() >= until {
            current.expired_events.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let Ok(square) = target(w, &call) else { return };
        if square.active.borrow().as_ref().is_none_or(|s| !Arc::ptr_eq(&s.shared, &current)) {
            return;
        }
        if let Ok(guard) = event(w, &call) {
            if guard["generation"].is_string() {
                crate::geist::events::emit_timed(w, call, guard, super::EVENTS[0], payload, Some((end,until)));
            }
        }
    });
    Ok(())
}

fn run(
    shared: &Arc<Shared>,
    spec: Spec,
    generation: u64,
    rx: mpsc::Receiver<StreamWriter>,
    poster: Poster,
    subject: String,
    mut grant: Option<Grant>,
) -> Result<(), String> {
    let mut playback=super::playback::Playback::new(grant.as_mut().and_then(|g|g.sound.take()),generation);
    let [width, height] = spec.size;
    let layout = Layout::new(width, height, PixelFormat::Rgba8).ok_or("Invalid preview layout")?;
    let mut captions = if spec.source.is_some() { Some(super::text::Captions::new()?) } else { None };
    let mut times = Times::new(spec.frames);
    let activation = super::Activation {
        generation, epoch: generation, calibration: 1, origin_ns: now_ns(),
    };
    let mut source: Box<dyn Session> = match grant {
        Some(grant) => grant.open(&spec, activation)?,
        None => Box::new(Pipeline::generated(spec.clone(), activation)?),
    };
    // Report setup independently. No acquisition, negotiation or allocation
    // time may be charged against a sample that does not exist yet.
    let ready=now_ns();
    source.pipeline().start_clock(ready)?;
    let mut gate = super::PulseUtterance::new(generation)?;
    let mut report = Report { state: "playing", setup_ns:ready.saturating_sub(activation.origin_ns), reserved_bytes: source.pipeline().reserved_bytes(), ..Report::default() };
    let mut screen = None;
    let mut pending = VecDeque::with_capacity(media::MEMORIES);
    let mut busy_since = None;
    let mut index = 0;
    let mut finish = None;
    loop {
        shared.wake.arm();
        if shared.closed.load(Ordering::Acquire) || now_ns() >= shared.expires { break; }
        while let Ok(mut writer) = rx.try_recv() {
            writer.configure(layout);
            if let Some(old) = screen.as_mut() { times.presented(old, &mut report); }
            times.detach(&mut report);
            screen = Some(writer);
            report.latched = None;
            report.stage_drops += pending.len() as u64;
            pending.clear();
        }
        let now = now_ns();
        if let Some(writer) = screen.as_mut() { times.presented(writer, &mut report); }
        if screen.as_ref().is_some_and(StreamWriter::consumer_gone) {
            times.detach(&mut report);
            screen = None;
            report.latched = None;
            report.stage_drops += pending.len() as u64;
            pending.clear();
        }
        let shown = shared.visible.load(Ordering::Acquire) && screen.as_ref().is_some_and(StreamWriter::shown);
        source.pipeline().preview_enabled(shown)?;
        let mut can_upload = false;
        if let Some(writer) = screen.as_mut() {
            if !shown {
                writer.surrender();
            } else {
                observe(writer, &mut pending, now, &mut report, &mut times);
                can_upload = writer.has_memory();
                if can_upload {
                    if let Some(at) = busy_since.take() {
                        report.busy_ns += now.saturating_sub(at);
                    }
                } else {
                    busy_since.get_or_insert(now);
                }
            }
        }
        if index == spec.frames {
            let until = *finish.get_or_insert_with(|| now.saturating_add(spec.age_ns()).min(shared.expires));
            if pending.is_empty() && times.uploads.is_empty() || !shown || now >= until { break; }
            thread::park_timeout(Duration::from_nanos(until - now));
            shared.wake.disarm();
            continue;
        }
        let end = source.pipeline().interval(index).ok_or("End of session clock")?.end_ns;
        if end > now {
            thread::park_timeout(Duration::from_nanos(end.min(shared.expires).saturating_sub(now)));
            shared.wake.disarm();
            continue;
        }
        shared.wake.disarm();
        match source.next(index) {
            Ok(result) => {
                if shared.closed.load(Ordering::Acquire) || now_ns() >= shared.expires { break; }
                if result.index != index || result.video.description().generation != generation
                    || result.video.description().interval.epoch != generation
                    || now_ns() >= result.expires_ns
                {
                    return Err("Expired or mismatched source window".into());
                }
                playback.submit(&result,index+1==spec.frames);
                report.processed = Some(index);
                report.score = shared.public_scores.then_some(result.score);
                report.score_until_ns = result.expires_ns.min(shared.expires);
                let captured = result.video.description().interval.end_ns;
                times.result.push(result.completed_ns.saturating_sub(captured));
                if let Some(payload) = gate.event(&result, now_ns(), shared.public_scores) {
                    post_pulse(&poster, shared, &subject, &result, payload)?;
                }
                if can_upload && let Some(writer) = screen.as_mut()
                    && let Ok(preview) = source.pipeline().preview()
                    && preview.shares_storage(&result.video)
                    && let Some(pixels) = preview.resolve(preview.description(), generation, now_ns(), result.expires_ns)
                {
                    let sequence = preview.description().sequence;
                    let pts = writer.clock().at(result.completed_ns);
                    let until = result.expires_ns.min(shared.expires);
                    let sent = writer.publish_indexed_before(sequence, pts, until, pixels, |out| {
                        if let Some(painter) = &mut captions {
                            painter.draw(out, spec.size, &result.caption);
                        } else {
                            caption(out, spec.size, &result.caption);
                        }
                    });
                    if sent {
                        if pending.len() == media::MEMORIES {
                            pending.pop_front();
                            report.stage_drops += 1;
                        }
                        pending.push_back((sequence, index, captured, result.completed_ns));
                        times.publish((sequence, index, captured, result.completed_ns), &mut report);
                        report.staged_bytes += pixels.len() as u64;
                    } else {
                        report.stage_drops += 1;
                    }
                }
            }
            Err(_) => {
                if !source.pipeline().active() { return Err("Media source revoked".into()); }
                playback.gap();
                source.pipeline().missing(index);
                report.score = None;
                report.score_until_ns = 0;
            }
        }
        report.sound=playback.counts();
        report.stats = source.pipeline().stats();
        if let Ok(mut current) = shared.report.try_lock() { *current = report; }
        index += 1;
    }
    shared.wake.disarm();
    if (shared.closed.load(Ordering::Acquire) || now_ns() >= shared.expires)
        && let Some(writer) = screen.as_mut()
    {
        writer.seek();
    }
    source.pipeline().revoke();
    playback.finish(||shared.closed.load(Ordering::Acquire) || now_ns()>=shared.expires);
    report.sound=playback.counts();
    if let Some(at) = busy_since { report.busy_ns += now_ns().saturating_sub(at); }
    times.finish(&mut report);
    report.state = "ended";
    report.stage_drops += pending.len() as u64;
    if let Ok(mut current) = shared.report.lock() { *current = report; }
    Ok(())
}

/// The Stage's selection is not a physical presentation timestamp. Keep its
/// observed delay as a separate upper bound and never count skipped captions.
fn observe(
    writer: &StreamWriter,
    pending: &mut VecDeque<(u64, u32, u64, u64)>,
    now: u64,
    report: &mut Report,
    times: &mut Times,
) {
    let Some(selected) = writer.latched_sequence() else { return };
    while pending.front().is_some_and(|(sequence, _, _, _)| *sequence <= selected) {
        let Some((sequence, index, captured, completed)) = pending.pop_front() else { break };
        if sequence == selected {
            report.latched = Some(index);
            report.selected += 1;
            report.worst_latch_delay = report.worst_latch_delay.max(now.saturating_sub(completed));
            times.latch.push(now.saturating_sub(completed));
            times.total.push(now.saturating_sub(captured));
            report.observed_within_50_ms += u64::from(now.saturating_sub(captured) <= 50_000_000);
        } else {
            report.stage_drops += 1;
        }
    }
}

/// Generated captions are unsigned decimal frame numbers. Composite the
/// digits into a small text strip of the upload itself. The Square's saved
/// editable text remains independent and Content never runs per frame.
pub(super) fn caption(out: &mut [u8], size: [u32; 2], text: &str) {
    const DIGITS: [[u8; 5]; 10] = [
        [7,5,5,5,7], [2,6,2,2,7], [7,1,7,4,7], [7,1,7,1,7], [5,5,7,1,1],
        [7,4,7,1,7], [7,4,7,5,7], [7,1,1,1,1], [7,5,7,5,7], [7,5,7,1,7],
    ];
    let [w, h] = size.map(|n| n as usize);
    let scale = (h / 90).clamp(1, 4);
    if w < (4 * text.len() + 1) * scale || h < 8 * scale { return; }
    for (column, digit) in text.bytes().enumerate() {
        if !digit.is_ascii_digit() { return; }
        let glyph = DIGITS[(digit - b'0') as usize];
        for y in 0..5 * scale {
            for x in 0..4 * scale {
                let set = (glyph[y / scale] << (x / scale)) & 4 != 0;
                let i = ((h - 6 * scale + y) * w + (column * 4 + 1) * scale + x) * 4;
                let v = if set { 255 } else { 0 };
                out[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
    }
}
