//! Stage 097's completion check and the OMD.T01 / OMD.T02 cases a unit test can make, on the
//! fixture generated in code: no recording, no camera and no model provider.

use super::fixture::{self, ObservedRoom};
use super::*;

const OPERATOR: &str = "Local operator";
const FIOTE: &str = "Fiote";

struct Fixture {
    dir: tempfile::TempDir,
    store: ModelStore,
    desk: Desk,
    ids: ObservedRoom,
    delegation: Text,
    camera: Camera,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("temp dir");
    let (doc, ids) = fixture::observed_room();
    let store = ModelStore::create_dir(&dir.path().join("store"), doc).expect("store");
    let mut desk = Desk::default();
    let d = desk
        .furnish(&store, OPERATOR, FIOTE, fixture::grant(&ids), 8)
        .expect("the room delegated");
    Fixture {
        dir,
        store,
        desk,
        ids,
        delegation: d.id,
        camera: fixture::camera(),
    }
}

fn once(f: &Fixture, window: &[Frame]) -> Result<Observed, Failed> {
    let mut model = Blobs::DEFAULT;
    model_once(
        &f.store,
        Some(&mut model as &mut dyn VisionModel),
        &Task {
            target: f.ids.room,
            floor: fixture::FLOOR,
            camera: &f.camera,
            window,
        },
    )
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Every file under `dir`, recursively.
fn files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).expect("a directory").flatten() {
        let path = entry.path();
        if path.is_dir() {
            files(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// The card's check: an observed layer inspected and adopted; the calibration changed and a
/// result of the old generation rejected; the target reopened with its attribution and no
/// archived media.
#[test]
fn an_observed_layer_is_adopted_an_old_generation_refused_and_the_target_reopens() {
    let mut f = fixture();
    assert_eq!(
        f.camera
            .recalibrate(Some(fixture::calibration()))
            .expect("calibrated"),
        1
    );

    // Inspect: the region, its capture time, the proxy, its uncertainty and the coverage.
    let window = fixture::window();
    let row = window[1].luma[30 * 64..31 * 64].to_vec();
    let old = once(&f, &window).expect("observed");
    drop(window);
    assert_eq!(old.camera, Text::from(fixture::CAMERA));
    assert_eq!(old.domain, Text::from(fixture::CLOCK));
    assert_eq!(old.window, [0, 100_000]);
    assert_eq!(old.frames, 2);
    assert_eq!(&*old.model.name, "difference blobs");
    assert_eq!(old.calibration, Some(1));
    assert_eq!(old.target, f.ids.room);
    assert_eq!(old.regions.len(), 1);
    let region = &old.regions[0];
    assert_eq!((region.lo, region.hi), ([40.0, 28.0], [48.0, 36.0]));
    assert!(near(region.confidence, 1.0));
    assert_eq!(
        region.captured_us,
        100_000 + 5_000 + 20_000 * 32 / 48,
        "the exposure midpoint of its middle row"
    );
    let proxy = &old.proxies[0];
    assert_eq!(proxy.at.map(|c| c.metres), [2.9, 0.0, 3.1]);
    assert!(near(proxy.footprint[0], 0.6) && near(proxy.footprint[1], 0.6));
    let sigma = (0.0375f64.powi(2) + 0.02f64.powi(2)).sqrt();
    assert!((proxy.sigma[0] - sigma).abs() < 1e-6 && (proxy.sigma[1] - sigma).abs() < 1e-6);
    let coverage = old.coverage.expect("calibrated coverage");
    assert!(near(coverage.lo[0], 0.0) && near(coverage.lo[1], 0.7));
    assert!(near(coverage.hi[0], 4.0) && near(coverage.hi[1], 4.3));
    assert!(
        near(coverage.unknown, 0.28),
        "the rest of the floor is unknown"
    );

    // The calibration changes: the old result is rejected and nothing changes.
    assert_eq!(
        f.camera
            .recalibrate(Some(fixture::moved_calibration()))
            .expect("recalibrated"),
        2
    );
    let before = f.store.revision();
    assert!(matches!(
        old.adopt(
            &mut f.desk,
            &mut f.store,
            &f.delegation,
            &f.camera,
            f.ids.proxy_part
        ),
        Err(NotAdopted::OldGeneration { made: 1, now: 2 })
    ));
    assert_eq!(f.store.revision(), before);

    // Observed again under the new generation, and adopted.
    let observed = once(&f, &fixture::window()).expect("observed again");
    assert_eq!(observed.calibration, Some(2));
    assert_eq!(observed.proxies[0].at.map(|c| c.metres), [3.1, 0.0, 3.1]);
    let layer = observed
        .adopt(
            &mut f.desk,
            &mut f.store,
            &f.delegation,
            &f.camera,
            f.ids.proxy_part,
        )
        .expect("adopted");
    assert_eq!(layer.slots.len(), 1);
    let slot = layer.slots[0];
    let actor = f.desk.delegation(&f.delegation).expect("delegation").actor;
    assert_eq!(layer.receipts[0].receipt.actor, Some(actor));
    let doc = f.store.document();
    assert_eq!(doc.placements[&slot].definition, f.ids.proxy_part);
    assert_eq!(doc.placements[&slot].parent, Some(f.ids.room));
    assert_eq!(
        doc.placements[&f.ids.table].pose.metres(),
        [0.8, 0.0, 1.75],
        "the authored table is kept"
    );

    // Native continuation on the adopted proxy.
    f.desk
        .native(
            &mut f.store,
            &Operation::Move {
                target: slot,
                to: [mm(3.0), mm(0.0), mm(3.1)],
            },
        )
        .expect("moved by hand");

    // Saved and reopened with the attribution, and no frame anywhere.
    let layer_file = f.dir.path().join("observed-layer");
    let desk_file = f.dir.path().join("delegations");
    layer.save(&layer_file).expect("attribution saved");
    f.desk.save(&desk_file).expect("desk saved");
    f.store.snapshot().expect("snapshot");
    let revision = f.store.revision();
    drop(f.store);
    let (store, _) = ModelStore::open_dir(&f.dir.path().join("store")).expect("reopened");
    let read = Layer::open(&layer_file).expect("attribution read back");
    assert_eq!(read, layer);
    assert_eq!(store.revision(), revision);
    assert!(store.document().placements.contains_key(&slot));
    for done in &read.receipts {
        assert_eq!(store.receipt(&done.receipt.request), Some(&done.receipt));
    }
    assert_eq!(&*read.observed.camera, fixture::CAMERA);
    assert_eq!(read.observed.calibration, Some(2));
    assert!(Desk::open(&desk_file).is_ok());
    let mut all = Vec::new();
    files(f.dir.path(), &mut all);
    assert!(!all.is_empty());
    for path in all {
        let bytes = fs::read(&path).expect("readable");
        assert!(!contains(&bytes, &row), "{} holds a frame", path.display());
    }
}

/// OMD.T02: without a calibration the candidate keeps its image-space region and gives no
/// spatial output, and adopting it is refused; an auto-exposure change is no event; a malformed
/// window, an absent model and a stale document are refused.
#[test]
fn image_space_only_exposure_changes_and_bad_windows() {
    let mut f = fixture();
    let image = once(&f, &fixture::window()).expect("observed in image space");
    assert_eq!(image.regions.len(), 1);
    assert!(image.proxies.is_empty() && image.coverage.is_none());
    assert_eq!(image.calibration, None);
    assert!(matches!(
        image.adopt(
            &mut f.desk,
            &mut f.store,
            &f.delegation,
            &f.camera,
            f.ids.proxy_part
        ),
        Err(NotAdopted::ImageOnly)
    ));

    f.camera
        .recalibrate(Some(fixture::calibration()))
        .expect("calibrated");
    let quiet = once(&f, &fixture::exposure_window()).expect("observed");
    assert!(
        quiet.regions.is_empty(),
        "the whole image brightening is not an object"
    );

    let mut reversed = fixture::window();
    reversed.reverse();
    assert!(matches!(once(&f, &reversed), Err(Failed::Invalid(_))));
    let mut clocks = fixture::window();
    clocks[1].domain = Text::from("another clock");
    assert!(matches!(once(&f, &clocks), Err(Failed::Invalid(_))));
    let mut small = fixture::window();
    small[1].luma.truncate(10);
    assert!(matches!(once(&f, &small), Err(Failed::Invalid(_))));
    let too_many: Vec<Frame> = (0..=MAX_FRAMES)
        .map(|i| fixture::frame(u64::try_from(i).expect("small") * 1_000, 0, false))
        .collect();
    assert!(matches!(once(&f, &too_many), Err(Failed::Invalid(_))));
    let task = Task {
        target: f.ids.room,
        floor: fixture::FLOOR,
        camera: &f.camera,
        window: &[],
    };
    assert_eq!(model_once(&f.store, None, &task), Err(Failed::NoModel));
    assert!(matches!(
        f.camera.recalibrate(Some(Calibration {
            pixel_sigma: f64::NAN,
            ..fixture::calibration()
        })),
        Err(Failed::Invalid(_))
    ));

    let observed = once(&f, &fixture::window()).expect("observed");
    f.desk
        .native(
            &mut f.store,
            &Operation::Move {
                target: f.ids.table,
                to: [mm(1.0), mm(0.0), mm(1.75)],
            },
        )
        .expect("the table moved by hand");
    assert!(matches!(
        observed.adopt(
            &mut f.desk,
            &mut f.store,
            &f.delegation,
            &f.camera,
            f.ids.proxy_part
        ),
        Err(NotAdopted::Stale)
    ));
}

/// DCV.4: the ground ellipse of a straight-down view is the pixel noise scaled by height over
/// focal length, plus the pose's; a skewed covariance gives a turned ellipse.
#[test]
fn the_pixel_covariance_becomes_a_ground_ellipse() {
    let c = fixture::calibration();
    let cov = c.covariance(44.0, 32.0).expect("on the floor");
    let pixel = 0.5 * 3.0 / 40.0;
    assert!((cov[0] - (pixel * pixel + 0.02 * 0.02)).abs() < 1e-12);
    assert!(cov[1].abs() < 1e-12);
    assert!((cov[2] - cov[0]).abs() < 1e-12);
    let ([major, minor], angle) = ellipse([4.0, 0.0, 1.0]);
    assert!(near(major, 2.0) && near(minor, 1.0) && near(angle, 0.0));
    let (_, turned) = ellipse([2.0, 1.0, 2.0]);
    assert!(near(turned, std::f64::consts::FRAC_PI_4));
    let up = Calibration {
        rotation: [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]],
        ..c
    };
    assert_eq!(
        up.ground(32.0, 24.0),
        None,
        "a ray away from the floor reaches nothing"
    );
}
