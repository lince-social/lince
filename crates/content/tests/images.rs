//! Pictures through the stage double: decoded at the size the view shows them, sent to an image
//! slot, sent again sharper when shown larger, given back when nothing shows them, and sent
//! smaller when the Stage refuses one.

use lince_content::harness::{StageDouble, headless_content};
use lince_content::image::ImageFit;
use lince_content::rows::Role;
use lince_content::style::{LayoutStyle, Visual};
use lince_content::text::face_from_bytes;
use lince_content::world::World;
use lince_wire::{FontDb, Kind, Lod, UiEvent};
use std::rc::Rc;
use std::sync::Arc;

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

fn png(w: u32, h: u32) -> Arc<[u8]> {
    let img = image::RgbaImage::from_fn(w, h, |x, y| {
        image::Rgba([(x % 256) as u8, (y % 256) as u8, 128, 255])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    Arc::from(out.into_inner())
}

#[test]
fn a_picture_is_sent_at_the_size_it_is_shown_and_given_back_when_gone() {
    let mut d = double();
    let key = d.w().image_from_bytes(png(1600, 1200));
    d.w().add_item(
        1,
        "Photo",
        Rc::new(move |w: &mut World, _, root| {
            let n = w.image(
                root,
                LayoutStyle::default().fixed(200.0, 150.0),
                Visual::NONE,
                key,
                ImageFit::Contain,
            );
            w.semantics(
                n,
                lince_content::rows::Semantics {
                    role: Role::Image,
                    name: Some("A gradient".into()),
                    ..Default::default()
                },
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    d.pump();
    assert_eq!(d.images.len(), 1, "one slot");
    let (&slot, (size, px)) = d.images.iter().next().unwrap();
    assert_eq!(*size, [256, 192]);
    assert_eq!(px.len(), 256 * 192 * 4);
    let prims = d.prims(1);
    assert!(
        prims
            .iter()
            .any(|(p, _)| p.kind_bits() == Kind::Image as u32 && p.style >> 12 == slot),
        "an image prim names the slot"
    );
    assert!(
        prims
            .iter()
            .any(|(p, _)| p.kind_bits() == Kind::Rect as u32 && p.colour >> 24 == 255),
        "a placeholder of the picture's average colour under it"
    );
    d.zoom = 3.0;
    d.relevel();
    d.pump();
    d.pump();
    assert_eq!(d.images[&slot].0, [1024, 768], "sharper, same slot");
    d.w().release_item(1);
    d.pump();
    d.pump();
    assert!(d.images.is_empty(), "nothing shows it: dropped");
    assert_eq!(d.c.w.images.resident, 0);
}

/// A picture shown smaller than its version gets a smaller one in the same slot after 5 s at that
/// size, its memory given back, and not before (a pan or a zoom passing by decodes nothing again);
/// shown larger again, a sharper one comes at once (render's round 12 under main's one-off).
#[test]
fn a_picture_shown_smaller_gets_a_smaller_version_after_five_seconds_and_not_before() {
    let clock = lince_wire::time::test_clock::VirtualClock::new();
    lince_wire::time::test_clock::install(Some(clock.clone()));
    let mut d = double();
    let key = d.w().image_from_bytes(png(1600, 1200));
    d.w().add_item(
        1,
        "Photo",
        Rc::new(move |w: &mut World, _, root| {
            w.image(
                root,
                LayoutStyle::default().fixed(200.0, 150.0),
                Visual::NONE,
                key,
                ImageFit::Contain,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    d.pump();
    d.zoom = 3.0;
    d.relevel();
    d.pump();
    d.pump();
    let (&slot, (size, _)) = d.images.iter().next().unwrap();
    assert_eq!(*size, [1024, 768]);
    let big = d.c.w.images.resident;
    d.zoom = 1.0;
    d.relevel();
    for _ in 0..49 {
        clock.advance(100_000_000);
        d.pump();
    }
    assert_eq!(
        d.images[&slot].0,
        [1024, 768],
        "not before 5 s at the smaller size"
    );
    clock.advance(200_000_000);
    d.pump();
    d.pump();
    assert_eq!(d.images[&slot].0, [256, 192], "smaller, same slot");
    assert!(
        d.c.w.images.resident < big / 10,
        "{} of {big} bytes",
        d.c.w.images.resident
    );
    d.zoom = 3.0;
    d.relevel();
    d.pump();
    d.pump();
    assert_eq!(d.images[&slot].0, [1024, 768], "sharper at once");
    lince_wire::time::test_clock::install(None);
}

#[test]
fn a_refused_version_is_sent_again_at_half_its_size() {
    let mut d = double();
    let key = d.w().image_from_bytes(png(1600, 1200));
    d.w().add_item(
        1,
        "Photo",
        Rc::new(move |w: &mut World, _, root| {
            w.image(
                root,
                LayoutStyle::default().fixed(400.0, 300.0),
                Visual::NONE,
                key,
                ImageFit::Fill,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [500.0, 400.0], Lod::Live);
    d.pump();
    d.pump();
    let (&slot, (size, _)) = d.images.iter().next().unwrap();
    assert_eq!(*size, [512, 384]);
    d.send(UiEvent::ImageFailed { slot });
    d.pump();
    d.pump();
    assert_eq!(
        d.images[&slot].0,
        [256, 192],
        "half the refused size, same slot"
    );
}

/// A picture with transparent parts (a mesh's picture over its Sand) shows what is behind it
/// there: no box of its average colour under it.
#[test]
fn a_picture_with_transparent_parts_has_no_placeholder_under_it() {
    let mut d = double();
    let img = image::RgbaImage::from_fn(64, 64, |x, _| {
        image::Rgba([200, 60, 220, if x < 16 { 255 } else { 0 }])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    let key = d.w().image_from_bytes(Arc::from(out.into_inner()));
    d.w().add_item(
        1,
        "Mesh",
        Rc::new(move |w: &mut World, _, root| {
            w.image(
                root,
                LayoutStyle::default().fixed(64.0, 64.0),
                Visual::NONE,
                key,
                ImageFit::Contain,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [100.0, 100.0], Lod::Live);
    d.pump();
    d.pump();
    let prims = d.prims(1);
    assert!(
        prims
            .iter()
            .any(|(p, _)| p.kind_bits() == Kind::Image as u32),
        "the picture"
    );
    assert!(
        !prims
            .iter()
            .any(|(p, _)| p.kind_bits() == Kind::Rect as u32),
        "nothing under it"
    );
}

#[test]
fn a_live_canvas_keeps_its_first_drawing_through_layout_zoom_and_release() {
    let mut d = double();
    let first: Arc<[u8]> = Arc::from(vec![7; 64 * 32 * 4]);
    let initial = first.clone();
    let key = Rc::new(std::cell::Cell::new(None));
    let canvas = key.clone();
    d.w().add_item(
        1,
        "Canvas",
        Rc::new(move |w: &mut World, _, root| {
            let k = w.image_canvas([64, 32]);
            canvas.set(Some(k));
            w.image(
                root,
                LayoutStyle::default().fixed(64., 32.),
                Visual::NONE,
                k,
                ImageFit::Fill,
            );
            w.set_image_pixels(k, [64, 32], initial.clone());
        }),
    );
    d.place(1, [0., 0.], [100., 100.], Lod::Live);
    d.pump();
    let k = key.get().unwrap();
    assert_eq!(d.images.len(), 1);
    let slot = *d.images.keys().next().unwrap();
    assert_eq!(d.images[&slot], ([64, 32], first));
    assert!(
        d.prims(1)
            .iter()
            .any(|(p, _)| p.kind_bits() == Kind::Image as u32 && p.id_bits() == slot)
    );
    let changed: Arc<[u8]> = Arc::from(vec![23; 64 * 32 * 4]);
    d.w().set_image_pixels(k, [64, 32], changed.clone());
    d.w().set_image_pixels(k, [64, 32], Arc::from([1u8; 4]));
    d.zoom = 3.;
    d.relevel();
    d.pump();
    d.pump();
    assert_eq!(d.images[&slot], ([64, 32], changed));
    assert!(d.c.w.images.entries[&k].pending.is_none());
    assert!(d.c.w.images.entries[&k].bytes.is_none());
    d.w().release_item(1);
    d.pump();
    d.pump();
    assert!(d.images.is_empty());
    assert!(!d.c.w.images.entries.contains_key(&k));
    assert_eq!(d.c.w.images.resident, 0);
}

/// A picture that changes by itself: new pixels go to the slot it has, with no decode; a picture
/// not shown takes none.
#[test]
fn new_pixels_of_a_shown_picture_go_to_its_slot() {
    let mut d = double();
    let key = d.w().image_from_bytes(png(64, 32));
    let unshown = d.w().image_from_bytes(png(64, 32));
    d.w().add_item(
        1,
        "Moving",
        Rc::new(move |w: &mut World, _, root| {
            w.image(
                root,
                LayoutStyle::default().fixed(64.0, 32.0),
                Visual::NONE,
                key,
                ImageFit::Contain,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [100.0, 100.0], Lod::Live);
    d.pump();
    d.pump();
    let (&slot, _) = d.images.iter().next().expect("its slot");
    let pixels: Arc<[u8]> = Arc::from(vec![7u8; 64 * 32 * 4]);
    d.w().set_image_pixels(key, [64, 32], pixels.clone());
    d.w().set_image_pixels(unshown, [64, 32], pixels.clone());
    d.w()
        .set_image_pixels(key, [128, 32], Arc::from(vec![1u8; 128 * 32 * 4]));
    d.pump();
    assert_eq!(
        d.images.len(),
        1,
        "the same slot, nothing for the picture not shown"
    );
    assert_eq!(
        (d.images[&slot].0, &*d.images[&slot].1),
        ([64, 32], &*pixels),
        "the new pixels; none larger than the picture"
    );
}

#[test]
fn a_picture_that_is_not_one_draws_its_placeholder_only() {
    let mut d = double();
    let key = d.w().image_from_bytes(Arc::from(b"not a picture".to_vec()));
    d.w().add_item(
        1,
        "Broken",
        Rc::new(move |w: &mut World, _, root| {
            w.image(
                root,
                LayoutStyle::default().fixed(100.0, 100.0),
                Visual::NONE,
                key,
                ImageFit::Contain,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [200.0, 200.0], Lod::Live);
    d.pump();
    d.pump();
    assert!(d.images.is_empty());
    assert!(
        d.c.w.images.entries[&key].error.is_some(),
        "why it cannot be shown is kept"
    );
}

/// A picture card's summary shows its picture (C-107). One the component names, drawn as a summary
/// before the item was ever built, gets a thumbnail at the summary's largest drawn size (the box
/// at the Live threshold, 0.45). A card whose root shows a picture filling it is one by itself:
/// while it is built its summary shows its Live version, once let go the thumbnail made
/// meanwhile, and when it is removed the thumbnail is given back.
#[test]
fn a_picture_cards_summary_shows_its_picture() {
    use lince_content::style::Sizing;
    use lince_content::world::Builder;
    let mut d = double();
    let (k1, k2) = (
        d.w().image_from_bytes(png(1600, 1200)),
        d.w().image_from_bytes(png(800, 600)),
    );
    let card = |key| -> Builder {
        Rc::new(move |w: &mut World, _, root| {
            w.image(
                root,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
                Visual::NONE,
                key,
                ImageFit::Fill,
            );
        })
    };
    d.w().add_item(1, "Picture 1", card(k1));
    d.w().add_item(2, "Picture 2", card(k2));
    let image_slot = |d: &StageDouble, item| {
        d.prims(item)
            .iter()
            .find(|(p, _)| p.kind_bits() == Kind::Image as u32)
            .map(|(p, _)| p.style >> 12)
    };
    d.w().summary_picture_key(2, Some((k2, ImageFit::Fill)));
    d.place(2, [400.0, 0.0], [320.0, 180.0], Lod::Summary);
    d.pump();
    d.pump();
    assert!(!d.c.w.items[&2].is_live(), "never built");
    let slot2 = image_slot(&d, 2).expect("the summary draws the picture");
    assert_eq!(
        d.images[&slot2].0,
        [108, 81],
        "the 800 × 600 picture within the box at 0.45 (144 × 81)"
    );
    let prims = d.prims(2);
    assert!(
        prims
            .iter()
            .any(|(p, _)| p.kind_bits() == Kind::Rect as u32 && p.colour >> 24 == 170),
        "a band behind the title"
    );
    assert!(d.glyph_count(2) > 0, "and the title");
    d.place(1, [0.0, 0.0], [320.0, 180.0], Lod::Live);
    d.pump();
    d.pump();
    let live = d.c.w.images.entries[&k1].slot.expect("a Live version");
    let decoded = d.c.w.images.stats.thumbs_decoded;
    assert!(
        d.c.w.images.entries[&k1].thumb_ready.is_some(),
        "its thumbnail made with the Live version (C-111)"
    );
    d.demand(1, Lod::Summary);
    d.pump();
    d.pump();
    assert_eq!(
        image_slot(&d, 1),
        Some(live),
        "while built, the Live version"
    );
    d.w().release_item(1);
    d.pump();
    d.pump();
    let thumb = image_slot(&d, 1).expect("still the picture");
    assert_ne!(thumb, live);
    assert_eq!(d.images[&thumb].0, [108, 81]);
    assert_eq!(
        (
            d.c.w.images.stats.thumbs_decoded,
            d.c.w.images.stats.thumbs_from_live
        ),
        (decoded, 1),
        "sent, not decoded again"
    );
    let reference = lince_content::image::decode_thumb(&png(1600, 1200), [144, 81]).unwrap();
    let diff = d.images[&thumb]
        .1
        .iter()
        .zip(reference.pixels.iter())
        .map(|(a, b)| a.abs_diff(*b) as u64)
        .sum::<u64>()
        / reference.pixels.len() as u64;
    assert!(diff <= 12, "mean difference {diff} per channel");
    assert!(
        !d.images.contains_key(&live),
        "the Live version was given back"
    );
    d.w().remove_item(1);
    d.pump();
    d.pump();
    assert!(!d.images.contains_key(&thumb));
    assert!(d.images.contains_key(&slot2), "the other card's stays");
}

/// A summary's picture by source is fetched only when a summary shows it; once its thumbnail
/// came, its bytes go (the thumbnail is all a summary needs) and the thumbnail stays.
#[test]
fn a_summary_picture_by_source_is_fetched_only_when_a_summary_needs_it() {
    use lince_content::bus::{Body, Envelope, Request};
    let mut d = double();
    d.w()
        .add_item(3, "Picture 3", Rc::new(|_: &mut World, _, _| {}));
    d.w()
        .summary_picture(3, "blob:pic-3", 1 << 20, ImageFit::Fill);
    d.pump();
    let fetches = |d: &StageDouble| -> Vec<u64> {
        d.c.w
            .store
            .out
            .iter()
            .filter_map(|r| match r {
                Request::Fetch { id, source, .. } if &**source == "blob:pic-3" => Some(*id),
                _ => None,
            })
            .collect()
    };
    assert!(fetches(&d).is_empty(), "not shown: not fetched");
    d.place(3, [0.0, 0.0], [320.0, 180.0], Lod::Summary);
    d.pump();
    let f = fetches(&d);
    assert_eq!(f.len(), 1, "shown as a summary: fetched once");
    d.c.bus.push_back(Envelope {
        stamp: 1,
        body: Body::Fetched {
            id: f[0],
            result: Ok(png(800, 600)),
        },
    });
    d.pump();
    d.pump();
    d.pump();
    let e = &d.c.w.images.entries[&d.c.w.images.sources["blob:pic-3"]];
    let (slot, size) = e.thumb.expect("a thumbnail");
    assert_eq!(size, [108, 81]);
    assert!(e.bytes.is_none(), "the bytes went once the thumbnail came");
    assert!(d.images.contains_key(&slot));
    assert!(
        d.prims(3)
            .iter()
            .any(|(p, _)| p.kind_bits() == Kind::Image as u32 && p.style >> 12 == slot)
    );
}

/// A picture by source: one fetch per source however many nodes show it, nothing to send before
/// its bytes land, then decoded at the size shown; when nothing shows it, its slot and bytes go,
/// and a fetch still on its way is cancelled.
#[test]
fn a_picture_by_source_is_fetched_once_and_let_go_when_nothing_shows_it() {
    use lince_content::bus::{Body, Envelope, Request};
    let mut d = double();
    d.w().add_item(
        1,
        "Photos",
        Rc::new(|w: &mut World, _, root| {
            for _ in 0..3 {
                w.image_source(
                    root,
                    LayoutStyle::default().fixed(100.0, 75.0),
                    Visual::NONE,
                    "blob:photo-1",
                    1 << 20,
                    ImageFit::Contain,
                );
            }
        }),
    );
    d.place(1, [0.0, 0.0], [400.0, 300.0], Lod::Live);
    d.pump();
    let fetches: Vec<u64> =
        d.c.w
            .store
            .out
            .iter()
            .filter_map(|r| match r {
                Request::Fetch { id, source, .. } if &**source == "blob:photo-1" => Some(*id),
                _ => None,
            })
            .collect();
    assert_eq!(fetches.len(), 1, "one fetch for three nodes");
    assert!(d.images.is_empty(), "nothing to send before the bytes");
    d.c.bus.push_back(Envelope {
        stamp: 1,
        body: Body::Fetched {
            id: fetches[0],
            result: Ok(png(800, 600)),
        },
    });
    d.pump();
    d.pump();
    assert_eq!(d.images.len(), 1, "one slot for the three nodes");
    assert_eq!(d.images.values().next().unwrap().0, [128, 96]);
    assert_eq!(d.c.w.images.stats.landed, 1);
    d.w().release_item(1);
    d.pump();
    d.pump();
    assert!(d.images.is_empty(), "the slot went");
    assert!(
        d.c.w.images.sources.is_empty() && d.c.w.images.entries.is_empty(),
        "the bytes went"
    );
    d.w().add_item(
        2,
        "Far",
        Rc::new(|w: &mut World, _, root| {
            w.image_source(
                root,
                LayoutStyle::default().fixed(100.0, 75.0),
                Visual::NONE,
                "https://far.example/away.png",
                4 << 20,
                ImageFit::Contain,
            );
        }),
    );
    d.place(2, [0.0, 400.0], [200.0, 100.0], Lod::Live);
    d.pump();
    let far =
        d.c.w
            .store
            .out
            .iter()
            .rev()
            .find_map(|r| match r {
                Request::Fetch { id, .. } => Some(*id),
                _ => None,
            })
            .unwrap();
    d.w().release_item(2);
    d.pump();
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::CancelFetch { id } if *id == far)),
        "cancelled"
    );
    assert_eq!(d.c.w.images.stats.cancelled, 1);
}

/// The measurement of pictures' levels of detail (render's round 12 under main's one-off; build
/// with `--features measure`: `--release --features measure -- --ignored --nocapture
/// measure_picture_levels`): sixteen
/// large sources — twelve camera-sized JPEGs (4,000 × 3,000) and four PNGs (2,000 × 1,500) — shown
/// as 200 × 150 cards: the time to their first versions and the bytes the Stage holds for them
/// (the textures with their mips: its GPU memory for pictures); a JPEG's decode by DCT scaling
/// against a full decode resampled; one card zoomed in eight times and out again (its sharper
/// version at once, the smaller one back 5 s later); and the versions made while all cards pan
/// and zoom between 1 and 1.5 for a while (no churn: one sharper version each, nothing back
/// while they keep coming back within 5 s).
#[cfg(feature = "measure")]
#[test]
#[ignore = "a measurement: build with --features measure"]
fn measure_picture_levels() {
    use lince_wire::ItemId;
    use std::time::Instant;
    let clock = lince_wire::time::test_clock::VirtualClock::new();
    lince_wire::time::test_clock::install(Some(clock.clone()));
    let jpeg = |w: u32, h: u32, seed: u32| -> Arc<[u8]> {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            let n = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503) ^ seed)
                .wrapping_mul(2_246_822_519)
                >> 27;
            image::Rgb([
                ((x * 255 / w) as u8).wrapping_add(n as u8),
                ((y * 255 / h) as u8).wrapping_add(n as u8),
                (seed * 37) as u8,
            ])
        });
        let mut out = std::io::Cursor::new(Vec::new());
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
            .encode_image(&img)
            .unwrap();
        Arc::from(out.into_inner())
    };
    let sources: Vec<Arc<[u8]>> = (0..16u32)
        .map(|k| {
            if k < 12 {
                jpeg(4000, 3000, k)
            } else {
                png(2000, 1500)
            }
        })
        .collect();
    let mut scaled_ms = Vec::new();
    let mut full_ms = Vec::new();
    for s in &sources[..12] {
        let t = Instant::now();
        let v = lince_content::image::decode(s, [200, 150]).expect("decoded");
        scaled_ms.push(t.elapsed().as_secs_f64() * 1e3);
        assert_eq!(v.size, [256, 192]);
        let t = Instant::now();
        let img = image::load_from_memory(s).unwrap().resize_exact(
            256,
            192,
            image::imageops::FilterType::Triangle,
        );
        full_ms.push(t.elapsed().as_secs_f64() * 1e3);
        assert_eq!((img.width(), img.height()), (256, 192));
    }
    let median = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let mut d = double();
    for (k, s) in sources.iter().enumerate() {
        let key = d.w().image_from_bytes(s.clone());
        d.w().add_item(
            k as ItemId + 1,
            "Photo",
            Rc::new(move |w: &mut World, _, root| {
                w.image(
                    root,
                    LayoutStyle::default().fixed(200.0, 150.0),
                    Visual::NONE,
                    key,
                    ImageFit::Fill,
                );
            }),
        );
    }
    let t = Instant::now();
    for k in 0..16 as ItemId {
        d.place(
            k + 1,
            [(k % 4) as f32 * 220.0, (k / 4) as f32 * 170.0],
            [200.0, 150.0],
            Lod::Live,
        );
    }
    while d.images.len() < 16 && t.elapsed().as_secs() < 120 {
        d.pump();
    }
    let first_ms = t.elapsed().as_secs_f64() * 1e3;
    let small = d.c.w.images.resident;
    let mut seen: std::collections::HashMap<u32, [u32; 2]> =
        d.images.iter().map(|(s, (z, _))| (*s, *z)).collect();
    let mut versions = 0usize;
    let count = |d: &StageDouble,
                 seen: &mut std::collections::HashMap<u32, [u32; 2]>,
                 versions: &mut usize| {
        for (s, (z, _)) in &d.images {
            if seen.insert(*s, *z) != Some(*z) {
                *versions += 1;
            }
        }
    };
    let t = Instant::now();
    d.send(UiEvent::Demand {
        item: 1,
        level: Lod::Live,
        scale: 8.0,
        moving: false,
    });
    d.pump();
    d.pump();
    let zoom_ms = t.elapsed().as_secs_f64() * 1e3;
    count(&d, &mut seen, &mut versions);
    let zoomed = d.c.w.images.resident;
    d.send(UiEvent::Demand {
        item: 1,
        level: Lod::Live,
        scale: 1.0,
        moving: false,
    });
    for _ in 0..52 {
        clock.advance(100_000_000);
        d.pump();
    }
    count(&d, &mut seen, &mut versions);
    let back = d.c.w.images.resident;
    let after_zoom = versions;
    let t = Instant::now();
    for step in 0..200u32 {
        clock.advance(100_000_000);
        let z = if (step / 20) % 2 == 0 { 1.0 } else { 1.5 };
        for k in 0..16 as ItemId {
            d.send(UiEvent::Demand {
                item: k + 1,
                level: Lod::Live,
                scale: z,
                moving: true,
            });
        }
        d.pump();
        count(&d, &mut seen, &mut versions);
    }
    let churn_ms = t.elapsed().as_secs_f64() * 1e3;
    let during = versions - after_zoom;
    println!(
        "jpeg 4000x3000 for a 200x150 card: dct-scaled {:.1} ms, full decode resampled {:.1} ms (medians of 12); first versions of 16: {:.0} ms; resident MiB: shown small {:.2}, one zoomed 8x {:.2}, 5 s after it came back {:.2}; zoom in on one {:.1} ms; versions for the zoom in and out {}; versions during 20 s of pan and zoom between 1 and 1.5: {} ({:.0} ms)",
        median(&mut scaled_ms),
        median(&mut full_ms),
        first_ms,
        small as f64 / 1048576.0,
        zoomed as f64 / 1048576.0,
        back as f64 / 1048576.0,
        zoom_ms,
        after_zoom,
        during,
        churn_ms
    );
    assert_eq!(
        during, 16,
        "one sharper version each, nothing back within 5 s: {during}"
    );
    lince_wire::time::test_clock::install(None);
}

/// Pictures inside a box that clips take its clip as it shrinks: a row of glyphs hidden by a
/// collapsed wrapping row draws nothing past the box (the edit panel's tab row, whose second
/// line's glyphs drew over the heading under it after it collapsed).
#[test]
fn pictures_in_a_box_that_shrinks_take_its_new_clip() {
    use lince_content::reactive::RtExt;
    use lince_content::rows::NodeKind;
    use lince_content::style::Sizing;
    let mut d = double();
    let key = d.w().image_from_bytes(png(24, 24));
    let open = d.w().signal(true);
    d.w().add_item(
        1,
        "Tabs",
        Rc::new(move |w: &mut World, _, root| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
            );
            let strip = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)).clip(),
                Visual::NONE,
            );
            w.effect(move |w| {
                let mut l = LayoutStyle::column().w(Sizing::Fill(1.0)).clip();
                if !w.get(open) {
                    l.max[1] = 40.0;
                }
                w.untrack(|w| w.set_layout(strip, l));
            });
            for _ in 0..2 {
                let line = w.node(
                    strip,
                    NodeKind::Box,
                    LayoutStyle::row()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(40.0)),
                    Visual::NONE,
                );
                for _ in 0..3 {
                    w.image(
                        line,
                        LayoutStyle::default().fixed(24.0, 24.0),
                        Visual::NONE,
                        key,
                        ImageFit::Contain,
                    );
                }
            }
            w.node(
                root,
                NodeKind::Box,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(40.0)),
                Visual::NONE,
            );
        }),
    );
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    d.pump();
    let shown = |d: &StageDouble| -> (usize, usize) {
        let pics: Vec<_> = d
            .prims(1)
            .into_iter()
            .filter(|(p, _)| p.kind_bits() == Kind::Image as u32)
            .collect();
        let at = |p: &lince_wire::Prim, o: [f32; 2]| [o[0] + p.a[0] + 1.0, o[1] + p.a[1] + 1.0];
        (
            pics.len(),
            pics.iter()
                .filter(|(p, o)| d.clip_shows(1, p.clip, at(p, *o)))
                .count(),
        )
    };
    assert_eq!(shown(&d), (6, 6), "open: both lines show");
    d.w().set(open, false);
    d.pump();
    d.pump();
    assert_eq!(
        shown(&d),
        (6, 3),
        "collapsed: the second line's pictures are clipped away"
    );
    d.w().set(open, true);
    d.pump();
    d.pump();
    assert_eq!(shown(&d), (6, 6), "open again");
}
