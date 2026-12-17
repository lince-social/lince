//! Consume only frames admitted by the Ailuros iroh receiver. Its Signal
//! subscription controls demand, authenticates the device and retains just
//! the newest encoded picture. Reframe those bytes for the ESP wire parser.
//!
//! Each turn also takes one leased observation of the head (Ailuros 16): its sensor occurrence,
//! installation, calibration revision, sequence, and the capture mapped into this process's
//! clock with its bound. The verdict shown beside the feed is the whole-interval one — the age
//! plus its bound against the freshness limit, never the midpoint — so a camera that declares no
//! clock uncertainty reads as unusable for control instead of fresh.
//!
//! The stop control is a button of this ordinary panel and the `stop` channel it writes to
//! ([`local_stop`]): it needs no projected view, so losing the projection does not take the stop
//! away.
mod inspection;
#[cfg(test)]
mod offline_tests;
#[cfg(lince_vaapi)]
mod va;
#[cfg(not(lince_vaapi))]
mod va {
    pub(super) fn open() -> Result<Box<dyn lince_av::feed::decode::Decoder>, String> {
        Err("This build has no VA-API adapter. Linux requires libavcodec, libavutil and libva development files.".into())
    }
}
use super::{DOORWAY, FULL_HD, SURFACES};
use crate::driver::furnish_room::live::Setup;
use engine::signal_streams::{Channel, Snapshot};
use lince_av::feed::{
    Access, Binding, Clock, Descriptor, Encoding, Feeds, Image, Known, Motion, Transport, Viewer,
    decode::{Decoder, Pool},
    ingress::{EspWire, MAX_DATA, esp_picture},
    observation::{Reading, SensorRef},
};
use lince_content::{
    image::{ImageFit, ImageKey},
    jobs::Poster,
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    style::{LayoutStyle, Sizing, Visual},
    world::World,
};
use lince_controls::look;
use std::{
    io::{self, Cursor, Read},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

struct Reader<S> {
    snapshot: S,
    chunk: Cursor<Vec<u8>>,
    last: Option<(String, u64)>,
}
impl<S: FnMut() -> Snapshot> Read for Reader<S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.chunk.read(buf)?;
        if n > 0 {
            return Ok(n);
        }
        let snapshot = (self.snapshot)();
        if snapshot.status == "Configuration changed" {
            return Err(io::Error::other("Camera configuration changed"));
        }
        let Some(value) = snapshot.value else {
            return Err(io::ErrorKind::WouldBlock.into());
        };
        let meta = &value.metadata;
        let id = (meta.epoch.clone(), meta.sequence);
        if self.last.as_ref() == Some(&id)
            || value.received.elapsed() >= Duration::from_nanos(lince_av::feed::vision::REF_TTL_NS)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if !value.authenticated_iroh
            || meta.content_type != "image/jpeg"
            || value.bytes.len() > MAX_DATA
        {
            return Err(io::Error::other("Expected an authenticated ESP iroh JPEG"));
        }
        self.last = Some(id);
        self.chunk = Cursor::new(esp_picture(
            &meta.epoch,
            meta.sequence,
            meta.captured_at,
            &meta.content_type,
            &value.bytes,
        ));
        self.chunk.read(buf)
    }
}

struct Ui {
    poster: Poster,
    status: Signal<Arc<str>>,
    key: ImageKey,
}
const PREVIEW: [u32; 2] = [192, 108];
const VIEWERS: [Viewer; 3] = [Viewer(1), Viewer(2), Viewer(3)];
/// The freshness limit a control consumer takes an observation under (Ailuros 16's synthetic
/// 100 ms).
const FRESH_NS: u64 = 100_000_000;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The local stop, reachable without the projected view: it writes to the session's stop channel
/// and reads nothing of the display. `false` when the session has already ended.
pub(crate) fn local_stop(stop: &mpsc::Sender<()>) -> bool {
    stop.try_send(()).is_ok()
}
impl Ui {
    fn update(&self, report: String, preview: Option<Vec<u8>>) {
        let (key, status) = (self.key, self.status);
        self.poster.post(move |w| {
            if w.peek(status).is_some() {
                if let Some(samples) = preview {
                    let rgba: Vec<u8> = samples.into_iter().flat_map(|y| [y, y, y, 255]).collect();
                    w.set_image_pixels(key, PREVIEW, rgba.into());
                }
                w.set(status, report.into());
            }
        });
    }
}

#[derive(Clone)]
struct Camera {
    engine: Arc<engine::Engine>,
    handle: tokio::runtime::Handle,
    signal: String,
    place: u64,
}
impl Camera {
    fn authorized_channel(&self) -> Result<Arc<Channel>, String> {
        self.handle.block_on(self.channel())
    }
    async fn channel(&self) -> Result<Arc<Channel>, String> {
        let settings = self.engine.ailuros_receiver_settings().await.map_err(err)?;
        if !settings.enabled || !settings.iroh {
            return Err("Enable the Cell’s iroh hardware receiver first".into());
        }
        let channel = self
            .engine
            .stream_channel(&self.signal, None)
            .await
            .map_err(err)?;
        if !channel.config.source_url.is_empty() || channel.config.value_type == "scalar" {
            return Err("Select a memory-only camera Signal without an upstream URL".into());
        }
        Ok(channel)
    }

    fn run(
        self,
        ui: &Ui,
        mut stop: mpsc::Receiver<()>,
        mut inspection: inspection::Session,
    ) -> Result<String, String> {
        // A shared Signal can already hold a frame when we subscribe.
        let mut authority = self.engine.watch_query_changes();
        let channel = self.authorized_channel()?;
        let decoder = va::open()?;
        let name = decoder.name().to_owned();
        let upstream = channel.clone();
        let provider = EspWire::new(move || {
            let mut stream = upstream.subscribe().map_err(err)?;
            Ok(Box::new(Reader {
                snapshot: move || stream.updates.borrow_and_update().clone(),
                chunk: Cursor::default(),
                last: None,
            }))
        });
        let input = Arc::new(std::sync::Mutex::new(
            attach(self.place, self.signal.clone(), provider, decoder)?
        ));
        // Advertise the existing receiver without granting another viewer.
        // A separate local consent is required in the selected Square.
        let publication=crate::geist::media::shared::publish(&ui.poster,input.clone(),DOORWAY);
        let started = Instant::now();
        let mut recheck = started;
        let mut last_ui = None;
        let mut tick = Instant::now();
        while matches!(stop.try_recv(), Err(mpsc::error::TryRecvError::Empty)) {
            if recheck.elapsed() >= Duration::from_secs(1)
                || authority.has_changed().unwrap_or(true)
            {
                authority.borrow_and_update();
                let current = self.authorized_channel()?;
                if !Arc::ptr_eq(&current, &channel) {
                    return Err("Camera access changed".into());
                }
                recheck = Instant::now();
            }
            let mut feeds=input.lock().map_err(|_|"The camera session stopped")?;
            let now = lince_wire::now_ns();
            feeds.pump(now);
            inspection.pump(&self, &channel, &mut feeds, now);
            let state = feeds.status(DOORWAY).ok_or("No camera status")?.clone();
            if let lince_av::feed::Status::Failed(reason) = &state {
                return Err(reason.clone());
            }
            if last_ui.as_ref() != Some(&state) || tick.elapsed() >= Duration::from_millis(160) {
                tick = Instant::now();
                last_ui = Some(state.clone());
                let views = VIEWERS
                    .into_iter()
                    .map(|v| feeds.view(DOORWAY, v, now).map_err(err))
                    .collect::<Result<Vec<_>, _>>()?;
                let stats = feeds.stats(DOORWAY).ok_or("Missing camera counters")?;
                let mut report = format!(
                    "{name} · place {} · {state:?}\n{} decoded · {} malformed · {} unsupported · {} dropped",
                    self.place, stats.decoded, stats.malformed, stats.unsupported, stats.dropped
                );
                // One leased observation of the head: identity, calibration revision, sequence,
                // and the capture mapped into this process's clock with its bound. The reference
                // goes straight back: the verdict needs its metadata, not its pixels.
                if let Ok(seen) = feeds.observe(
                    DOORWAY,
                    VIEWERS[0],
                    now,
                    SensorRef::occurrence("Ailuros head").with_unit(&self.signal),
                    "head",
                    FRESH_NS,
                ) {
                    report.push_str(&format!(
                        "\nObservation · {} · calibration {} · sequence {} · {}",
                        seen.sensor.occurrence,
                        seen.calibration,
                        seen.sequence,
                        seen.usable(now, FRESH_NS).reason()
                    ));
                    if let Reading::Frame(reference) = &seen.value {
                        feeds.release_ref(reference);
                    }
                }
                let mut preview = None;
                if let Some(lease) = views[0].pixels.as_ref() {
                    let shared = views
                        .iter()
                        .filter(|v| v.pixels.as_ref().is_some_and(|p| p.same(lease)))
                        .count();
                    let buffer = lease.dma_buf().ok_or("No hardware surface")?;
                    report.push_str(&format!("\n{:?} · generation {} · {shared} viewers on surface {} · linear NV12 dma-buf · pitch {} · offsets {:?}",lease.size(),feeds.generation(DOORWAY).unwrap_or_default(),lease.id(),lease.layout().pitch,buffer.offsets()));
                    preview = lease.luma_sampled(PREVIEW);
                    if preview.is_none() {
                        report.push_str("\nDriver does not allow CPU preview mapping");
                    }
                }
                ui.update(report, preview);
            }
            drop(feeds);
            std::thread::sleep(Duration::from_millis(16));
        }
        drop(publication);
        let mut feeds=input.lock().map_err(|_|"The camera session stopped")?;
        revoke(&mut feeds)
    }
}

fn attach(
    place: u64,
    signal: String,
    provider: EspWire,
    decoder: Box<dyn Decoder>,
) -> Result<Feeds, String> {
    let pool = Pool::new(SURFACES, FULL_HD).ok_or("Invalid camera pool")?;
    let mut feeds = Feeds::new(pool, vec![decoder]);
    let descriptor = Descriptor {
        source: DOORWAY,
        provider: "ailuros.wire".into(),
        camera: "ESP camera".into(),
        view: 0,
        revision: 1,
        binding: Binding {
            place,
            component: None,
            frame: "room".into(),
        },
        pose: Known::Unknown,
        motion: Motion::Static,
        image: Image {
            advertised: FULL_HD,
            delivered: None,
            encoding: Encoding::Jpeg,
            still: false,
            rate: Known::Unknown,
        },
        intrinsics: Known::Unknown,
        shutter: Known::Unknown,
        clock: Clock {
            domain: "ESP wall clock".into(),
            uncertainty_ns: Known::Unknown,
        },
    };
    feeds
        .attach(
            descriptor,
            Transport {
                endpoint: signal,
                credential: None,
            },
            Box::new(provider),
        )
        .map_err(err)?;
    for viewer in VIEWERS {
        feeds.grant(DOORWAY, viewer, Access::Pixels).map_err(err)?;
    }
    Ok(feeds)
}

fn revoke(feeds: &mut Feeds) -> Result<String, String> {
    for viewer in VIEWERS {
        feeds.revoke(DOORWAY, viewer).map_err(err)?;
    }
    Ok(format!(
        "Revoked · {} held surfaces · {} frame references",
        feeds.pool().held(),
        feeds.refs_held(DOORWAY)
    ))
}

pub(crate) fn show(w: &mut World, page: NodeIdx) {
    use image::ImageEncoder;
    let Some(setup) = w.ext::<Setup>() else {
        return;
    };
    let fill = || LayoutStyle::default().w(Sizing::Fill(1.));
    let status = w.signal(Arc::<str>::from(
        "Waiting for an authenticated Ailuros camera.",
    ));
    look::paragraph(
        w,
        page,
        look::SMALL,
        look::MUTED,
        "Enable the Cell’s iroh hardware receiver and select an enrolled JPEG camera Signal. The three local viewers share one surface. The preview samples its luma plane.",
    );
    let signal = look::input(w, page, fill(), "Camera Signal UID", "", 64);
    let place = look::input(w, page, fill(), "Place number", "", 24);
    w.part_key(signal,"geist-authority");
    w.part_key(place,"geist-authority");
    let mut png = Vec::new();
    let blank = vec![0; PREVIEW[0] as usize * PREVIEW[1] as usize];
    if image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&blank, PREVIEW[0], PREVIEW[1], image::ExtendedColorType::L8)
        .is_err()
    {
        return;
    }
    let key = w.image_from_bytes(png.into());
    let [tw, th] = lince_av::feed::vision::THUMB;
    let mut preview = Vec::new();
    if image::codecs::png::PngEncoder::new(&mut preview)
        .write_image(
            &vec![0; (tw * th) as usize],
            tw,
            th,
            image::ExtendedColorType::L8,
        )
        .is_err()
    {
        return;
    }
    let image = w.image_from_bytes(preview.into());
    w.image(
        page,
        LayoutStyle::default().fixed(192., 108.),
        Visual::NONE,
        key,
        ImageFit::Contain,
    );
    let running = std::rc::Rc::new(std::cell::RefCell::new(None::<mpsc::Sender<()>>));
    let controls = inspection::show(w, page, setup.0.clone(), image);
    let inspect = controls.clone();
    let start = running.clone();
    let attach=look::button(w, page, "Attach camera and grant three views", move |w| {
        if start.borrow().as_ref().is_some_and(|tx| !tx.is_closed()) {
            return;
        }
        let (Some(handle), Some(engine)) = (setup.0.runtime(), setup.0.engine()) else {
            return;
        };
        let signal = look::field_text(w, signal);
        let Ok(place) = look::field_text(w, place).parse::<u64>() else {
            w.set(status, "Enter a numeric place ID".into());
            return;
        };
        if place == 0 || !nucleus::valid_uid(&signal, "r") {
            w.set(status, "Select a place and camera Signal UID".into());
            return;
        }
        let camera = Camera {
            engine,
            handle,
            signal,
            place,
        };
        let ui = Ui {
            poster: w.poster(),
            status,
            key,
        };
        let (tx, rx) = mpsc::channel(1);
        *start.borrow_mut() = Some(tx);
        let (requests, queue) = mpsc::channel(1);
        *inspect.sender.borrow_mut() = Some(requests);
        let session = inspection::Session::new(queue);
        let blank = blank.clone();
        if std::thread::Builder::new()
            .name("camera-vaapi".into())
            .spawn(move || {
                let report = camera.run(&ui, rx, session).unwrap_or_else(|e| e);
                ui.update(report, Some(blank));
            })
            .is_err()
        {
            w.set(status, "Could not start the camera worker".into());
        }
    });
    w.part_key(attach,"geist-authority");
    look::paragraph(w,page,look::SMALL,look::MUTED,
        "You can grant one extra silent view in a Square’s Authorized video and sound editor. Revoking here also stops that view.");
    let revoke=look::button(w, page, "Revoke all three views", move |_| {
        controls.stop();
        if let Some(tx) = running.borrow().as_ref() {
            // The local stop: this panel's own channel, reached without the projected view.
            local_stop(tx);
        }
    });
    w.part_key(revoke,"geist-authority");
    look::value_label(
        w,
        page,
        fill(),
        look::BODY,
        look::INK,
        "Live camera",
        move |w| w.get(status),
    );
}
