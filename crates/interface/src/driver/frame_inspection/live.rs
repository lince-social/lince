//! The explicit grant is for a thumbnail of the selected doorway frame only.
use super::*;
use crate::driver::furnish_room::live::Setup;
use base64::{Engine, prelude::BASE64_STANDARD};
use cell::fiote::{Host, physical_workspace::WorkspaceModel};
use image::ImageEncoder;
use lince_av::feed::{
    FrameMeta,
    decode::Lease,
    vision::{By, Operator, OperatorInfo, THUMB},
};
use lince_content::{
    reactive::RtExt,
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    world::World,
};
use lince_controls::look;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

/// The only serialized camera payload, shared with the live camera operator.
pub(crate) fn thumbnail(samples: &[u8]) -> Result<nucleus::message::MessagePart, String> {
    let [tw, th] = THUMB;
    if samples.len() != (tw * th) as usize {
        return Err("Invalid sample dimensions".into());
    }
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(samples, tw, th, image::ExtendedColorType::L8)
        .map_err(|e| e.to_string())?;
    Ok(nucleus::message::MessagePart::Attachment {
        name: "thumbnail.png".into(),
        mime_type: "image/png".into(),
        data: BASE64_STANDARD.encode(bytes),
    })
}

struct Vision {
    host: Arc<Host>,
    model: WorkspaceModel,
    handle: tokio::runtime::Handle,
    calls: Arc<AtomicUsize>,
    closed: tokio::sync::watch::Receiver<bool>,
    until: std::time::Instant,
}
impl std::fmt::Debug for Vision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vision")
            .field("provider", &self.model.provider)
            .finish()
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    light: String,
    centre: [f64; 2],
    confidence: f64,
}

impl Operator for Vision {
    fn info(&self) -> OperatorInfo {
        OperatorInfo {
            name: "Fiote image".into(),
            version: self.model.provider.clone(),
            runs_on: "Selected image provider".into(),
            ..LightAndObject::default().info()
        }
    }

    fn run(&mut self, lease: &Lease, meta: &FrameMeta, by: By) -> Result<Observation, String> {
        let mut samples = lease.luma_sampled(THUMB).ok_or("Missing luma samples")?;
        let [tw, th] = THUMB;
        let attachment = thumbnail(&samples)?;
        let prompt = "Classify the background light from median 8-bit intensity (under 60 off, under 150 dim, otherwise on). Locate the contrasting square centre in thumbnail pixels from top left, X 0..63 and Y 0..47. Return only JSON with light (off, dim or on), centre [x,y] and confidence (0 to 1).";
        let mut closed = self.closed.clone();
        let attachments = [attachment];
        let response = self.handle.block_on(async {
            tokio::select! {
                biased;
                _ = closed.wait_for(|v| *v) => Err("Thumbnail grant revoked".to_owned()),
                answer = self.host.workspace_reply_checked(&self.model, prompt, &attachments, None, || async {
                    if *self.closed.borrow() || std::time::Instant::now() >= self.until {
                        return Err("Thumbnail grant expired or revoked".into());
                    }
                    self.calls.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
                        .map_err(|_| "Thumbnail grant already spent")?;
                    Ok(())
                }) => answer,
            }
        })?;
        let answer: Answer = serde_json::from_str(&response).map_err(|e| e.to_string())?;
        let light = match answer.light.as_str() {
            "off" => Light::Off,
            "dim" => Light::Dim,
            "on" => Light::On,
            _ => return Err("Unknown light class".into()),
        };
        let [x, y] = answer.centre;
        if !(0.0..=63.).contains(&x)
            || !(0.0..=47.).contains(&y)
            || !(0.0..=1.).contains(&answer.confidence)
        {
            return Err("Out-of-bounds observation".into());
        }
        samples.sort_unstable();
        Ok(Observation {
            source: meta.source,
            sequence: meta.sequence,
            generation: meta.generation,
            capture_ns: meta.capture_ns,
            size: meta.size,
            model: self.model.provider.clone(),
            light,
            level: f64::from(samples[samples.len() / 2]),
            object: Some([
                x * f64::from(meta.size[0]) / f64::from(tw),
                y * f64::from(meta.size[1]) / f64::from(th),
            ]),
            confidence: answer.confidence,
            coverage: "One 64 × 48 luma image, no world mapping".into(),
            by,
        })
    }
}

fn inspect(
    backend: crate::scene_doc::network::Backend,
    thread: String,
    sequence: u64,
    revoke: bool,
    closed: tokio::sync::watch::Receiver<bool>,
    until: std::time::Instant,
) -> Result<String, String> {
    let (handle, host) = backend.provider()?;
    let model = handle.block_on(host.workspace_model(&thread))?;
    let provider = model.provider.clone();
    let calls = Arc::new(AtomicUsize::default());
    let vision = Vision {
        host,
        model,
        handle,
        calls: calls.clone(),
        closed,
        until,
    };
    let mut inspector = Inspector::new(vec![Box::new(vision)], Budget { per_second: 1 });
    let (mut feeds, link, _room) = fixture::feeds().ok_or("Doorway camera unavailable")?;
    let why = |e: Refusal| e.to_string();
    feeds
        .grant(DOORWAY, VISITOR, Access::Pixels)
        .map_err(|e| e.to_string())?;
    fixture::send_doorway(&link, FULL_HD, sequence, sequence);
    feeds.pump(T0);
    let started = std::time::Instant::now();
    let pending = inspector
        .native(&mut feeds, DOORWAY, VISITOR, "Fiote image", T0)
        .map_err(why)?;
    if revoke {
        fixture::send_doorway(&link, FULL_HD, sequence + 1, sequence + 1);
        feeds.pump(T0 + SECOND / 30);
        let before = feeds.pool().held();
        feeds.revoke(DOORWAY, VISITOR).map_err(|e| e.to_string())?;
        let result = inspector.run(&mut feeds, pending, T0 + SECOND / 30);
        return Ok(format!(
            "{provider} · {:?} · provider requests {} · surfaces held {before} → {} · references held {}",
            result.err(),
            calls.load(Ordering::Relaxed),
            feeds.pool().held(),
            feeds.refs_held(DOORWAY)
        ));
    }
    let now = T0.saturating_add(u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX));
    let observation = inspector.run(&mut feeds, pending, now).map_err(why)?;
    Ok(format!(
        "{} · 64 × 48 grayscale PNG · confidence {:.2}\n{}",
        observation.model,
        observation.confidence,
        said(&observation)
    ))
}

pub(crate) fn show(w: &mut World, page: NodeIdx) {
    let Some(settings) = w.ext::<Setup>() else {
        return;
    };
    let fill = || LayoutStyle::default().w(Sizing::Fill(1.));
    look::paragraph(
        w,
        page,
        look::SMALL,
        look::MUTED,
        "For a live Signal, open Camera feeds. Each grant here permits one request with a 64 × 48 grayscale PNG of the synthetic doorway. It expires after two seconds. Set the spending limit with your provider.",
    );
    let thread = look::input(
        w,
        page,
        fill(),
        "Image-capable Fiote conversation UID",
        "",
        64,
    );
    let busy = w.signal(false);
    let (stop, closed) = tokio::sync::watch::channel(false);
    w.on_cleanup(move |_| {
        stop.send_replace(true);
    });
    for (name, seq, revoke) in [
        ("Grant thumbnail for frame 1", 1, false),
        ("Grant thumbnail for frame 31", 31, false),
        ("Grant thumbnail for frame 61", 61, false),
        ("Revoke before inference", 62, true),
    ] {
        let backend = settings.0.clone();
        let closed = closed.clone();
        let status = w.signal(Arc::<str>::from(""));
        look::button(w, page, name, move |w| {
            if w.peek(busy) == Some(true) {
                return;
            }
            let thread = look::field_text(w, thread);
            let backend = backend.clone();
            let closed = closed.clone();
            let until = std::time::Instant::now()
                + std::time::Duration::from_nanos(lince_av::feed::vision::REF_TTL_NS);
            let poster = w.poster();
            w.set(busy, true);
            w.set(status, "Inspecting doorway…".into());
            if std::thread::Builder::new()
                .name("doorway-vision".into())
                .spawn(move || {
                    let report =
                        inspect(backend, thread, seq, revoke, closed, until).unwrap_or_else(|e| e);
                    poster.post(move |w| {
                        if w.peek(status).is_some() {
                            w.set(status, report.into());
                            w.set(busy, false);
                        }
                    });
                })
                .is_err()
            {
                w.set(busy, false);
                w.set(status, "Could not start the image operator".into());
            }
        });
        look::value_label(w, page, fill(), look::BODY, look::INK, name, move |w| {
            w.get(status)
        });
    }
}
