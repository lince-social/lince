//! The canonical fixture's two cameras (CV.F01, the part stage 094 uses): a small room, one
//! network camera on the ESP wire over the doorway and one plugin producer looking at the table.
//! Everything here is deterministic; nothing opens a network or a device.

use super::decode::{Pool, SurfaceDouble};
use super::ingress::{EspWire, Loopback, RoomControl, SyntheticRoom, esp_picture, room_frame};
use super::model::about;
use super::{
    Binding, Clock, Descriptor, Encoding, Feeds, Image, Intrinsics, Known, Motion, Pose,
    PoseEstimate, Shutter, SourceId, Transport,
};

/// The doorway camera (the ESP wire).
pub const DOORWAY: SourceId = SourceId(94_001);
/// The table camera (the plugin producer).
pub const TABLE: SourceId = SourceId(94_002);
/// The place both are attached to.
pub const ROOM_PLACE: u64 = 940;
/// The ESP camera's 1080p picture.
pub const FULL_HD: [u32; 2] = [1920, 1080];
/// The plugin producer's first picture.
pub const VGA: [u32; 2] = [640, 480];
/// The ESP stream's epoch.
pub const EPOCH: &str = "esp-1";
/// Surfaces in the fixture's pool: one preview a source and two held by viewers.
pub const SURFACES: usize = 4;

/// The doorway camera: 2.5 m up in the room's frame, looking down 30° toward +X. Its pose is the
/// estimator's (DCV.5), its intrinsics calibrated at 1080p, its rolling shutter known.
pub fn doorway() -> Descriptor {
    // Optical +Z forward: turn it to look along the room's +X, roll it so the picture's down is
    // the room's down, then tilt it down in its own frame.
    let face_x = about([0.0, 1.0, 0.0], 90.0);
    let level = about([1.0, 0.0, 0.0], -90.0);
    let tilt = about([1.0, 0.0, 0.0], -30.0);
    let rotation = super::model::multiply(super::model::multiply(level, face_x), tilt);
    Descriptor {
        source: DOORWAY,
        provider: "ailuros.wire".into(),
        camera: "ESP doorway camera".into(),
        view: 0,
        revision: 1,
        binding: Binding {
            place: ROOM_PLACE,
            component: None,
            frame: "room".into(),
        },
        pose: Known::Estimated(PoseEstimate::isotropic(
            Pose {
                at: [0.0, 0.0, 2.5],
                rotation,
            },
            0.4,
            0.02,
            0.005,
        )),
        motion: Motion::Static,
        image: Image {
            advertised: FULL_HD,
            delivered: None,
            encoding: Encoding::Synthetic,
            still: false,
            rate: Known::Calibrated(30),
        },
        intrinsics: Known::Calibrated(Intrinsics {
            focal: [1400.0, 1400.0],
            centre: [960.0, 540.0],
            at: FULL_HD,
            distortion: [-0.05, 0.01],
        }),
        shutter: Known::Calibrated(Shutter {
            line_ns: 29_600,
            exposure_ns: 8_000_000,
        }),
        clock: Clock {
            domain: "esp-1 wall clock".into(),
            uncertainty_ns: Known::Estimated(20_000_000),
        },
    }
}

/// The table camera: a plugin producer with no calibration (its intrinsics unknown, its pose
/// absent until placed), viewable in image space only.
pub fn table() -> Descriptor {
    Descriptor {
        source: TABLE,
        provider: "plugin:lince.synthetic-room".into(),
        camera: "Synthetic room".into(),
        view: 0,
        revision: 1,
        binding: Binding {
            place: ROOM_PLACE,
            component: Some(941),
            frame: "room".into(),
        },
        pose: Known::Absent,
        motion: Motion::Static,
        image: Image {
            advertised: VGA,
            delivered: None,
            encoding: Encoding::Synthetic,
            still: false,
            rate: Known::Estimated(30),
        },
        intrinsics: Known::Unknown,
        shutter: Known::Unknown,
        clock: Clock {
            domain: "plugin monotonic".into(),
            uncertainty_ns: Known::Unknown,
        },
    }
}

/// The doorway camera's transport: an endpoint and the name of a credential, never the secret.
pub fn doorway_transport(endpoint: &str) -> Transport {
    Transport {
        endpoint: endpoint.into(),
        credential: Some("ailuros device key".into()),
    }
}

/// Writes the doorway camera's pictures `from..=to` into the connection as the ESP firmware
/// publishes them (capture times in milliseconds, 33 ms apart).
pub fn send_doorway(link: &Loopback, size: [u32; 2], from: u64, to: u64) {
    for seq in from..=to {
        let frame = room_frame(size, seq).encode();
        let ms = 1_765_000_000_000_i64
            .saturating_add(i64::try_from(seq).unwrap_or(0).saturating_mul(33));
        link.write(&esp_picture(
            EPOCH,
            seq,
            ms,
            Encoding::Synthetic.mime(),
            &frame,
        ));
    }
}

/// The fixture's feeds: both cameras attached (nothing acquired), the doorway's connection and
/// the table producer's control. `None` only if the fixture itself were invalid.
pub fn feeds() -> Option<(Feeds, Loopback, RoomControl)> {
    let pool = Pool::new(SURFACES, FULL_HD)?;
    let mut feeds = Feeds::new(pool, vec![Box::new(SurfaceDouble::default())]);
    let link = Loopback::new();
    let reader = link.clone();
    let wire = EspWire::new(move || Ok(Box::new(reader.clone()) as Box<dyn std::io::Read + Send>));
    let (room, control) = SyntheticRoom::new(VGA, 30);
    feeds
        .attach(
            doorway(),
            doorway_transport("iroh:doorway-device"),
            Box::new(wire),
        )
        .ok()?;
    feeds
        .attach(
            table(),
            Transport {
                endpoint: "in-process".into(),
                credential: None,
            },
            Box::new(room),
        )
        .ok()?;
    Some((feeds, link, control))
}
