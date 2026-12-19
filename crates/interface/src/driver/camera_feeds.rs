//! The Laboratory's camera feeds (Workspace stage 094: Camera feeds CFE.T01 to CFE.T04, CV.W01's
//! part, DCV.1, DCV.4, DCV.5 and DCV.8), on `lince_av::feed` and the one store.
//!
//! A room is a placement of a model document on the one store, in a scratch directory; the doorway
//! camera is a placement posed in the room's frame. Two providers are attached to the room through
//! one descriptor and frame interface: the ESP camera's actual wire (fed by a synthetic device
//! over an in-memory connection, so no network is opened) and an in-process plugin producer.
//! Then: the 1080p doorway feed is decoded into one shared surface three viewers read in place;
//! the room is moved by an accepted edit and the doorway camera's view volume follows it; the
//! producer changes its format; the doorway stalls; the visitor and the owner are revoked; a
//! restricted observer gets metadata alone; the place and the descriptors are saved, reopened and
//! audited for any frame, endpoint or credential. Nothing is kept: the directory goes with the
//! run.
//!
//! What is real and what is modelled: the wire, the descriptors, the leases, the pool and the
//! store are real; the GPU's VA-API decode is modelled by `SurfaceDouble`, a CPU double that
//! writes NV12 surfaces as a VA surface exported as a dmabuf is laid out.

pub(crate) mod live;

use std::path::Path;

use lince_av::feed::decode::SYNTHETIC_MAGIC;
use lince_av::feed::fixture::{self, DOORWAY, FULL_HD, SURFACES, TABLE};
use lince_av::feed::ingress::room_frame;
use lince_av::feed::observation::{
    self, Change, MountPose, ReferencePoint, SensorRef, Usable,
};
use lince_av::feed::{Access, Descriptor, Feeds, Pose as FeedPose, Status, Viewer};
use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::{
    Coordinate, Definition, DefinitionKind, DocOp, Document, Placement, Pose as DocPose,
};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;

/// The panel's button.
pub const TITLE: &str = "Camera feeds";
pub const WORKING: &str = "Camera feeds: attaching two cameras to the room…";
pub const NO_THREAD: &str = "Camera feeds: no thread could be started for the run";

const T0: u64 = 10_000_000_000;
const FRAME: u64 = 33_333_334;
const OWNER: Viewer = Viewer(1);
const VISITOR: Viewer = Viewer(2);
const OBSERVER: Viewer = Viewer(3);

fn size_text(s: [u32; 2]) -> String {
    format!("{} × {}", s[0], s[1])
}

fn point(p: [f64; 3]) -> String {
    format!("({:.3}, {:.3}, {:.3})", p[0], p[1], p[2])
}

fn to_feed(p: &DocPose) -> FeedPose {
    FeedPose {
        at: p.metres(),
        rotation: p.rotation,
    }
}

fn to_doc(p: &FeedPose) -> DocPose {
    DocPose::IDENTITY
        .moved_to(p.at.map(Coordinate::binary))
        .turned_to(p.rotation)
}

fn part(name: &str) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots: Default::default(),
    }
}

/// Every file under `dir`, with its bytes.
fn files(dir: &Path, out: &mut Vec<Vec<u8>>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            files(&path, out)?;
        } else {
            out.push(std::fs::read(&path)?);
        }
    }
    Ok(())
}

fn described(d: &Descriptor) -> String {
    let size = d.image.delivered.unwrap_or(d.image.advertised);
    let mut line = format!(
        "Attached · {} · {} · {} · pose {} · intrinsics {}",
        d.camera,
        d.provider,
        size_text(size),
        d.pose.state(),
        d.intrinsics.state()
    );
    if let Some(p) = d.pose.value() {
        line.push_str(&format!(" (residual {:.2} px)", p.residual_px));
    }
    if d.intrinsics.value().is_none() || d.pose.value().is_none() {
        line.push_str(" · image space only: no spatial projection without pose and intrinsics");
    }
    line
}

/// "Camera feeds": the status line and the lines under it.
pub fn showcase() -> (String, Vec<String>) {
    match run() {
        Ok(out) => out,
        Err(why) => (format!("{TITLE}: {why}"), Vec::new()),
    }
}

fn run() -> Result<(String, Vec<String>), String> {
    let e = |e: std::io::Error| e.to_string();
    let dir = tempfile::tempdir().map_err(e)?;
    let mut out = Vec::new();
    let mut outside: Vec<&str> = Vec::new();

    // The place: a room on the one store, the doorway camera posed in its frame.
    let doorway = fixture::doorway();
    let camera_pose = doorway
        .pose
        .value()
        .map(|p| p.pose)
        .ok_or("the doorway camera has no pose")?;
    let mut doc = Document::new();
    let (room_def, camera_def) = (RevisionId::generate(), RevisionId::generate());
    doc.definitions.insert(room_def, part("Room"));
    doc.definitions.insert(camera_def, part("Camera"));
    let (room, camera) = (SlotId::generate(), SlotId::generate());
    let room_at = DocPose::at([2.0, 0.0, 0.0].map(Coordinate::binary));
    doc.placements
        .insert(room, Placement::new(room_def, room_at));
    doc.placements.insert(
        camera,
        Placement {
            parent: Some(room),
            ..Placement::new(camera_def, to_doc(&camera_pose))
        },
    );
    let place_dir = dir.path().join("place");
    let mut store = ModelStore::create_dir(&place_dir, doc).map_err(e)?;

    // Both providers through one interface; nothing is acquired by attaching.
    let (mut feeds, link, room_control): (Feeds, _, _) =
        fixture::feeds().ok_or("the fixture's cameras were refused")?;
    if feeds.acquiring(DOORWAY) || feeds.acquiring(TABLE) {
        outside.push("registration");
    }
    for source in [DOORWAY, TABLE] {
        if let Some(d) = feeds.descriptor(source) {
            out.push(described(d));
        }
    }
    let grant = |f: &mut Feeds, s, v, a| f.grant(s, v, a).map_err(|e| e.to_string());
    grant(&mut feeds, DOORWAY, OWNER, Access::Pixels)?;
    grant(&mut feeds, DOORWAY, VISITOR, Access::Pixels)?;
    grant(&mut feeds, TABLE, OWNER, Access::Pixels)?;
    grant(&mut feeds, TABLE, OBSERVER, Access::Metadata)?;

    // 1080p on the video path, into one shared surface.
    fixture::send_doorway(&link, FULL_HD, 1, 1);
    feeds.pump(T0);
    let owner = feeds.view(DOORWAY, OWNER, T0).map_err(|e| e.to_string())?;
    let visitor = feeds
        .view(DOORWAY, VISITOR, T0)
        .map_err(|e| e.to_string())?;
    let shared = match (&owner.pixels, &visitor.pixels) {
        (Some(a), Some(b)) => a.same(b),
        _ => false,
    };
    let oracle = room_frame(FULL_HD, 1);
    let faithful = owner.pixels.as_ref().is_some_and(|l| {
        [
            (0, 0),
            (oracle.square[0] + 2, oracle.square[1] + 2),
            (1919, 1079),
        ]
        .into_iter()
        .all(|(x, y)| l.luma(x, y) == Some(oracle.luma(x, y)))
    });
    let path = owner.frame.as_ref().map(|(m, _)| m.path);
    let wire = feeds.stats(DOORWAY).map_or(0, |s| s.encoded_bytes);
    if !shared || !faithful || owner.pixels.as_ref().map(|l| l.size()) != Some(FULL_HD) {
        outside.push("the 1080p decode");
    }
    out.push(format!(
        "Decoded {} into one shared NV12 surface on {} · 2 viewers read it in place · {wire} \
         bytes over the wire, 0 through a pipe",
        size_text(FULL_HD),
        path.map_or("no path", |p| p.describe())
    ));
    drop((owner, visitor));

    // One observation of each camera (Ailuros 16): the sensor occurrence, its calibration
    // revision, the capture mapped into this process's clock with its bound, the sequence and
    // the window a consumer admits it in. The doorway declares a 20 ms clock uncertainty, so its
    // whole age interval fits a 100 ms limit; the table producer declares none, so nothing says
    // its reading is fresh and it is withheld from control rather than assumed usable.
    const FRESH_NS: u64 = 100_000_000;
    let doorway_seen = feeds
        .observe(
            DOORWAY,
            OWNER,
            T0,
            SensorRef::occurrence("Room ▸ Camera").with_unit("esp-1"),
            "room",
            FRESH_NS,
        )
        .map_err(|e| e.to_string())?;
    let doorway_verdict = doorway_seen.usable(T0, FRESH_NS);
    let table_seen = feeds
        .observe(
            TABLE,
            OWNER,
            T0,
            SensorRef::occurrence("Room ▸ Table camera"),
            "room",
            FRESH_NS,
        )
        .ok();
    let table_verdict = table_seen
        .as_ref()
        .map(|o| o.usable(T0, FRESH_NS))
        .unwrap_or(Usable::Unbounded("no frame has come yet"));
    if !doorway_verdict.admitted() || !matches!(table_verdict, Usable::Unbounded(_)) {
        outside.push("the observation bounds");
    }
    out.push(format!(
        "Observed · {} · installation {} · calibration {} · sequence {} · capture {:.3} s ± {} ms \
         · {}",
        doorway_seen.sensor.occurrence,
        doorway_seen.installation,
        doorway_seen.calibration,
        doorway_seen.sequence,
        doorway_seen.captured.monotonic_ns as f64 / 1e9,
        doorway_seen.captured.error_ns / 1_000_000,
        doorway_verdict.reason()
    ));
    out.push(format!(
        "Observed · Room ▸ Table camera · {}",
        table_verdict.reason()
    ));
    // Stale once the doorway stops: the whole age interval is compared, not its midpoint.
    let stale_verdict = doorway_seen.usable(T0 + 3_000_000_000, FRESH_NS);
    if stale_verdict.admitted() {
        outside.push("the stale verdict");
    }
    // A moved mount invalidates the camera-to-base pose; no spatial observation is supplied
    // until independent reference points are checked against the new one.
    //
    // The camera hangs 2.5 m above the base, looking straight down its own −z: its pose carries a
    // camera-frame point to the base by adding 2.5 m of height. Three surveyed floor points,
    // seen by the camera, are carried through it and must land within 5 mm of their survey.
    let mut pose = MountPose::unchecked(
        "room",
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 2.5],
            [0.0, 0.0, 0.0, 1.0],
        ],
    );
    let before_check = pose.supplies_spatial();
    let surveyed = [[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [0.0, 0.5, 0.0]].map(|base: [f64; 3]| {
        ReferencePoint {
            base,
            observed: [base[0], base[1], base[2] - 2.5],
        }
    });
    let verified = pose.verify(&surveyed, 0.005);
    let after_check = verified.is_ok() && pose.supplies_spatial();
    let invalidated = observation::invalidate_on(Change::MountMoved {
        installation: "room".into(),
    });
    pose.invalidate();
    if before_check || !after_check || pose.supplies_spatial() || invalidated.len() < 4 {
        outside.push("the mount check");
    }
    out.push(format!(
        "Mount moved · invalidated {} · no spatial observation until the camera-to-base pose is \
         checked again",
        invalidated.join(", ")
    ));
    // The frame references these observations hold go back before the revocation below, so the
    // surface counts stay what the acquisition says they are.
    if let observation::Reading::Frame(r) = &doorway_seen.value {
        feeds.release_ref(r);
    }
    if let Some(observation::Reading::Frame(r)) = table_seen.as_ref().map(|o| &o.value) {
        feeds.release_ref(r);
    }
    drop((doorway_seen, table_seen));

    // Move the room by an accepted edit: the frustum follows, the descriptor does not change.
    let saved = feeds.descriptor(DOORWAY).map(Descriptor::encode);
    let room_pose = |s: &ModelStore| s.document().placements.get(&room).map(|p| p.pose);
    let before_pose = room_pose(&store).ok_or("the room is not placed")?;
    let before = feeds
        .frustum(DOORWAY, &to_feed(&before_pose), 5.0)
        .map_err(|e| e.to_string())?
        .ok_or("the doorway camera has no frustum")?;
    let moved = DocPose::at([3.0, 0.0, 0.0].map(Coordinate::binary));
    store
        .accept(&Edit {
            request: Text::from("camera-feeds-move-the-room"),
            actor: None,
            ops: vec![DocOp::Move {
                slot: room,
                from: before_pose,
                to: moved,
            }],
        })
        .map_err(|r| format!("the move was refused: {r:?}"))?;
    let after_pose = room_pose(&store).ok_or("the room is not placed")?;
    let after = feeds
        .frustum(DOORWAY, &to_feed(&after_pose), 5.0)
        .map_err(|e| e.to_string())?
        .ok_or("the doorway camera has no frustum")?;
    let through_store = after_pose.compose(&to_doc(&camera_pose)).metres();
    let agrees = after
        .apex
        .iter()
        .zip(through_store)
        .all(|(a, b)| (a - b).abs() < 1e-9);
    if !agrees
        || (after.apex[0] - before.apex[0] - 1.0).abs() > 1e-9
        || feeds.descriptor(DOORWAY).map(Descriptor::encode) != saved
    {
        outside.push("the moved room");
    }
    out.push(format!(
        "Moved the room 1.000 m along x · frustum apex {} → {} · descriptor unchanged",
        point(before.apex),
        point(after.apex)
    ));

    // The producer changes its format: a new generation and the delivered size.
    let generation = feeds.generation(TABLE).unwrap_or(0);
    let old_size = feeds
        .descriptor(TABLE)
        .and_then(|d| d.image.delivered)
        .unwrap_or([0, 0]);
    room_control.set_size([1280, 720]);
    feeds.pump(T0 + FRAME + 1);
    let new_generation = feeds.generation(TABLE).unwrap_or(0);
    let new_size = feeds
        .descriptor(TABLE)
        .and_then(|d| d.image.delivered)
        .unwrap_or([0, 0]);
    if new_size != [1280, 720] || new_generation != generation.saturating_add(1) {
        outside.push("the format change");
    }
    out.push(format!(
        "Format changed · Synthetic room · {} → {} · generation {generation} → {new_generation}",
        size_text(old_size),
        size_text(new_size)
    ));

    // The doorway stalls; the producer keeps going.
    let later = T0 + 3_000_000_000;
    feeds.pump(later);
    let stale = feeds
        .view(DOORWAY, OWNER, later)
        .map_err(|e| e.to_string())?;
    let age = stale.frame.as_ref().map_or(0, |(_, age)| *age);
    let stalled = matches!(stale.status, Status::Stalled { .. });
    if !stalled || feeds.status(TABLE) != Some(&Status::Live) {
        outside.push("the stall");
    }
    out.push(format!(
        "Stalled · ESP doorway camera · newest frame {:.3} s old, shown as stale · Synthetic room live",
        age as f64 / 1e9
    ));
    drop(stale);

    // A restricted observer: metadata, never pixels.
    let observed = feeds
        .view(TABLE, OBSERVER, later)
        .map_err(|e| e.to_string())?;
    if observed.pixels.is_some() {
        outside.push("the observer");
    }
    out.push(format!(
        "Observer · metadata only · {} {}, generation {}, no pixels",
        observed.descriptor.camera,
        size_text(new_size),
        observed.frame.as_ref().map_or(0, |(m, _)| m.generation)
    ));
    drop(observed);

    // Revoke the visitor (its lease goes), then the owner (the camera is released).
    let held = feeds.pool().held();
    feeds.revoke(DOORWAY, VISITOR).map_err(|e| e.to_string())?;
    let still = feeds.acquiring(DOORWAY);
    feeds.revoke(DOORWAY, OWNER).map_err(|e| e.to_string())?;
    let released = !feeds.acquiring(DOORWAY) && feeds.status(DOORWAY) == Some(&Status::Idle);
    let left = feeds.pool().held();
    if !still || !released || left >= held {
        outside.push("the revocation");
    }
    out.push(format!(
        "Revoked the visitor, then the owner · the doorway camera released, its preview dropped · \
         surfaces held {held} → {left} of {SURFACES}"
    ));

    // Metadata-only access holds no surface and must not keep the table provider open.
    feeds.revoke(TABLE, OWNER).map_err(|e| e.to_string())?;
    if feeds.acquiring(TABLE) || feeds.pool().held() != 0 {
        outside.push("the last table viewer");
    }
    feeds.revoke(TABLE, OBSERVER).map_err(|e| e.to_string())?;

    // Save the descriptors beside the place, reopen both and audit every file.
    let cameras = dir.path().join("cameras");
    std::fs::create_dir_all(&cameras).map_err(e)?;
    let mut descriptors = Vec::new();
    for source in [DOORWAY, TABLE] {
        if let Some(d) = feeds.descriptor(source) {
            std::fs::write(cameras.join(format!("{}.descriptor", source.0)), d.encode())
                .map_err(e)?;
            descriptors.push(d.clone());
        }
    }
    drop(store);
    let (reopened, _) = ModelStore::open_dir(&place_dir).map_err(e)?;
    let placed = reopened
        .document()
        .placements
        .get(&camera)
        .is_some_and(|p| p.parent == Some(room))
        && room_pose(&reopened) == Some(moved);
    let mut back = Vec::new();
    for d in &descriptors {
        let bytes = std::fs::read(cameras.join(format!("{}.descriptor", d.source.0))).map_err(e)?;
        back.push(Descriptor::decode(&bytes).map_err(|e| e.to_string())?);
    }
    let mut saved_files = Vec::new();
    files(dir.path(), &mut saved_files).map_err(e)?;
    let bytes: usize = saved_files.iter().map(Vec::len).sum();
    let row: Vec<u8> = (0..256).map(|x| oracle.luma(x, oracle.square[1])).collect();
    let contains = |file: &[u8], needle: &[u8]| file.windows(needle.len()).any(|w| w == needle);
    let leaked = saved_files.iter().any(|f| {
        contains(f, &SYNTHETIC_MAGIC)
            || contains(f, &row)
            || contains(f, b"iroh:doorway-device")
            || contains(f, b"ailuros device key")
    });
    if !placed || back != descriptors || leaked {
        outside.push("the saved place");
    }
    out.push(format!(
        "Saved and reopened · {} descriptors and the camera's placement under the moved room · \
         audited {} files, {bytes} bytes: no frame, no endpoint, no credential",
        back.len(),
        saved_files.len()
    ));
    drop(dir);

    let status = if outside.is_empty() {
        format!(
            "{TITLE}: two providers attached to the room; the frustum follows the room; format \
             change, stall and revocation handled; no raw frame saved"
        )
    } else {
        format!("{TITLE}: outside the expectation at {}", outside.join(", "))
    };
    Ok((status, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_camera_feeds_bench_attaches_follows_releases_and_saves_no_frame() {
        let (status, lines) = showcase();
        assert_eq!(
            status,
            "Camera feeds: two providers attached to the room; the frustum follows the room; \
             format change, stall and revocation handled; no raw frame saved",
            "{lines:#?}"
        );
        assert!(lines.iter().any(|l| l.starts_with(
            "Moved the room 1.000 m along x · frustum apex (2.000, 0.000, 2.500) → (3.000, 0.000, 2.500)"
        )), "{lines:#?}");
        assert!(
            lines.iter().any(|l| l
                == "Format changed · Synthetic room · 640 × 480 → 1280 × 720 · generation 1 → 2")
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("Stalled · ESP doorway camera · newest frame 3.000 s old"))
        );
    }
}
