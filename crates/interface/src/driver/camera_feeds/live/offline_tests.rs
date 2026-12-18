//! The Signal snapshots are local test inputs. Use real JPEG bytes and a CPU
//! decoder here so these checks need neither a receiver nor a display driver.
use super::*;
use engine::signal_streams::{Metadata, Value};
use lince_av::feed::{
    STALL_NS, Status,
    decode::{DecodeError, DecodePath, Lease, MOD_LINEAR},
};
use tokio::sync::watch;

#[derive(Debug)]
struct GreyJpeg(DecodePath);

impl Decoder for GreyJpeg {
    fn name(&self) -> &str {
        "offline grayscale JPEG"
    }

    fn path(&self) -> DecodePath {
        self.0
    }

    fn supports(&self, encoding: Encoding) -> bool {
        encoding == Encoding::Jpeg
    }

    fn decode(&mut self, bytes: &[u8], _: Encoding, pool: &Pool) -> Result<Lease, DecodeError> {
        assert_eq!(self.0, DecodePath::Cpu);
        let grey = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)
            .map_err(|e| DecodeError::Malformed(e.to_string()))?
            .into_luma8();
        let (w, h) = grey.dimensions();
        pool.fill([w, h], |layout, pixels| {
            pixels.fill(128);
            let rows = pixels.chunks_mut(layout.pitch as usize);
            for (row, src) in rows.zip(grey.as_raw().chunks_exact(w as usize)) {
                row[..src.len()].copy_from_slice(src);
            }
        })
    }
}

fn snapshot(sequence: u64, [w, h]: [u32; 2]) -> Snapshot {
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut bytes)
        .encode(
            &vec![85; (w * h) as usize],
            w,
            h,
            image::ExtendedColorType::L8,
        )
        .unwrap();
    Snapshot {
        epoch: "offline".into(),
        consumers: 1,
        status: "Live".into(),
        value: Some(Arc::new(Value {
            authenticated_iroh: true,
            source: None,
            metadata: Metadata {
                epoch: "offline".into(),
                sequence,
                captured_at: 100,
                content_type: "image/jpeg".into(),
            },
            bytes: bytes.into(),
            received: Instant::now(),
        })),
    }
}

fn wire(updates: watch::Receiver<Snapshot>) -> EspWire {
    EspWire::new(move || {
        let mut rx = updates.clone();
        Ok(Box::new(Reader {
            snapshot: move || rx.borrow_and_update().clone(),
            last: None,
            chunk: Cursor::default(),
        }))
    })
}

const ENDPOINT: &str = "offline-camera-signal";

#[test]
fn three_views_share_one_jpeg_recover_after_stall_and_release_all_references() {
    let (tx, rx) = watch::channel(snapshot(1, FULL_HD));
    let mut feeds = attach(
        1,
        ENDPOINT.into(),
        wire(rx),
        Box::new(GreyJpeg(DecodePath::Cpu)),
    )
    .unwrap();
    assert_eq!(feeds.pump(1).decoded, 1);
    assert_eq!(feeds.pump(2).decoded, 0);
    let generation = feeds.generation(DOORWAY).unwrap();
    {
        let leases = VIEWERS.map(|viewer| feeds.view(DOORWAY, viewer, 2).unwrap().pixels.unwrap());
        assert!(leases.iter().all(|lease| lease.same(&leases[0])));
        assert_eq!(feeds.pool().held(), 1);
        assert_eq!(leases[0].size(), FULL_HD);
        assert_eq!(leases[0].layout().pitch % 64, 0);
        assert_eq!(leases[0].layout().modifier, MOD_LINEAR);
        assert_eq!(leases[0].luma(1919, 1079), Some(85));
        let descriptor = feeds.descriptor(DOORWAY).unwrap();
        let encoded = descriptor.encode();
        assert_eq!(&Descriptor::decode(&encoded).unwrap(), descriptor);
        for needle in [ENDPOINT.as_bytes(), &[85; 64], &[0xff, 0xd8, 0xff]] {
            assert!(!encoded.windows(needle.len()).any(|w| w == needle));
        }
    }
    let later = STALL_NS + 2;
    assert_eq!(feeds.pump(later).stalled, 1);
    assert!(matches!(
        feeds.status(DOORWAY),
        Some(Status::Stalled { .. })
    ));
    tx.send(snapshot(2, [1264, 720])).unwrap();
    assert_eq!(feeds.pump(later + 1).decoded, 1);
    assert_eq!(feeds.status(DOORWAY), Some(&Status::Live));
    assert_eq!(feeds.generation(DOORWAY), Some(generation + 1));
    for viewer in VIEWERS {
        let lease = feeds
            .view(DOORWAY, viewer, later + 1)
            .unwrap()
            .pixels
            .unwrap();
        assert_eq!(lease.size(), [1264, 720]);
        assert_eq!(lease.layout().pitch, 1280);
    }
    let frame = feeds
        .frame_ref(DOORWAY, VIEWERS[0], later + 1, 100)
        .unwrap();
    assert!(feeds.peek(&frame, later + 1).is_ok());
    assert_eq!(feeds.refs_held(DOORWAY), 1);
    revoke(&mut feeds).unwrap();
    assert!(feeds.peek(&frame, later + 1).is_err());
    assert_eq!(feeds.refs_held(DOORWAY), 0);
    assert_eq!(feeds.pool().held(), 0);
    assert!(!feeds.acquiring(DOORWAY));
    assert_eq!(tx.receiver_count(), 1); // Only the provider factory still holds a receiver.
    drop(feeds);
    assert_eq!(tx.receiver_count(), 0);
}

#[test]
fn pipe_decoder_and_unauthenticated_signal_are_refused_before_decode() {
    let mut input = snapshot(1, [32, 24]);
    Arc::make_mut(input.value.as_mut().unwrap()).authenticated_iroh = false;
    let (_tx, rx) = watch::channel(input);
    let pipe = attach(
        1,
        ENDPOINT.into(),
        wire(rx.clone()),
        Box::new(GreyJpeg(DecodePath::Pipe)),
    );
    assert!(matches!(pipe, Err(e) if e.contains("pipe")));
    let mut feeds = attach(
        1,
        ENDPOINT.into(),
        wire(rx),
        Box::new(GreyJpeg(DecodePath::Cpu)),
    )
    .unwrap();
    assert_eq!(feeds.pump(1).decoded, 0);
    assert!(
        matches!(feeds.status(DOORWAY), Some(Status::Failed(e)) if e.contains("authenticated"))
    );
    assert_eq!(feeds.pool().held(), 0);
}
