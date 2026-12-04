//! Media nodes through the stage double: a stream's consumer end goes to the Stage with an image
//! slot, the node draws one prim that names the slot, the slot is dropped with the node, and a
//! node built again asks its source for a stream again.

use lince_content::harness::{StageDouble, headless_content};
use lince_content::image::ImageFit;
use lince_content::media::MediaSource;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::text::face_from_bytes;
use lince_content::world::World;
use lince_wire::media::{MediaClock, StreamWriter, stream};
use lince_wire::{FontDb, Kind, Lod, Wake};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

fn double() -> StageDouble {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    StageDouble::new(c, block, [1280.0, 800.0])
}

/// A source as the Program makes it: each node that shows it gets a consumer end of its own; the
/// producers' ends are kept here, newest last.
fn source(size: [u32; 2]) -> (MediaSource, Arc<Mutex<Vec<StreamWriter>>>) {
    let writers = Arc::new(Mutex::new(Vec::new()));
    let kept = writers.clone();
    let clock = Arc::new(MediaClock::new());
    let wake = Wake::eventfd().unwrap();
    let source = MediaSource::new(size, move || {
        let (writer, consumer) = stream(clock.clone(), wake.clone());
        kept.lock().unwrap().push(writer);
        Some(consumer)
    });
    (source, writers)
}

#[test]
fn a_media_node_hands_its_stream_to_the_stage_and_drops_it_when_it_goes() {
    let mut d = double();
    let (video, writers) = source([640, 360]);
    let shown = video.clone();
    d.w().add_item(
        1,
        "Video",
        Rc::new(move |w: &mut World, _, root| {
            w.media(
                root,
                LayoutStyle::default().fixed(320.0, 240.0),
                Visual::NONE,
                &shown,
                ImageFit::Contain,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [400.0, 300.0], Lod::Live);
    d.pump();
    d.pump();
    assert_eq!((d.streams.len(), writers.lock().unwrap().len()), (1, 1));
    let slot = *d.streams.keys().next().unwrap();
    let prims = d.prims(1);
    let picture: Vec<_> = prims
        .iter()
        .filter(|(p, _)| p.kind_bits() == Kind::Image as u32 && p.style >> 12 == slot)
        .collect();
    assert_eq!(picture.len(), 1, "one prim names the slot");
    assert_eq!(picture[0].0.a, [0.0, 30.0, 320.0, 180.0]);
    assert!(
        prims
            .iter()
            .any(|(p, _)| p.kind_bits() == Kind::Rect as u32 && p.a == [0.0, 0.0, 320.0, 240.0]),
        "the backdrop fills the node"
    );
    assert!(!writers.lock().unwrap()[0].consumer_gone());
    d.w().release_item(1);
    d.pump();
    d.pump();
    assert!(d.streams.is_empty(), "nothing shows it: dropped");
    assert!(writers.lock().unwrap()[0].consumer_gone());
    assert_eq!(
        (
            d.c.w.media.stats.attached,
            d.c.w.media.stats.dropped,
            d.c.w.media.nodes.len()
        ),
        (1, 1, 0)
    );
}

#[test]
fn a_node_built_again_asks_for_the_stream_again_and_one_with_no_stream_shows_its_backdrop() {
    let mut d = double();
    let (video, writers) = source([640, 360]);
    let shown = video.clone();
    d.w().add_item(
        1,
        "Video",
        Rc::new(move |w: &mut World, _, root| {
            w.media(
                root,
                LayoutStyle::default()
                    .w(Sizing::Fixed(320.0))
                    .h(Sizing::Fit),
                Visual::NONE,
                &shown,
                ImageFit::Fill,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [400.0, 300.0], Lod::Live);
    d.pump();
    d.pump();
    let prims = d.prims(1);
    assert!(
        prims
            .iter()
            .any(|(p, _)| p.kind_bits() == Kind::Image as u32 && p.a == [0.0, 0.0, 320.0, 180.0]),
        "laid out by the pictures' shape"
    );
    d.w().release_item(1);
    d.pump();
    d.pump();
    d.place(1, [0.0, 0.0], [400.0, 300.0], Lod::Live);
    d.pump();
    d.pump();
    assert_eq!((d.streams.len(), writers.lock().unwrap().len()), (1, 2));
    assert!(
        writers.lock().unwrap()[0].consumer_gone() && !writers.lock().unwrap()[1].consumer_gone()
    );
    let over = MediaSource::new([640, 360], || None);
    d.w().add_item(
        2,
        "Over",
        Rc::new(move |w: &mut World, _, root| {
            w.media(
                root,
                LayoutStyle::default().fixed(320.0, 180.0),
                Visual::NONE,
                &over,
                ImageFit::Contain,
            );
        }),
    );
    d.place(2, [500.0, 0.0], [400.0, 300.0], Lod::Live);
    d.pump();
    d.pump();
    let prims = d.prims(2);
    assert!(
        prims
            .iter()
            .all(|(p, _)| p.kind_bits() != Kind::Image as u32)
    );
    assert!(
        prims
            .iter()
            .any(|(p, _)| p.kind_bits() == Kind::Rect as u32)
    );
    assert_eq!(d.streams.len(), 1);
}
