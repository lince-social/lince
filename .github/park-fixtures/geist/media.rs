//! Isolated driver only. The actual Square owns its streams, Stage transport and
//! lifecycle. This tap retains indices, timestamps and counters, never samples.
use super::*;
use engine::geist::Intent;
use nucleus::geist::stream::{Capacity, Lease, Overflow};
use std::sync::OnceLock;

static FINISHED: OnceLock<Value> = OnceLock::new();

pub(super) struct Probe {
    mode: String,
    held: Option<Lease>,
    auxiliary: usize,
    stalling: Option<u32>,
    peak: [usize; 4],
    results: Vec<(u32, u64, u64)>,
    presented: Vec<(u32, usize, u64, u64)>,
}

impl Probe {
    pub(super) fn new(frames: u32) -> Self {
        Self {
            mode: std::env::var("LINCE_GEIST_DISPLAY").unwrap_or_default(),
            held: None,
            auxiliary: 0,
            stalling: None,
            peak: [0; 4],
            results: Vec::with_capacity(frames as usize),
            presented: Vec::with_capacity(frames as usize),
        }
    }

    pub(super) fn attach(&self, pipe: &mut Pipeline) -> Result<(), String> {
        match self.mode.as_str() {
            "multiple" => {
                let [width,height] = pipe.size();
                let queue = Capacity {
                    items: 2, bytes: 2 * u64::from(width) * u64::from(height) * 4,
                    overflow: Overflow::Latest,
                };
                if pipe.video_out.attach("extra-preview".into(),queue).is_ok() {
                    return Err("Extra queued preview exceeded the three-slot reservation".into());
                }
                Ok(())
            }
            "single" | "stalled" | "hidden" => Ok(()),
            _ => Err("Unknown generated source trial".into()),
        }
    }

    pub(super) fn observe(&mut self, pipe: &mut Pipeline, result: &ResultFrame) -> Result<(), String> {
        let index = result.index;
        let time = result.video.description().interval;
        self.results.push((index, time.end_ns, result.completed_ns));
        let video = result.video.bytes().ok_or("Video revoked early")?;
        let sound = result.private_audio.bytes().ok_or("Private audio revoked early")?;
        let [width, height] = pipe.size().map(|n| n as usize);
        let right = 4 * (width - 1);
        let high = matches!(index, 30 | 150 | 270 | 390 | 510);
        let input: i16 = if high { 32767 } else { 64 };
        if time != result.private_audio.description().interval
            || sound.len() != 3200
            || video.len() != width * height * 4
            || video[..4] != [255,180,0,255]
            || video[8..12] != [(width - 3) as u8,0,index as u8,255]
            || video[right..right+4] != [index as u8,(index >> 8) as u8,0,255]
            || result.rising != high
            || (result.score - f64::from(input) / 32767.).abs() > 1e-12
            || result.caption.parse::<u32>() != Ok(index)
            || sound.chunks_exact(4).any(|p| p[..2] != (input/2).to_le_bytes()
                || p[2..] != (-input/2).to_le_bytes())
        {
            return Err("Unexpected generated output".into());
        }
        if self.mode == "multiple" {
            // Synchronous fan-out under the same grant and quota. A second
            // asynchronous queue was refused during admission.
            let other = result.video.clone();
            let bytes = other.resolve(result.video.description(), time.epoch, lince_wire::now_ns(),
                                      result.expires_ns).ok_or("Second consumer missed the picture")?;
            if !other.shares_storage(&result.video)
                || bytes[right..right+2] != (index as u16).to_le_bytes()
                || u32::try_from(self.auxiliary) != Ok(index)
            {
                return Err("Second consumer copied, reordered or lost the picture".into());
            }
            self.auxiliary += 1;
        }
        if self.mode == "stalled" && self.held.is_none() && index >= 8
            && let Ok(held) = pipe.preview()
        {
            if !held.shares_storage(&result.video) {
                return Err("Stalled consumer has wrong frame".into());
            }
            self.stalling = Some(index);
            self.held = Some(held);
        }
        for (peak, depth) in self.peak.iter_mut().zip(pipe.display_slots()) {
            *peak = (*peak).max(depth);
        }
        Ok(())
    }

    pub(super) fn presented(&mut self, index: u32, output: usize, serial: u64, at_ns: u64) {
        self.presented.push((index, output, serial, at_ns));
    }

    pub(super) fn finish(&mut self, pipe: &Pipeline) -> Result<(), String> {
        if self.held.take().is_some_and(|h| h.bytes().is_some()) {
            return Err("Revoked preview remained readable".into());
        }
        let slots = pipe.display_slots();
        if slots != [0;4] {
            return Err("A frame slot outlived release".into());
        }
        FINISHED.set(json!({
            "mode": self.mode, "shared_auxiliary": self.auxiliary,
            "extra_queue_refused":self.mode=="multiple", "pool":pipe.display_memory(),
            "pulse_edges":pipe.stats().pulses, "decoder_readback_bytes":pipe.stats().readback_bytes,
            "stall_index": self.stalling, "peak_slots_at_result": self.peak,
            "slots_after_revoke": slots, "results": self.results,
            "presentations": self.presented,
        })).map_err(|_| "Expected a single session per process".into())
    }
}

fn binding() -> Revision {
    Revision { uid: "display-fixture".into(), revision: 1 }
}

pub(crate) fn subject(w: &World) -> Result<String, String> {
    let registry = w.ext::<Registry>().ok_or("Missing Square registry")?;
    let squares = registry.squares.borrow();
    if squares.len() != 1 { return Err("Expected exactly one Square".into()); }
    let id = *squares.keys().next().ok_or("No Square")?;
    super::super::subject(w, id).ok_or("Missing placement identity".into())
}

pub(crate) fn start(w: &mut World, ci: bool) -> Result<Value, String> {
    let spec = Spec {
        size: [1920,1080],
        hidden: std::env::var("LINCE_GEIST_DISPLAY").as_deref() == Ok("hidden"),
        max_age_ms: if ci { 500 } else { 50 },
        ..Spec::default()
    };
    let call = Call {
        owner: "desktop".into(), subject: subject(w)?, version: 1,
        member: "media/start".into(), part: vec![], args: json!(spec),
    };
    let mut excessive = call.clone();
    excessive.args["size"] = json!([1921,1080]);
    if super::super::handle(w, Intent::Check(excessive), false).is_ok() {
        return Err("Oversize frame was admitted".into());
    }
    let guard = super::super::handle(w, Intent::Check(call.clone()), false)?["guard"].clone();
    let result = super::super::handle(w, Intent::Apply {
        call, guard, binding: binding(), ticket: "generated".into(), expires_at_ms: i64::MAX,
    }, false)?;
    Ok(json!({"result":result,"rgba_bytes":spec.reserved_rgba_bytes()?,"oversize_refused":true}))
}

pub(crate) fn finish(w: &mut World) -> Result<Value, String> {
    let call = Call {
        owner: "desktop".into(), subject: subject(w)?, version: 1,
        member: "media".into(), part: vec![], args: Value::Null,
    };
    let last = super::super::handle(w, Intent::Read(call.clone()), false)?;
    let release = super::super::handle(w, Intent::Release(binding()), false)?;
    let idle = super::super::handle(w, Intent::Read(call), false)?;
    let workers = w.ext::<Registry>().ok_or("Missing registry")?.workers.load(Ordering::Acquire);
    Ok(json!({
        "session":last["session"], "released":release["released_media"],
        "idle":idle["session"]["state"], "workers":workers, "probe":FINISHED.get(),
    }))
}
