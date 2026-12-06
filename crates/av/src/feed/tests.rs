//! Stage 094's completion checks on the fixture's two cameras (no network, no device).

use super::decode::{
    DecodeError, DecodePath, Decoder, Lease, MOD_LINEAR, Pool, SYNTHETIC_MAGIC, Synthetic,
};
use super::fixture::{
    DOORWAY, EPOCH, FULL_HD, TABLE, VGA, doorway, doorway_transport, feeds, send_doorway,
};
use super::ingress::{EspWire, MAX_DATA, esp_frame, esp_picture, room_frame};
use super::model::{Box3, Coverage, about, coverage, ground_ellipse, normalised_luma, row_time_ns};
use super::*;

const T0: u64 = 10_000_000_000;
const FRAME: u64 = 33_333_334;

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
}

#[derive(Debug)]
struct Piped;

impl Decoder for Piped {
    fn name(&self) -> &str {
        "FFmpeg through a pipe"
    }
    fn path(&self) -> DecodePath {
        DecodePath::Pipe
    }
    fn supports(&self, _: Encoding) -> bool {
        true
    }
    fn decode(&mut self, _: &[u8], _: Encoding, _: &Pool) -> Result<Lease, DecodeError> {
        Err(DecodeError::Unsupported)
    }
}

#[test]
fn registering_a_camera_starts_nothing_and_metadata_access_has_no_pixels() {
    let (mut f, _link, room) = feeds().expect("the fixture");
    assert!(!f.acquiring(DOORWAY) && !f.acquiring(TABLE) && !room.is_open());
    f.grant(TABLE, Viewer(1), Access::Metadata).unwrap();
    assert!(!room.is_open(), "metadata access acquires nothing");
    assert_eq!(f.status(TABLE), Some(&Status::Idle));
    f.grant(TABLE, Viewer(2), Access::Pixels).unwrap();
    assert!(room.is_open());
    assert_eq!(f.pump(T0).decoded, 1);
    let meta_only = f.view(TABLE, Viewer(1), T0).unwrap();
    assert!(meta_only.pixels.is_none() && meta_only.frame.is_some());
    assert!(f.view(TABLE, Viewer(2), T0).unwrap().pixels.is_some());
    assert_eq!(f.view(TABLE, Viewer(9), T0).unwrap_err(), FeedError::Denied);
}

#[test]
fn a_1080p_feed_is_decoded_into_one_shared_surface_and_never_through_a_pipe() {
    let (mut f, link, _room) = feeds().expect("the fixture");
    for v in 1..=3 {
        f.grant(DOORWAY, Viewer(v), Access::Pixels).unwrap();
    }
    send_doorway(&link, FULL_HD, 1, 1);
    assert_eq!(f.pump(T0).decoded, 1);
    let views: Vec<View> = (1..=3)
        .map(|v| f.view(DOORWAY, Viewer(v), T0).unwrap())
        .collect();
    let first = views[0].pixels.clone().expect("pixels");
    assert!(
        views
            .iter()
            .all(|v| v.pixels.as_ref().is_some_and(|l| l.same(&first)))
    );
    assert_eq!(first.size(), FULL_HD);
    assert_eq!(first.layout().pitch, 1920);
    assert_eq!(first.layout().modifier, MOD_LINEAR);
    let oracle = room_frame(FULL_HD, 1);
    for (x, y) in [
        (0, 0),
        (oracle.square[0] + 1, oracle.square[1] + 1),
        (1919, 1079),
        (700, 300),
    ] {
        assert_eq!(first.luma(x, y), Some(oracle.luma(x, y)), "({x}, {y})");
    }
    let (meta, age) = views[0].frame.clone().expect("a frame");
    assert_eq!(meta.path, DecodePath::Hardware { modelled: true });
    assert_eq!(meta.size, FULL_HD);
    assert_eq!(age, 0);
    assert_eq!(meta.capture_ns, Some((1_765_000_000_000 + 33) * 1_000_000));
    assert_eq!(
        f.pool().held(),
        1,
        "one surface for the preview and three viewers"
    );
    // What came over the wire is the encoded frame, not 1080p of raw pixels.
    let stats = f.stats(DOORWAY).unwrap();
    assert_eq!(stats.encoded_bytes, Synthetic::BYTES as u64);
    // Only a decoder behind a pipe: the camera is refused.
    let mut piped = Feeds::new(Pool::new(1, [64, 64]).unwrap(), vec![Box::new(Piped)]);
    assert_eq!(
        piped.attach(
            doorway(),
            doorway_transport("iroh:x"),
            Box::new(EspWire::new(|| Err(
                "no connection in this test".to_string()
            )))
        ),
        Err(FeedError::NoDecoder(Encoding::Synthetic))
    );
}

#[test]
fn moving_the_parent_frame_moves_the_frustum_and_not_the_descriptor() {
    let (f, _link, _room) = feeds().expect("the fixture");
    let saved = f.descriptor(DOORWAY).unwrap().encode();
    let at_home = f
        .frustum(DOORWAY, &Pose::IDENTITY, 5.0)
        .unwrap()
        .expect("pose and intrinsics are known");
    let moved = Pose {
        at: [1.0, 0.0, 0.0],
        rotation: about([0.0, 0.0, 1.0], 90.0),
    };
    let away = f.frustum(DOORWAY, &moved, 5.0).unwrap().unwrap();
    assert!(near(at_home.apex, [0.0, 0.0, 2.5]), "{:?}", at_home.apex);
    assert!(near(away.apex, [1.0, 0.0, 2.5]), "{:?}", away.apex);
    let c30 = 30f64.to_radians().cos();
    assert!(
        near(at_home.forward, [c30, 0.0, -0.5]),
        "{:?}",
        at_home.forward
    );
    assert!(near(away.forward, [0.0, c30, -0.5]), "{:?}", away.forward);
    // The picture's top corners are above its bottom ones (down is the room's down).
    assert!(at_home.corners[0][2] > at_home.corners[3][2]);
    assert_eq!(f.descriptor(DOORWAY).unwrap().encode(), saved);
    // The table camera has no pose and unknown intrinsics: image space only.
    assert_eq!(f.frustum(TABLE, &Pose::IDENTITY, 5.0).unwrap(), None);
}

#[test]
fn a_format_change_takes_a_new_generation_and_the_delivered_size() {
    let (mut f, _link, room) = feeds().expect("the fixture");
    f.grant(TABLE, Viewer(1), Access::Pixels).unwrap();
    f.pump(T0);
    let before = f.descriptor(TABLE).unwrap().clone();
    let generation = f.generation(TABLE).unwrap();
    assert_eq!(before.image.delivered, Some(VGA));
    room.set_size([1280, 720]);
    assert_eq!(f.pump(T0 + FRAME + 1).decoded, 1);
    let after = f.descriptor(TABLE).unwrap();
    assert_eq!(after.image.delivered, Some([1280, 720]));
    assert_eq!(after.revision, before.revision + 1);
    assert_eq!(f.generation(TABLE), Some(generation + 1));
    let (meta, _) = f
        .view(TABLE, Viewer(1), T0 + FRAME + 1)
        .unwrap()
        .frame
        .expect("a frame");
    assert_eq!((meta.size, meta.generation), ([1280, 720], generation + 1));
    // A pose edit is a new generation too.
    let g = f.generation(DOORWAY).unwrap();
    f.set_pose(DOORWAY, Known::Unknown).unwrap();
    assert_eq!(f.generation(DOORWAY), Some(g + 1));
    assert_eq!(f.frustum(DOORWAY, &Pose::IDENTITY, 5.0).unwrap(), None);
}

#[test]
fn a_stalled_source_is_stale_while_the_other_stays_live() {
    let (mut f, link, _room) = feeds().expect("the fixture");
    f.grant(DOORWAY, Viewer(1), Access::Pixels).unwrap();
    f.grant(TABLE, Viewer(1), Access::Pixels).unwrap();
    send_doorway(&link, FULL_HD, 1, 1);
    assert_eq!(f.pump(T0).decoded, 2);
    assert_eq!(f.status(DOORWAY), Some(&Status::Live));
    let later = T0 + 3_000_000_000;
    let pumped = f.pump(later);
    assert_eq!(pumped.stalled, 1);
    assert_eq!(f.status(DOORWAY), Some(&Status::Stalled { since_ns: T0 }));
    assert_eq!(f.status(TABLE), Some(&Status::Live));
    let v = f.view(DOORWAY, Viewer(1), later).unwrap();
    let (_, age) = v.frame.expect("the stale preview is kept, with its age");
    assert_eq!(age, 3_000_000_000);
    // The producer's frames beyond a turn's batch were dropped at the source, not queued.
    assert!(f.stats(TABLE).unwrap().received <= 1 + ingress::MAX_BATCH as u64);
    send_doorway(&link, FULL_HD, 2, 2);
    f.pump(later + FRAME);
    assert_eq!(f.status(DOORWAY), Some(&Status::Live));
}

#[test]
fn revoking_viewers_releases_their_leases_and_the_last_releases_the_camera() {
    let (mut f, link, _room) = feeds().expect("the fixture");
    f.grant(DOORWAY, Viewer(1), Access::Pixels).unwrap();
    f.grant(DOORWAY, Viewer(2), Access::Pixels).unwrap();
    f.grant(DOORWAY, Viewer(3), Access::Metadata).unwrap();
    send_doorway(&link, FULL_HD, 1, 1);
    f.pump(T0);
    let _ = f.view(DOORWAY, Viewer(1), T0).unwrap();
    let _ = f.view(DOORWAY, Viewer(2), T0).unwrap();
    assert_eq!(f.pool().held(), 1);
    send_doorway(&link, FULL_HD, 2, 2);
    f.pump(T0 + FRAME);
    assert_eq!(f.pool().held(), 2, "the viewers still hold the first frame");
    f.revoke(DOORWAY, Viewer(1)).unwrap();
    assert_eq!(f.pool().held(), 2);
    assert!(f.acquiring(DOORWAY));
    f.revoke(DOORWAY, Viewer(2)).unwrap();
    assert_eq!(f.pool().held(), 0, "every surface is back");
    assert!(!f.acquiring(DOORWAY));
    assert_eq!(f.status(DOORWAY), Some(&Status::Idle));
    assert_eq!(f.stats(DOORWAY).unwrap().released, 1);
    // The metadata viewer still reads the descriptor, with no frame.
    let v = f.view(DOORWAY, Viewer(3), T0 + FRAME).unwrap();
    assert!(v.frame.is_none() && v.pixels.is_none());
}

#[test]
fn duplicates_late_frames_and_hostile_input_are_counted_and_bounded() {
    let (mut f, link, _room) = feeds().expect("the fixture");
    f.grant(DOORWAY, Viewer(1), Access::Pixels).unwrap();
    let pic = |seq: u64| {
        esp_picture(
            EPOCH,
            seq,
            1_765_000_000_000,
            Encoding::Synthetic.mime(),
            &room_frame(FULL_HD, seq).encode(),
        )
    };
    for seq in [1, 2, 2, 1, 3] {
        link.write(&pic(seq));
    }
    assert_eq!(f.pump(T0).decoded, 1);
    let s = f.stats(DOORWAY).unwrap().clone();
    assert_eq!(
        (s.received, s.duplicates, s.out_of_order, s.dropped),
        (5, 1, 1, 2)
    );
    let (meta, _) = f.view(DOORWAY, Viewer(1), T0).unwrap().frame.unwrap();
    assert_eq!(meta.sequence, 3);
    // A frame declaring more pixels than any feed may have is counted, not decoded.
    let huge = Synthetic {
        size: [4000, 4000],
        sequence: 4,
        light: 0,
        square: [0, 0],
    };
    link.write(&esp_picture(
        EPOCH,
        4,
        0,
        Encoding::Synthetic.mime(),
        &huge.encode(),
    ));
    // A synthetic picture that is not one: malformed at the decoder.
    link.write(&esp_picture(
        EPOCH,
        5,
        0,
        Encoding::Synthetic.mime(),
        b"not a frame",
    ));
    f.pump(T0 + FRAME);
    let s = f.stats(DOORWAY).unwrap().clone();
    assert_eq!((s.oversize, s.malformed), (1, 1));
    // A data frame longer than the wire allows breaks the stream: closed, reopened by a grant.
    let mut header = vec![2u8];
    header.extend_from_slice(&u32::try_from(MAX_DATA + 1).unwrap().to_be_bytes());
    link.write(&header);
    f.pump(T0 + 2 * FRAME);
    assert!(matches!(f.status(DOORWAY), Some(Status::Failed(_))));
    assert!(!f.acquiring(DOORWAY));
    f.grant(DOORWAY, Viewer(1), Access::Pixels).unwrap();
    assert!(f.acquiring(DOORWAY));
    // Metadata with a field the firmware never sends is refused too.
    link.write(&esp_frame(
        1,
        br#"{"epoch":"esp-1","sequence":9,"captured_at":0,"content_type":"image/jpeg","url":"x"}"#,
    ));
    f.pump(T0 + 3 * FRAME);
    assert!(matches!(f.status(DOORWAY), Some(Status::Failed(_))));
    assert_eq!(f.pool().held(), 0);
}

#[test]
fn the_saved_descriptor_holds_no_transport_and_no_frame() {
    let (mut f, link, _room) = feeds().expect("the fixture");
    f.grant(DOORWAY, Viewer(1), Access::Pixels).unwrap();
    send_doorway(&link, FULL_HD, 1, 1);
    f.pump(T0);
    let d = f.descriptor(DOORWAY).unwrap().clone();
    let bytes = d.encode();
    assert_eq!(Descriptor::decode(&bytes).unwrap(), d);
    assert!(bytes.len() < 1024, "{} bytes", bytes.len());
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    assert!(!has(b"iroh:doorway-device") && !has(b"ailuros device key"));
    assert!(!has(&SYNTHETIC_MAGIC));
    f.rotate_transport(DOORWAY, doorway_transport("iroh:replacement"))
        .unwrap();
    assert_eq!(
        f.descriptor(DOORWAY).unwrap().encode(),
        bytes,
        "same camera"
    );
    assert_eq!(f.transport(DOORWAY).unwrap().endpoint, "iroh:replacement");
    assert!(!format!("{:?}", f.transport(DOORWAY).unwrap()).contains("device key"));
    // The four states survive the round trip.
    let table = f.descriptor(TABLE).unwrap().clone();
    let back = Descriptor::decode(&table.encode()).unwrap();
    assert_eq!(
        (
            back.pose.state(),
            back.intrinsics.state(),
            d.pose.state(),
            d.intrinsics.state()
        ),
        ("absent", "unknown", "estimated", "calibrated")
    );
}

#[test]
fn invalid_descriptors_and_damaged_bytes_are_refused() {
    let mut d = doorway();
    d.pose = Known::Estimated(PoseEstimate::isotropic(
        Pose {
            at: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 2.0],
        },
        0.0,
        0.0,
        0.0,
    ));
    assert!(d.validate().is_err());
    let mut d = doorway();
    d.image.advertised = [0, 1080];
    assert!(d.validate().is_err());
    let mut d = doorway();
    d.camera = "x".repeat(MAX_TEXT + 1);
    assert!(d.validate().is_err());
    let mut d = doorway();
    d.image.rate = Known::Calibrated(1000);
    assert!(d.validate().is_err());
    let bytes = doorway().encode();
    assert!(Descriptor::decode(&bytes[..bytes.len() - 1]).is_err());
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(Descriptor::decode(&longer).is_err());
    let mut other = bytes;
    other[0] = 9;
    assert!(Descriptor::decode(&other).is_err());
}

#[test]
fn the_camera_model_carries_time_exposure_and_uncertainty() {
    let shutter = Shutter {
        line_ns: 100,
        exposure_ns: 50,
    };
    assert_eq!(row_time_ns(1000, 10, &shutter), Some(2025));
    assert_eq!(row_time_ns(u64::MAX, 1, &shutter), None);
    let a = normalised_luma(&[10, 20, 30, 40]);
    let b = normalised_luma(&[25, 45, 65, 85]);
    assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-5));
    let d = doorway();
    let world = d.pose.value().unwrap().pose;
    let k = d.intrinsics.value().unwrap().clone();
    let far = ground_ellipse(&world, &k, [960.0, 540.0], 1.0, 0.0, None).unwrap();
    let close = ground_ellipse(&world, &k, [960.0, 1000.0], 1.0, 0.0, None).unwrap();
    assert!(
        (far.centre[0] - 2.5 / 30f64.to_radians().tan()).abs() < 1e-3,
        "{:?}",
        far.centre
    );
    assert!(far.axes[0] > close.axes[0]);
    let cov = d.pose.value().unwrap().covariance;
    let with_pose = ground_ellipse(&world, &k, [960.0, 540.0], 1.0, 0.0, Some(&cov)).unwrap();
    assert!(with_pose.axes[1] > far.axes[1]);
    // Looking up at the sky: the ray never meets the ground.
    assert!(ground_ellipse(&world, &k, [960.0, -2000.0], 1.0, 0.0, None).is_none());
    // Observed, hidden, out of view, unknown.
    let target = far.centre;
    let wall = Box3 {
        lo: [2.0, -0.5, 0.5],
        hi: [2.5, 0.5, 2.0],
    };
    assert_eq!(
        coverage(Some(&world), Some(&k), FULL_HD, target, &[]),
        Coverage::Observed
    );
    assert_eq!(
        coverage(Some(&world), Some(&k), FULL_HD, target, &[wall]),
        Coverage::Occluded
    );
    assert_eq!(
        coverage(Some(&world), Some(&k), FULL_HD, [-3.0, 0.0, 0.0], &[]),
        Coverage::OutsideView
    );
    assert_eq!(
        coverage(Some(&world), None, FULL_HD, target, &[]),
        Coverage::Unknown
    );
    // Scaled intrinsics and the ray/projection round trip.
    let half = k.scaled_to([960, 540]);
    assert_eq!((half.focal, half.centre), ([700.0, 700.0], [480.0, 270.0]));
    let px = k.project(k.ray([100.0, 900.0])).unwrap();
    assert!(
        (px[0] - 100.0).abs() < 0.05 && (px[1] - 900.0).abs() < 0.05,
        "{px:?}"
    );
}
