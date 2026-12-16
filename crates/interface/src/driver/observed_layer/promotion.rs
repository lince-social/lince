//! Promote an adopted ground observation in either of two scratch scenarios.
//! The source document and its attribution remain unchanged. The fixture gives
//! one *footprint* and no class or height. Its projected sample cells form a
//! small source cut shared by both views, without retaining any luma samples.
use super::super::spatial_sample::{Scene, cube};
use super::{AGENT, Camera, Desk, Layer, ModelStore, OPERATOR, fixture, metres, once};
use lince_content::{
    reactive::RtExt,
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    world::World,
};
use lince_controls::look;
use lince_laboratory::geist::{
    Digest, digest, short,
    site::survey::{Capture, GroundSurvey, Override, Scenario, Windows, to_site},
};
use lince_wire::scale::ScaleView;
use lince_world::splat::SplatFrame;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::Path,
    sync::{Arc, Mutex},
};

const SIZE: [u32; 2] = [640, 340];
const HEIGHT: f64 = 0.45;
const AGE_NS: u64 = 1_000_000_000;
const ORIGIN: [f64; 3] = [0.; 3];
const MAX_BOOK: usize = 128 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Edit {
    Observed,
    Promote,
    West,
    North,
    Remove,
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Open,
    Edit(Edit),
    Other,
    Undo,
    Camera,
    Detail,
    Reopen,
    Refresh,
    Close,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Branch {
    scene: Scenario,
    edit: Edit,
    undo: Vec<Edit>,
}

/// One independently observed candidate. Authored branches stay pinned until
/// the operator has reviewed identity, pose and masks under the new window.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recent {
    pin: Capture,
    at_m: [f64; 3],
    sigma_m: [f64; 2],
    confidence: f64,
    captured_us: u64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    pin: Capture,
    recent: Option<Recent>,
    slot: String,
    branches: [Branch; 2],
    active: usize,
    overhead: bool,
    coarse: bool,
}

struct Session {
    dir: tempfile::TempDir,
    source: Source,
    book: Book,
    saved: Digest,
}

struct Source {
    survey: GroundSurvey,
    occurrence: u64,
    receipt: u64,
    table_m: [f64; 3],
    // The mask addresses the adopted region's integer sample cells. IDs live
    // under the window digest, while draw keys are indices local to one cut.
    bounds: [[u32; 2]; 2],
    ids: BTreeSet<u64>,
}

struct Picture {
    view: Arc<ScaleView>,
    status: String,
}

fn problem(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn camera() -> Result<Camera, String> {
    let mut camera = fixture::camera();
    camera
        .recalibrate(Some(fixture::calibration()))
        .map_err(problem)?;
    camera
        .recalibrate(Some(fixture::moved_calibration()))
        .map_err(problem)?;
    Ok(camera)
}

fn key(value: &str) -> u64 {
    let hash = digest(value.as_bytes());
    u64::from_le_bytes(hash[..8].try_into().expect("digest prefix")).max(1)
}

fn pixel(x: u32, y: u32) -> u64 {
    u64::from(y) * u64::from(fixture::WIDTH) + u64::from(x) + 1
}

fn capture(dir: &Path) -> Result<Book, String> {
    let (doc, ids) = fixture::observed_room();
    let mut store = ModelStore::create_dir(&dir.join("store"), doc).map_err(problem)?;
    let mut desk = Desk::default();
    let grant = desk
        .furnish(&store, OPERATOR, AGENT, fixture::grant(&ids), 8)
        .map_err(problem)?;
    let camera = camera()?;
    let frames = fixture::window();
    let start = frames.first().ok_or("Empty capture")?;
    let end = frames.last().ok_or("Empty capture")?;
    let end_ns = (end.at_us + end.readout_us + end.exposure_us) * 1000;
    let calibration = camera.calibration().ok_or("Missing calibration")?;
    let ground = |u, v| calibration.ground(u, v).ok_or("Camera misses floor");
    let [x0, z0] = ground(0., 0.)?;
    let [x1, z1] = ground(camera.width as f64, camera.height as f64)?;
    let [lo, hi] = fixture::FLOOR;
    let mm = |x: f64| (x * 1000.).round() as i64;
    // Both time values come from the same generated clock.
    let pin = Capture {
        digest: Windows::fingerprint(&frames),
        camera: camera.id.to_string(),
        domain: start.domain.to_string(),
        exposure_ns: [start.at_us * 1000, end_ns],
        received_ns: end_ns,
        offset_ns: 0,
        sync_error_ns: 0,
        calibration: camera.generation(),
        grant: key(&grant.id),
        coverage_mm: [
            [mm(x0.max(lo[0])), mm(-z1.min(hi[1]))],
            [mm(x1.min(hi[0])), mm(-z0.max(lo[1]))],
        ],
    };
    let mut queue = Windows::new(&camera, pin.grant, AGE_NS);
    queue.offer(pin, frames, end_ns)?;
    let (pin, frames) = queue.take(end_ns).ok_or("Window unavailable")?;
    let observed = once(&store, ids.room, &camera, &frames)?;
    drop(frames);
    if !queue.complete(&pin, end_ns) {
        return Err("Stale observation".into());
    }
    let layer = observed
        .adopt(&mut desk, &mut store, &grant.id, &camera, ids.proxy_part)
        .map_err(problem)?;
    let slot = layer
        .slots
        .first()
        .ok_or("No adopted footprint")?
        .to_string();
    layer.save(&dir.join("layer")).map_err(problem)?;
    desk.save(&dir.join("desk")).map_err(problem)?;
    store.snapshot().map_err(problem)?;
    let branches = std::array::from_fn(|_| Branch {
        scene: Scenario::new(&pin),
        edit: Edit::Observed,
        undo: Vec::new(),
    });
    Ok(Book {
        pin,
        recent: None,
        slot,
        branches,
        active: 0,
        overhead: false,
        coarse: false,
    })
}

/// Acquire a subsequent synthetic camera window on the worker. Shift the
/// subject two columns in alternating directions in the rendered observation,
/// then re-run the detector and calibration. Keep only the newest derivative.
fn refresh(dir: &Path, book: &Book) -> Result<Recent, String> {
    Source::load(dir, book)?;
    let layer = Layer::open(&dir.join("layer")).map_err(problem)?;
    let (store, _) = ModelStore::open_dir(&dir.join("store")).map_err(problem)?;
    let camera = camera()?;
    let prior = book.recent.as_ref().map_or(&book.pin, |o| &o.pin);
    let start = prior.received_ns / 1000 + 70_000;
    let mut frames = vec![
        fixture::frame(start, 0, false),
        fixture::frame(start + 100_000, 0, true),
    ];
    let [x, y] = fixture::OBJECT;
    let side = fixture::OBJECT_SIDE;
    let stride = fixture::WIDTH as usize;
    for j in y..y + side {
        let slice = &mut frames[1].luma[j * stride + x - 2..j * stride + x + side + 2];
        if (start / 200_000).is_multiple_of(2) {
            slice.rotate_left(2);
        } else {
            slice.rotate_right(2);
        }
    }
    let now = (start + 100_000 + fixture::EXPOSURE_US + fixture::READOUT_US)
        .checked_mul(1000)
        .ok_or("Capture clock exhausted")?;
    let mut pin = book.pin.clone();
    pin.exposure_ns = [start * 1000, now];
    pin.received_ns = now;
    pin.digest = Windows::fingerprint(&frames);
    let mut queue = Windows::new(&camera, pin.grant, AGE_NS);
    queue.offer(pin, frames, now)?;
    let (pin, frames) = queue.take(now).ok_or("Window unavailable")?;
    let observed = once(&store, layer.observed.target, &camera, &frames)?;
    drop(frames);
    let [candidate] = observed.proxies.as_slice() else {
        return Err("Unresolved footprint. Keep the pinned observation.".into());
    };
    if !queue.complete(&pin, now)
        || observed.revision != store.revision()
        || observed.calibration != Some(pin.calibration)
    {
        return Err("Stale camera candidate".into());
    }
    Ok(Recent {
        pin,
        at_m: to_site(candidate.at.map(|c| c.metres), ORIGIN),
        sigma_m: candidate.sigma,
        confidence: candidate.confidence,
        captured_us: candidate.captured_us,
    })
}

impl Source {
    fn load(dir: &Path, book: &Book) -> Result<Self, String> {
        let layer = Layer::open(&dir.join("layer")).map_err(problem)?;
        let desk = Desk::open(&dir.join("desk")).map_err(problem)?;
        let (store, _) = ModelStore::open_dir(&dir.join("store")).map_err(problem)?;
        let camera = camera()?;
        let survey = GroundSurvey::from_layer(&layer, &camera, ORIGIN)?;
        let [proxy] = survey.proxies.as_slice() else {
            return Err("Expected one observed object".into());
        };
        let [region] = layer.observed.regions.as_slice() else {
            return Err("Ambiguous footprint".into());
        };
        let [receipt] = layer.receipts.as_slice() else {
            return Err("Missing adoption receipt".into());
        };
        let grant = receipt
            .delegation
            .as_ref()
            .and_then(|id| desk.delegation(id))
            .ok_or("Missing furnishing delegation")?;
        let doc = store.document();
        let pin = &book.pin;
        // Historical reopen checks the time at admission. It never converts
        // this archived window into a fresh observation for the current world.
        if book.active >= 2
            || grant.revoked
            || key(&grant.id) != pin.grant
            || !grant.covers(doc, proxy.slot)
            || !desk.history().contains(receipt)
            || pin.camera != survey.camera
            || pin.domain != survey.clock
            || !pin.current(survey.generation, pin.grant, pin.received_ns, AGE_NS)
            || book.recent.as_ref().is_some_and(|o| {
                let p = &o.pin;
                p.camera != pin.camera
                    || p.domain != pin.domain
                    || p.coverage_mm != pin.coverage_mm
                    || p.exposure_ns[0] <= pin.exposure_ns[1]
                    || !p.current(survey.generation, pin.grant, p.received_ns, AGE_NS)
                    || !(p.exposure_ns[0]..=p.exposure_ns[1])
                        .contains(&o.captured_us.saturating_mul(1000))
                    || !o.at_m.iter().all(|v| v.is_finite())
                    || !o.sigma_m.iter().all(|s| s.is_finite() && *s > 0.)
                    || !(0.0..=1.).contains(&o.confidence)
            })
            || proxy.slot.to_string() != book.slot
            || doc
                .placements
                .get(&proxy.slot)
                .is_none_or(|p| to_site(p.pose.metres(), ORIGIN) != proxy.at_m)
        {
            return Err("The saved capture, permission or adopted placement changed.".into());
        }
        let table = doc
            .placements
            .iter()
            .find(|(slot, p)| **slot != proxy.slot && p.parent == Some(layer.observed.target))
            .ok_or("Missing authored table")?
            .1;
        let table_m = to_site(table.pose.metres(), ORIGIN);
        let lo = region.lo.map(|x| x.floor() as u32);
        let hi = region.hi.map(|x| x.ceil() as u32);
        if hi[0] > camera.width || hi[1] > camera.height || lo[0] >= hi[0] || lo[1] >= hi[1] {
            return Err("Region outside image".into());
        }
        let ids = (lo[1]..hi[1])
            .flat_map(|y| (lo[0]..hi[0]).map(move |x| pixel(x, y)))
            .collect();
        Ok(Self {
            survey,
            occurrence: key(&book.slot),
            receipt: receipt.receipt.seq,
            table_m,
            bounds: [lo, hi],
            ids,
        })
    }

    fn replacement(&self, edit: Edit) -> Override {
        let proxy = &self.survey.proxies[0];
        let [width, depth] = proxy.footprint_m;
        let mut at_m = proxy.at_m;
        match edit {
            Edit::West => at_m[0] -= 1.,
            Edit::North => at_m[1] += 1.,
            _ => {}
        }
        Override {
            occurrence: self.occurrence,
            at_m,
            extent_m: [width, depth, HEIGHT],
            suppressed: self.ids.clone(),
            removed: edit == Edit::Remove,
        }
    }

    fn change(&self, branch: &mut Branch, edit: Edit, pin: &Capture) -> Result<(), String> {
        if edit == Edit::Observed {
            branch.scene.undo(self.occurrence)?;
        } else {
            branch.scene.replace(pin, self.replacement(edit))?;
        }
        branch.edit = edit;
        Ok(())
    }
}

impl Session {
    fn open() -> Result<Self, String> {
        let dir = tempfile::tempdir().map_err(problem)?;
        let book = capture(dir.path())?;
        let source = Source::load(dir.path(), &book)?;
        let saved = Self::save(dir.path(), &book)?;
        Ok(Self {
            dir,
            source,
            book,
            saved,
        })
    }

    fn save(dir: &Path, book: &Book) -> Result<Digest, String> {
        let bytes = serde_json::to_vec(book).map_err(problem)?;
        if bytes.len() > MAX_BOOK {
            return Err("Scenario history full".into());
        }
        let temp = dir.join("pending");
        std::fs::write(&temp, &bytes).map_err(problem)?;
        std::fs::rename(temp, dir.join("scenarios")).map_err(problem)?;
        Ok(digest(&bytes))
    }

    fn act(&mut self, action: Action) -> Result<Picture, String> {
        if action == Action::Reopen {
            let path = self.dir.path().join("scenarios");
            if std::fs::metadata(&path).map_err(problem)?.len() > MAX_BOOK as u64 {
                return Err("Invalid scenario size".into());
            }
            let bytes = std::fs::read(path).map_err(problem)?;
            if digest(&bytes) != self.saved {
                return Err("Scenario receipt no longer matches".into());
            }
            let book: Book = serde_json::from_slice(&bytes).map_err(problem)?;
            let source = Source::load(self.dir.path(), &book)?;
            let picture = source.draw(&book)?;
            self.source = source;
            self.book = book;
            return Ok(picture);
        }
        let mut book = self.book.clone();
        let branch = &mut book.branches[book.active];
        match action {
            Action::Edit(next) if branch.edit != next => {
                if branch.undo.len() == 32 {
                    branch.undo.remove(0);
                }
                branch.undo.push(branch.edit);
                self.source.change(branch, next, &book.pin)?;
            }
            Action::Undo => {
                let next = branch.undo.pop().ok_or("No earlier edit in this branch")?;
                self.source.change(branch, next, &book.pin)?;
            }
            Action::Refresh => book.recent = Some(refresh(self.dir.path(), &book)?),
            Action::Other => book.active = 1 - book.active,
            Action::Camera => book.overhead = !book.overhead,
            Action::Detail => book.coarse = !book.coarse,
            _ => return self.source.draw(&book),
        }
        let picture = self.source.draw(&book)?;
        self.saved = Self::save(self.dir.path(), &book)?;
        self.book = book;
        Ok(picture)
    }
}

// Both levels are derived from the calibrated region. A coarse sample keeps
// all of its constituent keys, so the same mask applies through a zoom change.
struct Sample {
    members: Vec<u64>,
    centre: [f64; 3],
    size: [f32; 3],
}

struct Cut {
    samples: Vec<Sample>,
    frame: SplatFrame,
    masked: usize,
}

impl Source {
    fn cut(&self, pin: &Capture, scene: &Scenario, coarse: bool) -> Result<Cut, String> {
        let camera = camera()?;
        let cal = camera.calibration().ok_or("Missing camera calibration")?;
        let [lo, hi] = self.bounds;
        let step: u32 = if coarse { 2 } else { 1 };
        let mut samples = Vec::new();
        for y in (lo[1]..hi[1]).step_by(step as usize) {
            for x in (lo[0]..hi[0]).step_by(step as usize) {
                let (end_x, end_y) = ((x + step).min(hi[0]), (y + step).min(hi[1]));
                let [a, b] = cal.ground(x as f64, y as f64).ok_or("Missing ground ray")?;
                let [c, d] = cal
                    .ground(end_x as f64, end_y as f64)
                    .ok_or("Missing ground ray")?;
                samples.push(Sample {
                    members: (y..end_y)
                        .flat_map(|v| (x..end_x).map(move |u| pixel(u, v)))
                        .collect(),
                    centre: to_site([(a + c) * 0.5, 0.012, (b + d) * 0.5], ORIGIN),
                    size: [
                        (c - a).abs() as f32 * 0.93,
                        (d - b).abs() as f32 * 0.93,
                        0.02,
                    ],
                });
            }
        }
        let n = u32::try_from(samples.len()).map_err(problem)?;
        let mut frame = SplatFrame {
            cut: vec![0],
            order: (0..n).collect(),
            n,
            pred_fragments: 0.,
            per_tier: Default::default(),
            missing: vec![],
            camera: None,
            depth_ref: 0.,
        };
        let masked = scene.mask_frame(pin, &mut frame, |i| {
            samples.get(i as usize).map(|s| s.members.as_slice())
        })?;
        Ok(Cut {
            samples,
            frame,
            masked,
        })
    }

    fn draw(&self, book: &Book) -> Result<Picture, String> {
        let branch = &book.branches[book.active];
        let observed = branch.scene.follows_capture(self.occurrence);
        let p = &self.survey.proxies[0];
        let cut = self.cut(&book.pin, &branch.scene, book.coarse)?;
        let mut contacts = branch.scene.contacts();
        let contact = contacts.next();
        // The visual mask, the picked occurrence and the contact proxy all
        // come from one revision. A mismatched cut is refused before display.
        if observed != (branch.edit == Edit::Observed)
            || cut.frame.order.len() != if observed { cut.samples.len() } else { 0 }
            || contacts.next().is_some()
            || contact.is_some() != !matches!(branch.edit, Edit::Observed | Edit::Remove)
            || contact.is_some_and(|o| {
                o.occurrence != self.occurrence || o.at_m != self.replacement(branch.edit).at_m
            })
        {
            return Err("Mask, placement and contact disagree. Reopen the source.".into());
        }
        let mut scene = Scene::default();
        let [lo, hi] = fixture::FLOOR;
        let middle = [(lo[0] + hi[0]) * 0.5, -(lo[1] + hi[1]) * 0.5, 0.];
        scene.add(
            cube(),
            [middle[0], middle[1], -0.06],
            [(hi[0] - lo[0]) as f32, (hi[1] - lo[1]) as f32, 0.10],
            0xff635346,
        );
        let [[west, south], [east, north]] = book
            .pin
            .coverage_mm
            .map(|row| row.map(|v| v as f64 / 1000.));
        scene.add(
            cube(),
            [(west + east) * 0.5, (north + south) * 0.5, -0.006],
            [(east - west) as f32, (north - south) as f32, 0.012],
            0xff928375,
        );
        for i in 0..=4 {
            scene.line(
                [i as f64, 0., 0.001],
                [i as f64, -5., 0.001],
                0.009,
                0xffb8aca0,
            );
        }
        for j in 0..=5 {
            scene.line(
                [0., -(j as f64), 0.001],
                [4., -(j as f64), 0.001],
                0.009,
                0xffb8aca0,
            );
        }
        // A cross marks the authored table location. Its shape is unspecified.
        let [x, y, z] = self.table_m;
        scene.line(
            [x - 0.14, y, z + 0.02],
            [x + 0.14, y, z + 0.02],
            0.03,
            0xfff2f0ea,
        );
        scene.line(
            [x, y - 0.14, z + 0.02],
            [x, y + 0.14, z + 0.02],
            0.03,
            0xfff2f0ea,
        );
        for &i in &cut.frame.order {
            let sample = &cut.samples[i as usize];
            scene.add(cube(), sample.centre, sample.size, 0xffffd15e);
        }
        let [ox, oy, oz] = p.at_m;
        if !observed {
            let [w, h] = p.footprint_m;
            for k in 0..7 {
                let dx = (k as f64 - 3.) / 8.;
                scene.line(
                    [ox + dx * w, oy - 0.48 * h, oz + 0.01],
                    [ox + (dx + 0.1) * w, oy + 0.48 * h, oz + 0.01],
                    0.018,
                    0xff49aeff,
                );
            }
        }
        if let Some(o) = contact {
            let [a, b, c] = o.at_m;
            scene.add(
                cube(),
                [a, b, c + 0.5 * o.extent_m[2]],
                o.extent_m.map(|n| n as f32),
                0xff8fe271,
            );
        }
        let hit = |at: [f64; 3]| {
            if let Some(o) = contact {
                (0..2).all(|k| (o.at_m[k] - at[k]).abs() <= o.extent_m[k] * 0.5)
            } else {
                observed && (0..2).all(|k| (p.at_m[k] - at[k]).abs() <= p.footprint_m[k] * 0.5)
            }
        };
        let detail = if book.coarse { "2 × 2" } else { "1 × 1" };
        let pick = match contact {
            Some(o) => format!(
                "Proxy at {} m · pick {} · assumed height {HEIGHT} m",
                metres(o.at_m),
                hit(o.at_m)
            ),
            None if observed => "Measured footprint · height unknown".into(),
            None => "Removed in this branch · no proxy".into(),
        };
        // Show the coarser cut at a wider field of view. Its aggregate keys
        // must obey the same replacement mask as the close-up samples.
        let view = if book.overhead {
            scene.view(SIZE, [2., -2.55, 6.6], middle, if book.coarse { 1.02 } else { 0.82 })
        } else {
            scene.view(SIZE, [5.7, -7.4, 4.5], middle, if book.coarse { 0.98 } else { 0.78 })
        };
        let mut status = format!(
            "Scenario {} · revision {} · A {:?} · B {:?}\n{} · {} · generation {} · {} µs · {:.1}% outside coverage\nCapture {} · entry {} · slot {}\nSurvey east, north, up {} m · 1σ {:.3} × {:.3} m\n{pick}\n{detail} cut · {} drawn · {} masked · pick at source {} · {} scenario contacts",
            if book.active == 0 { "A" } else { "B" },
            branch.scene.revision,
            book.branches[0].edit,
            book.branches[1].edit,
            self.survey.camera,
            self.survey.clock,
            self.survey.generation,
            p.captured_us,
            self.survey.unknown * 100.,
            short(book.pin.digest),
            self.receipt,
            book.slot,
            metres(p.at_m),
            p.ellipse_m[0],
            p.ellipse_m[1],
            cut.frame.n,
            cut.masked,
            hit(p.at_m),
            usize::from(contact.is_some()),
        );
        if let Some(recent) = &book.recent {
            status.push_str(&format!("\nLater window {} · {} µs · candidate {} m · 1σ {:.3} × {:.3} m · confidence {:.2}\nReview required. A and B retain the original capture.",
                short(recent.pin.digest),recent.captured_us,metres(recent.at_m),recent.sigma_m[0],recent.sigma_m[1],recent.confidence));
        }
        Ok(Picture { view, status })
    }
}

/// A private exercise in the native Laboratory. Only a finished view and
/// bounded provenance text cross to Content. Disk and camera work stay off it.
pub fn controls(w: &mut World, page: NodeIdx) {
    let session = Arc::new(Mutex::new(None::<Session>));
    let picture = w.signal(None::<Arc<ScaleView>>);
    let status = w.signal(Arc::<str>::from(
        "Open a synthetic ceiling-camera observation to edit two private scenarios.",
    ));
    let busy = w.signal(false);
    let row = look::wrap_row(w, page);
    let button = move |w: &mut World, row: NodeIdx, label: &str, action: Action| {
        let session = session.clone();
        look::button(w, row, label, move |w| {
            if w.peek(busy) != Some(false) {
                return;
            }
            w.set(busy, true);
            w.set(status, Arc::from("Preparing observed layer…"));
            let poster = w.poster();
            let shared = session.clone();
            let job = std::thread::Builder::new()
                .name("observed-scenario".into())
                .spawn(move || {
                    let result: Result<Option<Picture>, String> = (|| {
                        let mut guard = shared
                            .lock()
                            .map_err(|_| "Observation session interrupted")?;
                        if action == Action::Close {
                            *guard = None;
                            return Ok(None);
                        }
                        if action == Action::Open && guard.is_none() {
                            *guard = Some(Session::open()?);
                        }
                        let session = guard.as_mut().ok_or("Open the observed layer first.")?;
                        session.act(action).map(Some)
                    })();
                    poster.post(move |w| {
                        if w.peek(busy).is_none() {
                            return;
                        }
                        let text = match result {
                            Ok(Some(p)) => {
                                w.set(picture, Some(p.view));
                                p.status
                            }
                            Ok(None) => {
                                w.set(picture, None);
                                "Closed both scratch scenarios.".into()
                            }
                            Err(why) => why,
                        };
                        w.set(status, Arc::from(text));
                        w.set(busy, false);
                    });
                });
            if job.is_err() {
                w.set(busy, false);
                w.set(status, Arc::from("The observation thread could not start."));
            }
        });
    };
    button(w, row, "Open captured object", Action::Open);
    look::value_label(
        w,
        page,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::BODY,
        look::INK,
        "Captured scene provenance",
        move |w| w.get(status),
    );
    look::keyed(
        w,
        page,
        move |w| w.get(picture).map(|_| ()).into_iter().collect(),
        move |w, parent, _| {
            let body = look::column(w, parent, 5.);
            let layer = w.scale_layer(body, SIZE);
            w.effect(move |w| {
                if let Some(view) = w.get(picture) {
                    w.update_scale_view(layer, view);
                }
            });
            look::paragraph(
                w,
                body,
                look::SMALL,
                look::MUTED,
                "Blue samples show the measured footprint. Green shows an assumed box. Amber stripes mark revealed ground with unknown appearance. The cross marks the table anchor. Grid spacing is one metre.",
            );
            let bar = look::wrap_row(w, body);
            for (label, action) in [
                ("Promote footprint", Action::Edit(Edit::Promote)),
                ("Move 1 m west", Action::Edit(Edit::West)),
                ("Move 1 m north", Action::Edit(Edit::North)),
                ("Remove proxy", Action::Edit(Edit::Remove)),
                ("Undo proxy edit", Action::Undo),
                ("Restore capture", Action::Edit(Edit::Observed)),
                ("Switch scenario", Action::Other),
                ("Switch camera", Action::Camera),
                ("Change detail", Action::Detail),
                ("Refresh synthetic camera", Action::Refresh),
                ("Reopen scenarios", Action::Reopen),
                ("Close capture", Action::Close),
            ] {
                button(w, bar, label, action);
            }
            body
        },
    );
}

#[cfg(test)]
mod pixels;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_switch_reopen_and_restore_keep_one_occurrence() {
        let mut session = Session::open().unwrap();
        let original = session.source.survey.proxies[0].at_m;
        let before = session.act(Action::Open).unwrap();
        assert!(before.status.contains("64 drawn · 0 masked"));
        session.act(Action::Edit(Edit::Promote)).unwrap();
        let west = session.act(Action::Edit(Edit::West)).unwrap();
        assert!(
            west.status
                .contains("0 drawn · 64 masked · pick at source false")
        );
        let other_camera = session.act(Action::Camera).unwrap();
        assert!(other_camera.status.contains("0 drawn · 64 masked"));
        let coarse = session.act(Action::Detail).unwrap();
        assert!(coarse.status.contains("0 drawn · 16 masked"));
        session.act(Action::Other).unwrap();
        session.act(Action::Edit(Edit::North)).unwrap();
        let slot = session.book.slot.clone();
        let reopened = session.act(Action::Reopen).unwrap();
        assert_eq!(session.book.slot, slot);
        assert!(reopened.status.contains("A West · B North"));
        for (i, axis) in [0, 1].into_iter().enumerate() {
            let scene = &session.book.branches[i].scene;
            let contacts: Vec<_> = scene.contacts().collect();
            assert_eq!(contacts.len(), 1);
            assert_eq!(contacts[0].occurrence, session.source.occurrence);
            assert!(((contacts[0].at_m[axis] - original[axis]).abs() - 1.).abs() < 1e-9);
        }
        let removed = session.act(Action::Edit(Edit::Remove)).unwrap();
        assert!(removed.status.contains("0 scenario contacts"));
        session.act(Action::Undo).unwrap();
        assert_eq!(session.book.branches[1].edit, Edit::North);
        let restored = session.act(Action::Edit(Edit::Observed)).unwrap();
        assert!(
            restored
                .status
                .contains("16 drawn · 0 masked · pick at source true")
        );
        session.act(Action::Detail).unwrap();
        assert!(
            session
                .act(Action::Reopen)
                .unwrap()
                .status
                .contains("64 drawn · 0 masked")
        );
        assert_eq!(session.book.branches[0].edit, Edit::West);
        assert_eq!(original, session.source.survey.proxies[0].at_m);
    }

    #[test]
    fn new_observations_do_not_move_authored_branches() {
        let mut session = Session::open().unwrap();
        session.act(Action::Edit(Edit::West)).unwrap();
        session.act(Action::Other).unwrap();
        session.act(Action::Edit(Edit::North)).unwrap();
        let pin = session.book.pin.clone();
        let branches = serde_json::to_vec(&session.book.branches).unwrap();
        session.act(Action::Refresh).unwrap();
        let first = session.book.recent.clone().unwrap();
        session.act(Action::Refresh).unwrap();
        let reopened = session.act(Action::Reopen).unwrap();
        let second = session.book.recent.as_ref().unwrap();
        assert!(reopened.status.contains("Review required"));
        assert_ne!(first.pin.digest, second.pin.digest);
        assert!(first.pin.received_ns < second.pin.received_ns);
        assert!((first.at_m[0] - second.at_m[0] - 0.3).abs() < 1e-6);
        assert_eq!(session.book.pin, pin);
        assert_eq!(
            serde_json::to_vec(&session.book.branches).unwrap(),
            branches
        );
    }

    #[test]
    fn saved_branch_contains_no_source_frame_and_rejects_mismatched_history() {
        let mut session = Session::open().unwrap();
        session.act(Action::Edit(Edit::West)).unwrap();
        let path = session.dir.path().join("scenarios");
        let mut bytes = std::fs::read(&path).unwrap();
        for frame in fixture::window() {
            assert!(
                !bytes
                    .windows(frame.luma.len())
                    .any(|w| w == frame.luma.as_slice())
            );
        }
        bytes[0] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        assert!(session.act(Action::Reopen).is_err());
        assert_eq!(session.book.branches[0].edit, Edit::West);
    }
}
